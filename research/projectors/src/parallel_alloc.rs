//! Parallel makespan, synchronization, allocation lifetime, page-fault and purge projector.
//!
//! Reads companion generic logs `sched 1` and `alloc 1` (FORMAT.md) plus standalone hardware
//! probe parameters (zero corpus-dependent fudge factors, no global 4T efficiency multiplier).
//!
//! Reports per stage:
//!   - actual wall span and worker occupancy (`P_eff` active workers from `sched 1`)
//!   - task count, work imbalance (`max_worker_load / mean_worker_load`), and barrier waits
//!   - simulated greedy-LPT work-stealing makespan for any target thread count `P`
//!   - allocated bytes, freed bytes, peak live bytes, and cross-stage retained intermediates
//!   - explicit critical-path breakdown: serial, parallel makespan, dispatch/barrier,
//!     deallocation drop, page faults, allocator purge, and what-if intermediates.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;
use std::fs;
use std::io::Read;
use std::path::Path;

pub const KIND_STAGE_ENTER: u8 = 0;
pub const KIND_STAGE_EXIT: u8 = 1;
pub const KIND_TASK_START: u8 = 2;
pub const KIND_TASK_END: u8 = 3;
pub const KIND_BARRIER_WAIT: u8 = 4;

pub const LIVE_AT_END: u8 = 255;

#[derive(Clone, Debug)]
pub struct SchedRec {
    pub stage: u8,
    pub kind: u8,
    pub worker_id: u16,
    pub task_id: u32,
    pub start_ns: u64,
    pub end_ns: u64,
    pub work_bytes: u64,
}

#[derive(Clone, Debug)]
pub struct SchedLog {
    pub meta: Vec<(String, String)>,
    pub stages: Vec<String>,
    pub threads: usize,
    pub events: Vec<SchedRec>,
}

impl SchedLog {
    pub fn new(stages: &[&str], threads: usize) -> Self {
        Self {
            meta: Vec::new(),
            stages: stages.iter().map(|s| (*s).to_string()).collect(),
            threads,
            events: Vec::new(),
        }
    }

    pub fn stage_name(&self, id: u8) -> &str {
        self.stages.get(usize::from(id)).map(String::as_str).unwrap_or("?")
    }

    pub fn meta_get(&self, key: &str) -> Option<&str> {
        self.meta.iter().find(|(k, _)| k == key).map(|(_, v)| v.as_str())
    }

    pub fn write(&self, path: &Path) -> std::io::Result<()> {
        let mut buf = Vec::with_capacity(256 + self.events.len() * 32);
        let mut hdr = String::new();
        writeln!(hdr, "sched 1").unwrap();
        for (k, v) in &self.meta {
            writeln!(hdr, "meta {k} {v}").unwrap();
        }
        for (i, s) in self.stages.iter().enumerate() {
            writeln!(hdr, "stage {i} {s}").unwrap();
        }
        writeln!(hdr, "threads {}", self.threads).unwrap();
        writeln!(hdr, "events {}", self.events.len()).unwrap();
        writeln!(hdr, "end").unwrap();
        buf.extend_from_slice(hdr.as_bytes());
        for e in &self.events {
            buf.push(e.stage);
            buf.push(e.kind);
            buf.extend_from_slice(&e.worker_id.to_le_bytes());
            buf.extend_from_slice(&e.task_id.to_le_bytes());
            buf.extend_from_slice(&e.start_ns.to_le_bytes());
            buf.extend_from_slice(&e.end_ns.to_le_bytes());
            buf.extend_from_slice(&e.work_bytes.to_le_bytes());
        }
        fs::write(path, buf)
    }

    pub fn read(path: &Path) -> Result<Self, String> {
        let mut data = Vec::new();
        fs::File::open(path)
            .map_err(|e| format!("{}: {e}", path.display()))?
            .read_to_end(&mut data)
            .map_err(|e| format!("{}: {e}", path.display()))?;
        let (hdr, body) = split_header(&data, "sched 1")?;
        let mut meta = Vec::new();
        let mut stages: Vec<(usize, String)> = Vec::new();
        let mut threads = 1usize;
        let mut count = 0usize;
        for line in hdr.lines() {
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') || line == "sched 1" {
                continue;
            }
            if let Some(rest) = line.strip_prefix("meta ") {
                if let Some((k, v)) = rest.split_once(' ') {
                    meta.push((k.to_string(), v.to_string()));
                } else {
                    meta.push((rest.to_string(), String::new()));
                }
            } else if let Some(rest) = line.strip_prefix("stage ") {
                let (id, name) = rest.split_once(' ').ok_or("bad stage line")?;
                stages.push((id.parse().map_err(|_| "bad stage id")?, name.to_string()));
            } else if let Some(rest) = line.strip_prefix("threads ") {
                threads = rest.parse().map_err(|_| "bad threads")?;
            } else if let Some(rest) = line.strip_prefix("events ") {
                count = rest.parse().map_err(|_| "bad events count")?;
            } else {
                return Err(format!("unknown sched header line: {line}"));
            }
        }
        if body.len() != count * 32 {
            return Err(format!("sched body size {} != {} * 32", body.len(), count));
        }
        stages.sort_by_key(|(id, _)| *id);
        let stage_names = build_stage_vec(stages)?;
        let mut events = Vec::with_capacity(count);
        for chunk in body.chunks_exact(32) {
            events.push(SchedRec {
                stage: chunk[0],
                kind: chunk[1],
                worker_id: u16::from_le_bytes(chunk[2..4].try_into().unwrap()),
                task_id: u32::from_le_bytes(chunk[4..8].try_into().unwrap()),
                start_ns: u64::from_le_bytes(chunk[8..16].try_into().unwrap()),
                end_ns: u64::from_le_bytes(chunk[16..24].try_into().unwrap()),
                work_bytes: u64::from_le_bytes(chunk[24..32].try_into().unwrap()),
            });
        }
        Ok(Self { meta, stages: stage_names, threads, events })
    }
}

#[derive(Clone, Debug)]
pub struct AllocRec {
    pub alloc_id: u64,
    pub stage_alloc: u8,
    pub stage_free: u8,
    pub alloc_count: u32,
    pub alloc_bytes: u64,
    pub freed_bytes: u64,
    pub peak_live_bytes: u64,
}

#[derive(Clone, Debug)]
pub struct AllocLog {
    pub meta: Vec<(String, String)>,
    pub stages: Vec<String>,
    pub records: Vec<AllocRec>,
}

impl AllocLog {
    pub fn new(stages: &[&str]) -> Self {
        Self {
            meta: Vec::new(),
            stages: stages.iter().map(|s| (*s).to_string()).collect(),
            records: Vec::new(),
        }
    }

    pub fn stage_name(&self, id: u8) -> &str {
        self.stages.get(usize::from(id)).map(String::as_str).unwrap_or("?")
    }

    pub fn meta_u64(&self, key: &str) -> Option<u64> {
        self.meta.iter().find(|(k, _)| k == key).and_then(|(_, v)| v.parse().ok())
    }

    pub fn meta_str(&self, key: &str) -> Option<&str> {
        self.meta.iter().find(|(k, _)| k == key).map(|(_, v)| v.as_str())
    }

    pub fn write(&self, path: &Path) -> std::io::Result<()> {
        let mut buf = Vec::with_capacity(256 + self.records.len() * 40);
        let mut hdr = String::new();
        writeln!(hdr, "alloc 1").unwrap();
        for (k, v) in &self.meta {
            writeln!(hdr, "meta {k} {v}").unwrap();
        }
        for (i, s) in self.stages.iter().enumerate() {
            writeln!(hdr, "stage {i} {s}").unwrap();
        }
        writeln!(hdr, "records {}", self.records.len()).unwrap();
        writeln!(hdr, "end").unwrap();
        buf.extend_from_slice(hdr.as_bytes());
        for r in &self.records {
            buf.extend_from_slice(&r.alloc_id.to_le_bytes());
            buf.push(r.stage_alloc);
            buf.push(r.stage_free);
            buf.extend_from_slice(&0u16.to_le_bytes());
            buf.extend_from_slice(&r.alloc_count.to_le_bytes());
            buf.extend_from_slice(&r.alloc_bytes.to_le_bytes());
            buf.extend_from_slice(&r.freed_bytes.to_le_bytes());
            buf.extend_from_slice(&r.peak_live_bytes.to_le_bytes());
        }
        fs::write(path, buf)
    }

    pub fn read(path: &Path) -> Result<Self, String> {
        let mut data = Vec::new();
        fs::File::open(path)
            .map_err(|e| format!("{}: {e}", path.display()))?
            .read_to_end(&mut data)
            .map_err(|e| format!("{}: {e}", path.display()))?;
        let (hdr, body) = split_header(&data, "alloc 1")?;
        let mut meta = Vec::new();
        let mut stages: Vec<(usize, String)> = Vec::new();
        let mut count = 0usize;
        for line in hdr.lines() {
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') || line == "alloc 1" {
                continue;
            }
            if let Some(rest) = line.strip_prefix("meta ") {
                if let Some((k, v)) = rest.split_once(' ') {
                    meta.push((k.to_string(), v.to_string()));
                } else {
                    meta.push((rest.to_string(), String::new()));
                }
            } else if let Some(rest) = line.strip_prefix("stage ") {
                let (id, name) = rest.split_once(' ').ok_or("bad stage line")?;
                stages.push((id.parse().map_err(|_| "bad stage id")?, name.to_string()));
            } else if let Some(rest) = line.strip_prefix("records ") {
                count = rest.parse().map_err(|_| "bad records count")?;
            } else {
                return Err(format!("unknown alloc header line: {line}"));
            }
        }
        if body.len() != count * 40 {
            return Err(format!("alloc body size {} != {} * 40", body.len(), count));
        }
        stages.sort_by_key(|(id, _)| *id);
        let stage_names = build_stage_vec(stages)?;
        let mut records = Vec::with_capacity(count);
        for chunk in body.chunks_exact(40) {
            records.push(AllocRec {
                alloc_id: u64::from_le_bytes(chunk[0..8].try_into().unwrap()),
                stage_alloc: chunk[8],
                stage_free: chunk[9],
                alloc_count: u32::from_le_bytes(chunk[12..16].try_into().unwrap()),
                alloc_bytes: u64::from_le_bytes(chunk[16..24].try_into().unwrap()),
                freed_bytes: u64::from_le_bytes(chunk[24..32].try_into().unwrap()),
                peak_live_bytes: u64::from_le_bytes(chunk[32..40].try_into().unwrap()),
            });
        }
        Ok(Self { meta, stages: stage_names, records })
    }
}

fn split_header<'a>(data: &'a [u8], magic: &str) -> Result<(&'a str, &'a [u8]), String> {
    let marker = b"\nend\n";
    let pos = data
        .windows(marker.len())
        .position(|w| w == marker)
        .ok_or_else(|| format!("missing end marker for {magic}"))?;
    let hdr = std::str::from_utf8(&data[..pos]).map_err(|e| format!("header utf8: {e}"))?;
    if !hdr.lines().next().is_some_and(|l| l.trim() == magic) {
        return Err(format!("expected magic '{magic}'"));
    }
    Ok((hdr, &data[pos + marker.len()..]))
}

fn build_stage_vec(stages: Vec<(usize, String)>) -> Result<Vec<String>, String> {
    let mut out = Vec::with_capacity(stages.len());
    for (id, name) in stages {
        while out.len() < id {
            out.push(format!("stage_{}", out.len()));
        }
        if id != out.len() {
            return Err(format!("duplicate stage id {id}"));
        }
        out.push(name);
    }
    Ok(out)
}

#[derive(Clone, Debug)]
pub struct Intermediate {
    pub name: String,
    pub alloc_mb: f64,
    pub peak_mb: f64,
    pub build_us: f64,
    pub drop_us: f64,
}

#[derive(Clone, Debug, Default)]
pub struct ProbeParams {
    pub barrier_ns_2t: f64,
    pub barrier_ns_4t: f64,
    pub chunk_ns_2t: f64,
    pub chunk_ns_4t: f64,
    pub minflt_ns: f64,
    pub purge_ns_per_mb: f64,
    pub bw_contention: f64,
}

#[derive(Clone, Debug, Default)]
pub struct Opts {
    pub target_threads: Option<usize>,
    pub drop_stages: Vec<String>,
    pub scale_stages: Vec<(String, u64, u64)>,
    pub purge_off: bool,
    pub zero_imbalance: bool,
    pub intermediates: Vec<Intermediate>,
    pub probe: ProbeParams,
}

#[derive(Clone, Debug)]
pub struct StageReport {
    pub name: String,
    pub span_us: f64,
    pub task_sum_us: f64,
    pub active_workers: usize,
    pub task_count: usize,
    pub imbalance: f64,
    pub barrier_us: f64,
    pub projected_us: f64,
    pub alloc_count: u64,
    pub alloc_bytes: u64,
    pub freed_bytes: u64,
    pub peak_live_bytes: u64,
}

#[derive(Clone, Debug)]
pub struct Report {
    pub recorded_threads: usize,
    pub projected_threads: usize,
    pub stages: Vec<StageReport>,
    pub serial_us: f64,
    pub parallel_makespan_us: f64,
    pub dispatch_barrier_us: f64,
    pub dealloc_drop_us: f64,
    pub page_fault_us: f64,
    pub allocator_purge_us: f64,
    pub intermediate_build_us: f64,
    pub intermediate_drop_us: f64,
    pub total_alloc_bytes: u64,
    pub peak_live_bytes: u64,
    pub projected_total_us: f64,
    pub actual_total_us: f64,
}

/// Greedy Longest-Processing-Time makespan over task durations across `p` workers.
pub fn lpt_makespan(durations_ns: &[u64], p: usize) -> u64 {
    if p <= 1 || durations_ns.len() <= 1 {
        return durations_ns.iter().sum();
    }
    let mut sorted = durations_ns.to_vec();
    sorted.sort_unstable_by(|a, b| b.cmp(a));
    let mut loads = vec![0u64; p];
    for d in sorted {
        let (min_idx, _) = loads.iter().enumerate().min_by_key(|(_, v)| **v).unwrap();
        loads[min_idx] += d;
    }
    loads.into_iter().max().unwrap_or(0)
}

pub fn project(sched: &SchedLog, alloc: Option<&AllocLog>, opts: &Opts) -> Report {
    let target_p = opts.target_threads.unwrap_or(sched.threads).max(1);
    let drop_set: BTreeSet<&str> = opts.drop_stages.iter().map(String::as_str).collect();
    let scale_map: BTreeMap<&str, f64> = opts
        .scale_stages
        .iter()
        .map(|(s, n, d)| (s.as_str(), (*n as f64) / (*d as f64).max(1.0)))
        .collect();

    let mut stage_spans: BTreeMap<u8, (u64, u64)> = BTreeMap::new();
    let mut stage_tasks: BTreeMap<u8, Vec<u64>> = BTreeMap::new();
    let mut stage_workers: BTreeMap<u8, BTreeMap<u16, u64>> = BTreeMap::new();
    let mut stage_barriers: BTreeMap<u8, u64> = BTreeMap::new();

    for e in &sched.events {
        match e.kind {
            KIND_STAGE_ENTER => {
                stage_spans.entry(e.stage).or_insert((e.start_ns, e.end_ns)).0 = e.start_ns;
                let entry = stage_spans.get_mut(&e.stage).unwrap();
                if e.end_ns > entry.1 {
                    entry.1 = e.end_ns;
                }
            }
            KIND_STAGE_EXIT => {
                let entry = stage_spans.entry(e.stage).or_insert((e.start_ns, e.end_ns));
                if e.end_ns > entry.1 {
                    entry.1 = e.end_ns;
                }
            }
            KIND_TASK_END => {
                let dur = e.end_ns.saturating_sub(e.start_ns);
                stage_tasks.entry(e.stage).or_default().push(dur);
                *stage_workers.entry(e.stage).or_default().entry(e.worker_id).or_default() += dur;
            }
            KIND_BARRIER_WAIT => {
                *stage_barriers.entry(e.stage).or_default() += e.end_ns.saturating_sub(e.start_ns);
            }
            _ => {}
        }
    }

    let mut alloc_by_stage: BTreeMap<String, (u64, u64, u64, u64)> = BTreeMap::new();
    let mut total_alloc_bytes = 0u64;
    let mut global_peak_live = 0u64;
    if let Some(al) = alloc {
        for r in &al.records {
            let name = al.stage_name(r.stage_alloc).to_string();
            if drop_set.contains(name.as_str()) {
                continue;
            }
            let e = alloc_by_stage.entry(name).or_default();
            e.0 += u64::from(r.alloc_count);
            e.1 += r.alloc_bytes;
            e.2 += r.freed_bytes;
            e.3 = e.3.max(r.peak_live_bytes);
            total_alloc_bytes += r.alloc_bytes;
            global_peak_live = global_peak_live.max(r.peak_live_bytes);
        }
    }

    let mut stages_out = Vec::new();
    let mut serial_us = 0.0;
    let mut parallel_makespan_us = 0.0;
    let mut dispatch_barrier_us = 0.0;
    let mut dealloc_drop_us = 0.0;
    let mut actual_total_us = 0.0;

    for (idx, name) in sched.stages.iter().enumerate() {
        let sid = idx as u8;
        let span_ns = stage_spans
            .get(&sid)
            .map(|(s, e)| e.saturating_sub(*s))
            .unwrap_or(0);
        actual_total_us += span_ns as f64 / 1000.0;

        if drop_set.contains(name.as_str()) {
            continue;
        }
        let scale = scale_map.get(name.as_str()).copied().unwrap_or(1.0);
        let tasks = stage_tasks.get(&sid).cloned().unwrap_or_default();
        let workers = stage_workers.get(&sid);
        let active_workers = workers.map(|m| m.len()).unwrap_or(if span_ns > 0 { 1 } else { 0 });
        let task_sum_ns: u64 = tasks.iter().sum();
        let imbalance = if let Some(wmap) = workers {
            if wmap.len() > 1 {
                let sum: u64 = wmap.values().sum();
                let max_w: u64 = wmap.values().copied().max().unwrap_or(0);
                if sum > 0 { (max_w as f64) / (sum as f64 / wmap.len() as f64) } else { 1.0 }
            } else {
                1.0
            }
        } else {
            1.0
        };
        let barrier_ns = stage_barriers.get(&sid).copied().unwrap_or(0);
        let (al_cnt, al_bytes, fr_bytes, pk_bytes) = alloc_by_stage
            .get(name)
            .copied()
            .unwrap_or((0, 0, 0, 0));

        // Project stage wall time mechanistically using LPT + probe barrier/chunk overheads.
        let (proj_ns, sched_oh_ns) = if !tasks.is_empty() {
            let scaled_tasks: Vec<u64> = tasks.iter().map(|&d| (d as f64 * scale).round() as u64).collect();
            let p_eff = target_p.min(scaled_tasks.len()).max(1);
            let mk = if opts.zero_imbalance {
                scaled_tasks.iter().sum::<u64>() / (p_eff as u64)
            } else {
                lpt_makespan(&scaled_tasks, p_eff)
            };
            let oh = if p_eff > 1 {
                let b_ns = if p_eff >= 4 { opts.probe.barrier_ns_4t } else { opts.probe.barrier_ns_2t };
                let c_ns = if p_eff >= 4 { opts.probe.chunk_ns_4t } else { opts.probe.chunk_ns_2t };
                (b_ns + c_ns * scaled_tasks.len() as f64).max(barrier_ns as f64)
            } else {
                0.0
            };
            (mk as f64, oh)
        } else {
            (span_ns as f64 * scale, 0.0)
        };

        let proj_us = proj_ns / 1000.0;
        let oh_us = sched_oh_ns / 1000.0;
        let is_drop = name.contains("drop");
        if is_drop {
            dealloc_drop_us += proj_us;
        } else if tasks.len() > 1 && target_p > 1 {
            parallel_makespan_us += proj_us;
        } else {
            serial_us += proj_us;
        }
        dispatch_barrier_us += oh_us;

        stages_out.push(StageReport {
            name: name.clone(),
            span_us: span_ns as f64 / 1000.0,
            task_sum_us: task_sum_ns as f64 / 1000.0,
            active_workers,
            task_count: tasks.len(),
            imbalance,
            barrier_us: barrier_ns as f64 / 1000.0,
            projected_us: proj_us + oh_us,
            alloc_count: al_cnt,
            alloc_bytes: al_bytes,
            freed_bytes: fr_bytes,
            peak_live_bytes: pk_bytes,
        });
    }

    let minflt = alloc.and_then(|a| a.meta_u64("minflt")).unwrap_or(0);
    let page_fault_us = (minflt as f64) * opts.probe.minflt_ns / 1000.0;
    let purge_active = !opts.purge_off
        && alloc.and_then(|a| a.meta_str("purge_mode")).unwrap_or("default") != "off";
    let alloc_mb = total_alloc_bytes as f64 / (1024.0 * 1024.0);
    let allocator_purge_us = if purge_active {
        alloc_mb * opts.probe.purge_ns_per_mb / 1000.0
    } else {
        0.0
    };

    let mut intermediate_build_us = 0.0;
    let mut intermediate_drop_us = 0.0;
    for im in &opts.intermediates {
        intermediate_build_us += im.build_us;
        intermediate_drop_us += im.drop_us;
        total_alloc_bytes += (im.alloc_mb * (1024.0 * 1024.0)) as u64;
        global_peak_live += (im.peak_mb * (1024.0 * 1024.0)) as u64;
    }

    let projected_total_us = serial_us
        + parallel_makespan_us
        + dispatch_barrier_us
        + dealloc_drop_us
        + page_fault_us
        + allocator_purge_us
        + intermediate_build_us
        + intermediate_drop_us;

    Report {
        recorded_threads: sched.threads,
        projected_threads: target_p,
        stages: stages_out,
        serial_us,
        parallel_makespan_us,
        dispatch_barrier_us,
        dealloc_drop_us,
        page_fault_us,
        allocator_purge_us,
        intermediate_build_us,
        intermediate_drop_us,
        total_alloc_bytes,
        peak_live_bytes: global_peak_live,
        projected_total_us,
        actual_total_us,
    }
}

pub fn format_report(r: &Report) -> String {
    let mut s = String::new();
    let _ = writeln!(
        s,
        "# parallel-alloc: recorded {}T -> projected {}T",
        r.recorded_threads, r.projected_threads
    );
    let _ = writeln!(
        s,
        "stage\tspan_us\ttask_sum_us\tworkers\ttasks\timbalance\tbarrier_us\tproj_us\tallocs\talloc_MB\tpeak_MB"
    );
    for st in &r.stages {
        let _ = writeln!(
            s,
            "{}\t{:.1}\t{:.1}\t{}\t{}\t{:.3}\t{:.1}\t{:.1}\t{}\t{:.2}\t{:.2}",
            st.name,
            st.span_us,
            st.task_sum_us,
            st.active_workers,
            st.task_count,
            st.imbalance,
            st.barrier_us,
            st.projected_us,
            st.alloc_count,
            st.alloc_bytes as f64 / (1024.0 * 1024.0),
            st.peak_live_bytes as f64 / (1024.0 * 1024.0),
        );
    }
    let _ = writeln!(s, "--- critical path breakdown (us) ---");
    let _ = writeln!(s, "serial_stages_us\t{:.1}", r.serial_us);
    let _ = writeln!(s, "parallel_makespan_us\t{:.1}", r.parallel_makespan_us);
    let _ = writeln!(s, "dispatch_barrier_us\t{:.1}", r.dispatch_barrier_us);
    let _ = writeln!(s, "dealloc_drop_us\t{:.1}", r.dealloc_drop_us);
    let _ = writeln!(s, "page_fault_us\t{:.1}", r.page_fault_us);
    let _ = writeln!(s, "allocator_purge_us\t{:.1}", r.allocator_purge_us);
    if r.intermediate_build_us > 0.0 || r.intermediate_drop_us > 0.0 {
        let _ = writeln!(s, "intermediate_build_us\t{:.1}", r.intermediate_build_us);
        let _ = writeln!(s, "intermediate_drop_us\t{:.1}", r.intermediate_drop_us);
    }
    let _ = writeln!(s, "total_alloc_MB\t{:.2}", r.total_alloc_bytes as f64 / (1024.0 * 1024.0));
    let _ = writeln!(s, "peak_live_MB\t{:.2}", r.peak_live_bytes as f64 / (1024.0 * 1024.0));
    let _ = writeln!(s, "actual_stage_sum_us\t{:.1}", r.actual_total_us);
    let _ = writeln!(s, "projected_total_us\t{:.1}", r.projected_total_us);
    s
}
