//! The latency projector: how long a log's memory accesses take on a machine, given where the
//! cache projector says each was served. Three numbers, after calf's cost pair:
//!
//! - **work**: the loads, and the traffic each level served (bytes);
//! - **span**: the longest chain of loads each of whose address came from the one before
//!   (the log's `dep`), counted in loads and in latency (each load at its level's latency);
//! - **estimated time**: a replay in program order through a window: a load issues once its
//!   address load has completed, the load buffer has room (the window: loads retire in order),
//!   and, if it misses L1, a fill buffer is free (`fill_buffers` misses in flight at most);
//!   it completes after its level's latency. Stores need their line (a miss holds a fill
//!   buffer) and drain in order from a store buffer. At most `loads_per_cycle` loads and
//!   `stores_per_cycle` stores issue a cycle.
//!
//! Instructions that are not memory accesses are not in a log, so the estimate is the time the
//! memory system alone needs. It is a floor when the code is compute-bound.
//!
//! **Resolution.** Estimated times are not ranked when they differ by less than
//! `RESOLUTION` (8.5%): branch alignment alone moved unchanged mibz2 code by that much on the
//! i9 (frontier/deltas/2026-12-17-deferred-tour-writer-cost.md), and nothing here models code
//! layout.
use crate::cache::Machine;
use crate::log::{Log, NONE};
use std::cmp::Reverse;
use std::collections::{BinaryHeap, VecDeque};

pub const RESOLUTION: f64 = 0.085;

#[derive(Clone, Copy)]
pub struct Params {
    pub fill_buffers: usize,
    pub load_buffer: usize,
    pub store_buffer: usize,
    pub loads_per_cycle: f64,
    pub stores_per_cycle: f64,
}

impl Params {
    pub fn of(m: &Machine) -> Params {
        Params { fill_buffers: m.fill_buffers, load_buffer: m.load_buffer, store_buffer: m.store_buffer, loads_per_cycle: 2.0, stores_per_cycle: 1.0 }
    }
}

#[derive(Default, Clone, Debug)]
pub struct StageLat {
    pub loads: u64,
    pub stores: u64,
    /// loads served by L1, L2, L3, DRAM
    pub load_levels: [u64; 5],
    /// the stage's own longest chain, in loads and in cycles
    pub span_loads: u64,
    pub span_cycles: f64,
    /// cycles from the stage's first issue to its last completion, in the replay
    pub cycles: f64,
    pub first: f64,
    pub last: f64,
}

pub struct Latency {
    pub stages: Vec<(String, StageLat)>,
    pub span_loads: u64,
    pub span_cycles: f64,
    pub cycles: f64,
    pub ghz: f64,
    pub p: Params,
    /// the mean number of L1 misses in flight while any was
    pub mean_inflight: f64,
}

/// `levels[i]` is where record `i` was served (cache::Run::levels)
pub fn project(m: &Machine, p: Params, log: &Log, levels: &[u8]) -> Latency {
    let n = log.recs.len();
    let ns = log.stages.len();
    let mut st: Vec<StageLat> = vec![StageLat { first: f64::INFINITY, ..Default::default() }; ns];
    // spans: depth in loads and in cycles, through `dep`
    let mut depth = vec![0u32; n];
    let mut dcyc = vec![0f64; n];
    let (mut span_loads, mut span_cycles) = (0u64, 0f64);
    // per-stage spans count only chains inside the stage
    let mut sdepth = vec![0u32; n];
    let mut sdcyc = vec![0f64; n];
    // replay
    let mut done = vec![0f64; n];
    let mut fb: BinaryHeap<Reverse<u64>> = BinaryHeap::new(); // fill buffer release times (cycles * 1024)
    let mut lq: VecDeque<f64> = VecDeque::new(); // in-order retire times of loads in the window
    let mut sq: VecDeque<f64> = VecDeque::new(); // drain times of stores in the store buffer
    let (mut lclock, mut sclock) = (0f64, 0f64);
    let (mut last_retire, mut last_drain, mut end) = (0f64, 0f64, 0f64);
    let _ = &mut last_retire;
    let mut busy_area = 0f64; // integral of fill buffers in use over time, from intervals
    let mut busy_span: Vec<(f64, f64)> = Vec::new();
    let q = |x: f64| (x * 1024.0) as u64;
    for i in 0..n {
        let r = log.recs[i];
        let lv = levels[i].max(1);
        let lat = m.latency(lv);
        let s = &mut st[usize::from(r.stage)];
        let dep_ready = if r.dep != NONE { done[r.dep as usize] } else { 0.0 };
        if r.is_load() {
            s.loads += 1;
            s.load_levels[usize::from(lv)] += 1;
            let (d0, c0) = if r.dep != NONE { (depth[r.dep as usize], dcyc[r.dep as usize]) } else { (0, 0.0) };
            depth[i] = d0 + 1;
            dcyc[i] = c0 + lat;
            span_loads = span_loads.max(u64::from(depth[i]));
            span_cycles = span_cycles.max(dcyc[i]);
            let same = r.dep != NONE && log.recs[r.dep as usize].stage == r.stage;
            let (sd0, sc0) = if same { (sdepth[r.dep as usize], sdcyc[r.dep as usize]) } else { (0, 0.0) };
            sdepth[i] = sd0 + 1;
            sdcyc[i] = sc0 + lat;
            s.span_loads = s.span_loads.max(u64::from(sdepth[i]));
            s.span_cycles = s.span_cycles.max(sdcyc[i]);
            // issue
            let mut t = lclock.max(dep_ready);
            if lq.len() == p.load_buffer {
                t = t.max(lq.pop_front().unwrap());
            }
            if lv > 1 {
                while fb.len() >= p.fill_buffers {
                    let Reverse(x) = fb.pop().unwrap();
                    t = t.max(x as f64 / 1024.0);
                }
                fb.push(Reverse(q(t + lat)));
                busy_span.push((t, t + lat));
            }
            lclock = t + 1.0 / p.loads_per_cycle;
            done[i] = t + lat;
            last_retire = last_retire.max(done[i]);
            lq.push_back(last_retire);
            s.first = s.first.min(t);
            s.last = s.last.max(done[i]);
            end = end.max(done[i]);
        } else {
            s.stores += 1;
            let mut t = sclock.max(dep_ready);
            if sq.len() == p.store_buffer {
                t = t.max(sq.pop_front().unwrap());
            }
            let mut ready = t;
            if lv > 1 {
                while fb.len() >= p.fill_buffers {
                    let Reverse(x) = fb.pop().unwrap();
                    ready = ready.max(x as f64 / 1024.0);
                }
                fb.push(Reverse(q(ready + lat)));
                busy_span.push((ready, ready + lat));
                ready += lat;
            }
            sclock = t + 1.0 / p.stores_per_cycle;
            last_drain = last_drain.max(ready);
            sq.push_back(last_drain);
            s.first = s.first.min(t);
            s.last = s.last.max(last_drain);
            end = end.max(last_drain);
        }
    }
    for (a, b) in &busy_span {
        busy_area += b - a;
    }
    // time with at least one miss in flight
    busy_span.sort_by(|a, b| a.0.total_cmp(&b.0));
    let (mut covered, mut cur_a, mut cur_b) = (0f64, f64::NAN, f64::NAN);
    for &(a, b) in &busy_span {
        if cur_b.is_nan() || a > cur_b {
            if !cur_b.is_nan() {
                covered += cur_b - cur_a;
            }
            cur_a = a;
            cur_b = b;
        } else {
            cur_b = cur_b.max(b);
        }
    }
    if !cur_b.is_nan() {
        covered += cur_b - cur_a;
    }
    let mut stages = vec![];
    for (si, mut x) in st.into_iter().enumerate() {
        if x.loads + x.stores == 0 {
            continue;
        }
        x.cycles = x.last - x.first;
        stages.push((log.stage_name(si as u8).to_string(), x));
    }
    Latency { stages, span_loads, span_cycles, cycles: end, ghz: m.ghz, p, mean_inflight: if covered > 0.0 { busy_area / covered } else { 0.0 } }
}

pub fn report(log: &Log, l: &Latency) -> String {
    use std::fmt::Write;
    let mut s = String::new();
    let us = |c: f64| c / l.ghz / 1000.0;
    let loads: u64 = l.stages.iter().map(|(_, x)| x.loads).sum();
    let _ = writeln!(s, "# latency: {} records; {} loads; fill buffers {}, load buffer {}, store buffer {}, {} loads + {} stores a cycle; resolution {:.1}%",
        log.recs.len(), loads, l.p.fill_buffers, l.p.load_buffer, l.p.store_buffer, l.p.loads_per_cycle, l.p.stores_per_cycle, RESOLUTION * 100.0);
    let _ = writeln!(s, "work\t{loads} loads\nspan\t{} loads, {:.0} cycles ({:.1} us)\nestimate\t{:.0} cycles ({:.1} us at {} GHz)\nmean L1 misses in flight while any\t{:.2}",
        l.span_loads, l.span_cycles, us(l.span_cycles), l.cycles, us(l.cycles), l.ghz, l.mean_inflight);
    let _ = writeln!(s, "stage\tloads\tstores\tL1\tL2\tL3\tDRAM\tspan_loads\tspan_us\tactive_us");
    for (name, x) in &l.stages {
        let _ = writeln!(s, "{name}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{:.1}\t{:.1}", x.loads, x.stores, x.load_levels[1], x.load_levels[2], x.load_levels[3], x.load_levels[4],
            x.span_loads, us(x.span_cycles), us(x.cycles));
    }
    s
}
