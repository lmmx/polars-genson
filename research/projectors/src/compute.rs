//! The compute projector: pairs per-stage instruction counts (from `meta` headers or overrides)
//! with a simple issue-rate and load/store port model, composed with the latency projector's
//! memory-system time. Generic over any `dstl 1` log; knows nothing of the code that produced it.
use crate::cache::Machine;
use crate::latency::{Latency, Params};
use crate::log::Log;
use std::collections::HashMap;

#[derive(Clone, Debug)]
pub struct ComputeOpts {
    /// Default sustained retire/issue width (instructions per cycle).
    pub ipc: f64,
    /// Optional per-stage IPC overrides (stage_name -> ipc).
    pub stage_ipc: HashMap<String, f64>,
    /// Explicit per-stage instruction counts (stage_name -> insns), overriding log metadata.
    pub stage_insns: HashMap<String, u64>,
    /// Fallback instructions-per-record ratio when a stage has no instruction metadata.
    pub default_insns_per_rec: Option<f64>,
    /// Per-stage instructions-per-record ratios (stage_name -> insns/rec).
    pub stage_insns_per_rec: HashMap<String, f64>,
    /// What-if instruction scaling per stage: (stage_name or "*", num, den).
    pub scale_insns: Vec<(String, u64, u64)>,
}

impl Default for ComputeOpts {
    fn default() -> Self {
        Self {
            ipc: 4.0,
            stage_ipc: HashMap::new(),
            stage_insns: HashMap::new(),
            default_insns_per_rec: None,
            stage_insns_per_rec: HashMap::new(),
            scale_insns: Vec::new(),
        }
    }
}

#[derive(Clone, Debug)]
pub struct StageCompute {
    pub name: String,
    pub records: u64,
    pub loads: u64,
    pub stores: u64,
    pub insns: u64,
    pub ipc: f64,
    pub t_issue_us: f64,
    pub t_port_us: f64,
    pub t_mem_us: f64,
    pub t_max_us: f64,
    pub bound: &'static str,
}

#[derive(Clone, Debug)]
pub struct Compute {
    pub stages: Vec<StageCompute>,
    pub total_insns: u64,
    pub total_records: u64,
    pub t_issue_us: f64,
    pub t_port_us: f64,
    pub t_mem_us: f64,
    /// Whole-log lower bound: `max(t_mem, t_issue, t_port)`
    pub t_whole_max_us: f64,
    /// Disjoint-phase sequential bound: stages with overlapping `[first, last]` intervals are
    /// merged into one phase (summing their instructions), then `sum_phase max(t_mem, t_issue, t_port)`
    pub t_phase_sum_us: f64,
    /// No-overlap upper bound: `t_mem + t_issue`
    pub t_upper_us: f64,
    pub ghz: f64,
    pub ipc: f64,
}

/// Extract per-stage instruction counts from standard `meta` headers:
/// - `meta instructions s0 c0 s1 c1 ...` (Lackey converter format)
/// - `meta stage_insns STAGE COUNT`
/// Also scales counts if the log records `thin_stage` transforms in `meta`.
pub fn parse_meta_insns(log: &Log) -> HashMap<String, u64> {
    let mut map: HashMap<String, u64> = HashMap::new();
    for (k, v) in &log.meta {
        if k == "instructions" {
            let toks: Vec<&str> = v.split_whitespace().collect();
            for pair in toks.chunks_exact(2) {
                if let Ok(c) = pair[1].parse::<u64>() {
                    map.insert(pair[0].to_string(), c);
                }
            }
        } else if k == "stage_insns" {
            let mut it = v.split_whitespace();
            if let (Some(st), Some(cnt)) = (it.next(), it.next()) {
                if let Ok(c) = cnt.parse::<u64>() {
                    map.insert(st.to_string(), c);
                }
            }
        }
    }
    // Honor thin_stage transforms recorded in meta so instruction counts scale with thinned records
    for (k, v) in &log.meta {
        if k == "thin_stage" {
            if let Some((st, frac)) = v.split_once('=') {
                if let Some((n, d)) = frac.split_once('/') {
                    if let (Ok(num), Ok(den)) = (n.parse::<u64>(), d.parse::<u64>()) {
                        if den > 0 {
                            for (name, val) in map.iter_mut() {
                                if st == "*" || st.split(',').any(|x| x == name) {
                                    *val = (*val * num) / den;
                                }
                            }
                        }
                    }
                }
            }
        }
    }
    map
}

pub fn project(m: &Machine, p: Params, log: &Log, lat: &Latency, opts: &ComputeOpts) -> Compute {
    let meta_insns = parse_meta_insns(log);
    let cyc_to_us = |c: f64| c / m.ghz / 1000.0;

    // Count active records per stage in the (possibly filtered) log
    let mut rec_counts: HashMap<&str, (u64, u64, u64)> = HashMap::new();
    for r in &log.recs {
        let name = log.stage_name(r.stage);
        let e = rec_counts.entry(name).or_insert((0, 0, 0));
        e.0 += 1;
        if r.is_load() {
            e.1 += 1;
        } else {
            e.2 += 1;
        }
    }

    let mut stages = Vec::new();
    let mut intervals: Vec<(f64, f64, f64, u64, u64)> = Vec::new(); // (first_cyc, last_cyc, t_issue_us, loads, stores)
    let mut total_insns = 0u64;
    let mut total_records = 0u64;
    let mut total_loads = 0u64;
    let mut total_stores = 0u64;
    let mut t_issue_sum = 0.0f64;

    for (name, sl) in &lat.stages {
        let &(recs, loads, stores) = rec_counts.get(name.as_str()).unwrap_or(&(sl.loads + sl.stores, sl.loads, sl.stores));
        let mut insns = if let Some(&c) = opts.stage_insns.get(name) {
            c
        } else if let Some(&c) = meta_insns.get(name) {
            c
        } else if let Some(&r) = opts.stage_insns_per_rec.get(name) {
            (recs as f64 * r).round() as u64
        } else if let Some(r) = opts.default_insns_per_rec {
            (recs as f64 * r).round() as u64
        } else {
            0
        };

        for (st, num, den) in &opts.scale_insns {
            if *den > 0 && (st == "*" || st.split(',').any(|x| x == name)) {
                insns = (insns as u128 * u128::from(*num) / u128::from(*den)) as u64;
            }
        }

        let ipc = opts.stage_ipc.get(name).copied().unwrap_or(opts.ipc).max(0.01);
        let t_issue_us = cyc_to_us(insns as f64 / ipc);
        let t_port_us = cyc_to_us((loads as f64 / p.loads_per_cycle).max(stores as f64 / p.stores_per_cycle));
        let t_mem_us = cyc_to_us(sl.cycles);
        let t_max_us = t_mem_us.max(t_issue_us).max(t_port_us);
        let bound = if t_mem_us >= t_issue_us && t_mem_us >= t_port_us {
            "mem"
        } else if t_issue_us >= t_port_us {
            "compute"
        } else {
            "port"
        };

        total_insns += insns;
        total_records += recs;
        total_loads += loads;
        total_stores += stores;
        t_issue_sum += t_issue_us;
        intervals.push((sl.first, sl.last, t_issue_us, loads, stores));

        stages.push(StageCompute {
            name: name.clone(),
            records: recs,
            loads,
            stores,
            insns,
            ipc,
            t_issue_us,
            t_port_us,
            t_mem_us,
            t_max_us,
            bound,
        });
    }

    // Merge overlapping stage [first, last] intervals into disjoint sequential phases
    intervals.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut merged: Vec<(f64, f64, f64, u64, u64)> = Vec::new();
    for (a, b, ti, ld, st) in intervals {
        if let Some(last) = merged.last_mut() {
            let ov = (last.1.min(b) - last.0.max(a)).max(0.0);
            let min_len = (last.1 - last.0).min(b - a).max(1.0);
            if ov > 0.5 * min_len {
                last.1 = last.1.max(b);
                last.2 += ti;
                last.3 += ld;
                last.4 += st;
                continue;
            }
        }
        merged.push((a, b, ti, ld, st));
    }
    let t_phase_sum_us: f64 = merged
        .iter()
        .map(|&(a, b, ti, ld, st)| {
            let tm = cyc_to_us((b - a).max(0.0));
            let tp = cyc_to_us((ld as f64 / p.loads_per_cycle).max(st as f64 / p.stores_per_cycle));
            tm.max(ti).max(tp)
        })
        .sum();

    let t_mem_us = cyc_to_us(lat.cycles);
    let t_port_us = cyc_to_us((total_loads as f64 / p.loads_per_cycle).max(total_stores as f64 / p.stores_per_cycle));
    let t_whole_max_us = t_mem_us.max(t_issue_sum).max(t_port_us);
    let t_upper_us = t_mem_us + t_issue_sum;

    Compute {
        stages,
        total_insns,
        total_records,
        t_issue_us: t_issue_sum,
        t_port_us,
        t_mem_us,
        t_whole_max_us,
        t_phase_sum_us,
        t_upper_us,
        ghz: m.ghz,
        ipc: opts.ipc,
    }
}

pub fn report(c: &Compute) -> String {
    use std::fmt::Write;
    let mut s = String::new();
    let _ = writeln!(
        s,
        "# compute: {} instructions ({} records, {:.3} insns/rec); default IPC {:.2} at {} GHz",
        c.total_insns,
        c.total_records,
        c.total_insns as f64 / c.total_records.max(1) as f64,
        c.ipc,
        c.ghz
    );
    let _ = writeln!(s, "t_issue_us\t{:.1}", c.t_issue_us);
    let _ = writeln!(s, "t_port_us\t{:.1}", c.t_port_us);
    let _ = writeln!(s, "t_mem_us\t{:.1}", c.t_mem_us);
    let _ = writeln!(s, "t_whole_max_us\t{:.1}", c.t_whole_max_us);
    let _ = writeln!(s, "t_phase_sum_us\t{:.1}", c.t_phase_sum_us);
    let _ = writeln!(s, "t_upper_us\t{:.1}", c.t_upper_us);
    let _ = writeln!(s, "stage\tinsns\trecords\tinsns_per_rec\tipc\tt_issue_us\tt_port_us\tt_mem_us\tt_max_us\tbound");
    for x in &c.stages {
        let _ = writeln!(
            s,
            "{}\t{}\t{}\t{:.3}\t{:.2}\t{:.1}\t{:.1}\t{:.1}\t{:.1}\t{}",
            x.name,
            x.insns,
            x.records,
            x.insns as f64 / x.records.max(1) as f64,
            x.ipc,
            x.t_issue_us,
            x.t_port_us,
            x.t_mem_us,
            x.t_max_us,
            x.bound
        );
    }
    s
}
