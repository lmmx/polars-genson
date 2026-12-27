//! projectors: answer one question each about any `dstl 1` access log (FORMAT.md).
//!
//!   projectors text LOG [N]                 the header and the first N records, one a line
//!   projectors footprint [OPTS] LOG         working set and reuse distance per stage
//!   projectors cache [OPTS] LOG...          where each access was served, per stage
//!   projectors latency [OPTS] LOG...        work, span and an estimated time, per log
//!   projectors compute [OPTS] LOG...        per-stage instruction counts, issue-rate and memory bounds
//!   projectors core [COPTS] BIN SYMBOL...   per innermost loop: llvm-mca/uiCA cycles, bottleneck,
//!                                           critical chain, spills, calls, store-forwarding hazards
//!   projectors combine [OPTS] --core STAGE=CYC:ITERS ... LOG
//!                                           core cycles joined with the memory replay, per stage
//!
//! COPTS: --cpu NAME (llvm-mca -mcpu, default skylake)  --mca PATH  --uica PATH/uiCA.py
//!        --range LO-HI (hex addresses: one region, address order, instead of found loops)
//!        --paths N (most probable paths per loop, default 32)  --seq N (trips in the mixed region)
//!        --stlf-penalty C (failed forwarding, default 11)  --load-latency C (default 5)
//!        --min-insns N (skip smaller loops)  --tsv (one row per loop)  --quiet-paths
//!        --iterations N (trips simulated for hazards and the recurrence, default 64)
//!        --dispatch N (llvm-mca -dispatch; default 4, the Skylake-family allocation width; 0: model's)
//!        --branch-probs FILE (lines `ADDR PROB_TAKEN [EXECS [MISPREDICT_RATE]]`, hex address:
//!          a branch profile, e.g. tools/branch_profile.py from Callgrind)
//!        --branch-penalty C (cycles per mispredict, default 16)
//!        --all-loops (every natural loop; default: innermost, or with a profile's execution
//!          counts the hot loops)
//! combine: ITERS is a number, or `records` / `loads` (the stage's own count in the log), or
//!        `records/K`; CYC is cycles per iteration from `core`.
//!
//! OPTS: --machine i9|vm|cg (vm: the research VM; cg: Cachegrind's two levels, --D1=32768,8,64 --LL=262144,4,64)
//!       --cores K (logs run on K cores, log i on core i mod K, sharing the last level)
//!       --prefetch none|stream   --virtual (no physical page mapping)   --passes P   --seed S
//!       --fill-buffers F (latency: misses in flight)   --l3-latency CYCLES (override L3 latency)
//!       --ipc F (compute: default instructions/cycle, default 4.0)   --stage-ipc STAGE=F
//!       --stage-insns STAGE=COUNT   --insns-per-rec [STAGE=]F   --scale-insns STAGE=N/D
//!       --only STAGE[,STAGE] (keep only listed stages)   --drop-stage STAGE[,STAGE] (remove listed stages)
//!       --drop-region REGION[,REGION] (remove accesses in listed regions)
//!       --scale REGION=N/D (what if the region's elements were N/D their size; repeatable)
//!       --ring [STAGES:]REGION=BYTES (fold addresses in REGION modulo BYTES; repeatable)
//!       --thin-stores STAGE=N/D (keep N/D of stores in STAGE; repeatable)
//!       --thin-stage STAGE=N/D (keep N/D of records in STAGE; repeatable)
//!       --bin-stage STAGE=WINDOW (sort records by cache line within WINDOW-record chunks; repeatable)
//!       --bypass-cache REGION[,REGION] (stores to REGION bypass caches, non-temporal)
//!       --stagger (phase-stagger each core's start offset)
//!       --shared-region REGION[,REGION] (map REGION to shared frames per --share-group G cores)
//!       --share-group G (cores per shared-region group, default 2; 0 = all cores)
//!       --rotate-region REGION=W (rotate REGION across W distinct physical slots across blocks/passes)
//!       --partition-l3 (partition L3 sets evenly across physical cores)
//!       --smt N (hardware threads sharing each physical core's L1+L2, default 1)
//!       --interleave Q (interleave multiple logs on one core in chunks of Q records)
//!       --l3 lru|dip (the last level's insertion policy; default lru)   --non-inclusive (L3 does not back-invalidate)
//!       --l3-ns K:NS[,K:NS...]  --dram-ns K:NS[,K:NS...]  (latency: load-dependent L3 and DRAM
//!         latencies, ns against busy cores K, linear between points, read at --busy K, default
//!         the --cores count, and converted at the machine's clock)   --ghz G (the clock)
//!       --l3-queue L0:S (latency: L3 latency against requests in flight, closed-queue MVA; with
//!         --queue-ipc F, --queue-insns-per-rec F and --queue-scale K)   --dram-exposed F
//!       --computed STAGE=IPB:IPC (latency: the stage priced from bytes and instructions)
use projectors::cache::{self, Machine, Prefetch};
use projectors::calibrate::{self, Queue};
use projectors::compute::{self, ComputeOpts};
use projectors::{core_model, footprint, latency, log::Log, parallel_alloc};
use std::path::Path;

fn load(p: &str) -> Log {
    Log::read(Path::new(p)).unwrap_or_else(|e| {
        eprintln!("{e}");
        std::process::exit(1)
    })
}

struct Opts {
    machine: Machine,
    copts: cache::Options,
    comp: ComputeOpts,
    fill_buffers: Option<usize>,
    only: Option<String>,
    drop_stage: Vec<String>,
    drop_region: Vec<String>,
    scale: Vec<(String, u64, u64)>,
    ring: Vec<(Option<String>, String, u64)>,
    thin_stores: Vec<(String, u64, u64)>,
    thin_stage: Vec<(String, u64, u64)>,
    bin_stage: Vec<(String, usize)>,
    logs: Vec<String>,
    l3_ns: Option<Vec<(f64, f64)>>,
    dram_ns: Option<Vec<(f64, f64)>>,
    busy: Option<f64>,
    l3_queue: Option<Queue>,
    queue_ipc: f64,
    queue_scale: f64,
    queue_insns_per_rec: Option<f64>,
    computed: Vec<(String, f64, f64)>,
}

/// `K:NS,K:NS,...`, sorted by K
fn curve(s: &str) -> Vec<(f64, f64)> {
    let mut c: Vec<(f64, f64)> = s
        .split(',')
        .map(|p| {
            let (k, v) = p.split_once(':').unwrap_or_else(|| panic!("curve point {p}: want K:NS"));
            (k.parse().unwrap(), v.parse().unwrap())
        })
        .collect();
    c.sort_by(|a, b| a.0.total_cmp(&b.0));
    c
}

/// the curve at `k`, linear between its points and flat beyond its ends
fn at(c: &[(f64, f64)], k: f64) -> f64 {
    if k <= c[0].0 {
        return c[0].1;
    }
    for w in c.windows(2) {
        if k <= w[1].0 {
            return w[0].1 + (w[1].1 - w[0].1) * (k - w[0].0) / (w[1].0 - w[0].0);
        }
    }
    c[c.len() - 1].1
}

fn parse_ratio(x: &str) -> (String, u64, u64) {
    let (r, f) = x.split_once('=').unwrap_or_else(|| panic!("expected NAME=N/D, got {x}"));
    let (n, d) = f.split_once('/').unwrap_or_else(|| panic!("expected N/D, got {f}"));
    (r.to_string(), n.parse().unwrap(), d.parse().unwrap())
}

fn parse_ring(x: &str) -> (Option<String>, String, u64) {
    let (lhs, b) = x.split_once('=').unwrap_or_else(|| panic!("expected [STAGES:]REGION=BYTES, got {x}"));
    let bytes: u64 = b.parse().unwrap();
    if let Some((st, reg)) = lhs.split_once(':') {
        (Some(st.to_string()), reg.to_string(), bytes)
    } else {
        (None, lhs.to_string(), bytes)
    }
}

fn opts(a: &[String]) -> Opts {
    let mut o = Opts {
        machine: Machine::i9_10900k(),
        copts: cache::Options::default(),
        comp: ComputeOpts::default(),
        fill_buffers: None,
        only: None,
        drop_stage: Vec::new(),
        drop_region: Vec::new(),
        scale: Vec::new(),
        ring: Vec::new(),
        thin_stores: Vec::new(),
        thin_stage: Vec::new(),
        bin_stage: Vec::new(),
        logs: vec![],
        l3_ns: None,
        dram_ns: None,
        busy: None,
        l3_queue: None,
        queue_ipc: 4.0,
        queue_scale: 1.0,
        queue_insns_per_rec: None,
        computed: Vec::new(),
    };
    let mut i = 0;
    while i < a.len() {
        let v = || a.get(i + 1).cloned().unwrap_or_default();
        match a[i].as_str() {
            "--machine" => {
                o.machine = match v().as_str() {
                    "i9" => Machine::i9_10900k(),
                    "vm" => Machine::xeon_vm(),
                    "genson-vm" => Machine::genson_vm(),
                    "genson-vm-v2-2" => Machine::genson_vm_v2_2(),
                    "cg" => Machine::cachegrind_like(
                        cache::Level { bytes: 32768, ways: 8, latency: 1.0 },
                        cache::Level { bytes: 262_144, ways: 4, latency: 1.0 },
                    ),
                    m => panic!("unknown machine {m}"),
                };
                i += 1;
            }
            "--cores" => { o.copts.cores = v().parse().unwrap(); i += 1; }
            "--prefetch" => { o.copts.prefetch = if v() == "stream" { Prefetch::Stream } else { Prefetch::None }; i += 1; }
            "--virtual" => o.copts.physical = false,
            "--passes" => { o.copts.passes = v().parse().unwrap(); i += 1; }
            "--seed" => { o.copts.seed = v().parse().unwrap(); i += 1; }
            "--non-inclusive" => o.machine.inclusive_l3 = false,
            "--l3" => { o.copts.l3_policy = if v() == "dip" { cache::Policy::Dip } else { cache::Policy::Lru }; i += 1; }
            "--l3-latency" => { o.machine.l3.latency = v().parse().unwrap(); i += 1; }
            "--ipc" => { o.comp.ipc = v().parse().unwrap(); i += 1; }
            "--stage-ipc" => {
                let x = v();
                let (s, val) = x.split_once('=').unwrap();
                o.comp.stage_ipc.insert(s.to_string(), val.parse().unwrap());
                i += 1;
            }
            "--stage-insns" => {
                let x = v();
                let (s, val) = x.split_once('=').unwrap();
                o.comp.stage_insns.insert(s.to_string(), val.parse().unwrap());
                i += 1;
            }
            "--insns-per-rec" => {
                let x = v();
                if let Some((s, val)) = x.split_once('=') {
                    o.comp.stage_insns_per_rec.insert(s.to_string(), val.parse().unwrap());
                } else {
                    o.comp.default_insns_per_rec = Some(x.parse().unwrap());
                }
                i += 1;
            }
            "--scale-insns" => { o.comp.scale_insns.push(parse_ratio(&v())); i += 1; }
            "--scale" => { o.scale.push(parse_ratio(&v())); i += 1; }
            "--ring" => { o.ring.push(parse_ring(&v())); i += 1; }
            "--thin-stores" => { o.thin_stores.push(parse_ratio(&v())); i += 1; }
            "--thin-stage" => { o.thin_stage.push(parse_ratio(&v())); i += 1; }
            "--bin-stage" => {
                let x = v();
                let (s, w) = x.split_once('=').unwrap();
                o.bin_stage.push((s.to_string(), w.parse().unwrap()));
                i += 1;
            }
            "--only" => { o.only = Some(v()); i += 1; }
            "--drop-stage" => { o.drop_stage.push(v()); i += 1; }
            "--drop-region" => { o.drop_region.push(v()); i += 1; }
            "--bypass-cache" => {
                o.copts.bypass_store_regions.extend(v().split(',').map(|s| s.to_string()));
                i += 1;
            }
            "--stagger" => o.copts.stagger = true,
            "--shared-region" => {
                o.copts.shared_regions.extend(v().split(',').map(|s| s.to_string()));
                i += 1;
            }
            "--share-group" => { o.copts.share_group = v().parse().unwrap(); i += 1; }
            "--rotate-region" => {
                let x = v();
                let (r, w) = x.split_once('=').unwrap();
                o.copts.rotate_region = Some((r.to_string(), w.parse().unwrap()));
                i += 1;
            }
            "--partition-l3" => o.copts.partition_l3 = true,
            "--smt" => { o.copts.smt = v().parse().unwrap(); i += 1; }
            "--interleave" => { o.copts.interleave_quantum = v().parse().unwrap(); i += 1; }
            "--fill-buffers" => { o.fill_buffers = Some(v().parse().unwrap()); i += 1; }
            "--l3-ns" => { o.l3_ns = Some(curve(&v())); i += 1; }
            "--dram-ns" => { o.dram_ns = Some(curve(&v())); i += 1; }
            "--busy" => { o.busy = Some(v().parse().unwrap()); i += 1; }
            "--ghz" => { o.machine.ghz = v().parse().unwrap(); i += 1; }
            "--dram-exposed" => { o.machine.dram_exposed = v().parse().unwrap(); i += 1; }
            "--l3-queue" => {
                let x = v();
                let (a, b) = x.split_once(':').unwrap_or_else(|| panic!("--l3-queue L0_NS:S_NS, got {x}"));
                o.l3_queue = Some(Queue { l0_ns: a.parse().unwrap(), s_ns: b.parse().unwrap() });
                i += 1;
            }
            "--queue-scale" => { o.queue_scale = v().parse().unwrap(); i += 1; }
            "--queue-ipc" => { o.queue_ipc = v().parse().unwrap(); i += 1; }
            "--queue-insns-per-rec" => { o.queue_insns_per_rec = Some(v().parse().unwrap()); i += 1; }
            "--computed" => {
                let x = v();
                let (st, f) = x.split_once('=').unwrap_or_else(|| panic!("--computed STAGE=IPB:IPC, got {x}"));
                let (ipb, ipc) = f.split_once(':').unwrap_or_else(|| panic!("--computed STAGE=IPB:IPC, got {x}"));
                o.computed.push((st.to_string(), ipb.parse().unwrap(), ipc.parse().unwrap()));
                i += 1;
            }
            x => o.logs.push(x.to_string()),
        }
        i += 1;
    }
    // load-dependent latencies: read at the busy cores, in cycles at the machine's clock
    let busy = o.busy.unwrap_or(o.copts.cores as f64);
    if let Some(c) = &o.l3_ns {
        o.machine.l3.latency = at(c, busy) * o.machine.ghz;
    }
    if let Some(c) = &o.dram_ns {
        o.machine.dram_latency = at(c, busy) * o.machine.ghz;
    }
    o
}

/// instructions of a log for the queue's time: `--queue-insns-per-rec`, else `meta instructions`
fn insns(l: &Log, o: &Opts) -> f64 {
    if let Some(f) = o.queue_insns_per_rec {
        return f * l.recs.len() as f64;
    }
    // only stages that still have records (after --only / --drop-stage)
    let mut live = vec![false; 256];
    for r in &l.recs {
        live[usize::from(r.stage)] = true;
    }
    let m = compute::parse_meta_insns(l);
    l.stages.iter().enumerate().filter(|(i, _)| live[*i]).map(|(_, s)| m.get(s).copied().unwrap_or(0)).sum::<u64>() as f64
}

/// (stage, bytes covered, cycles) for each `--computed STAGE=IPB:IPC` present in the log
fn computed_stages(l: &Log, o: &Opts) -> Vec<(String, u64, f64)> {
    let mut out = vec![];
    for (s, ipb, ipc) in &o.computed {
        let Some(id) = l.stages.iter().position(|x| x == s) else { continue };
        // the bytes the stage covers: its distinct 64-byte lines, loads and stores (a pass that
        // rereads its data, or expands it in place, is still priced once a byte)
        let mut lines = std::collections::HashSet::new();
        for r in l.recs.iter().filter(|r| usize::from(r.stage) == id) {
            for line in (r.addr >> 6)..=((r.addr + u64::from(r.size).max(1) - 1) >> 6) {
                lines.insert(line);
            }
        }
        let bytes = 64 * lines.len() as u64;
        out.push((s.clone(), bytes, bytes as f64 * ipb / ipc));
    }
    out
}

fn transform_log(mut l: Log, o: &Opts) -> Log {
    if let Some(s) = &o.only {
        l = l.only_stage(s);
    }
    for s in &o.drop_stage {
        l = l.drop_stage(s);
    }
    for r in &o.drop_region {
        l = l.drop_region(r);
    }
    for (r, n, d) in &o.scale {
        l = l.scale_region(r, *n, *d);
    }
    for (st, r, b) in &o.ring {
        l = l.ring_region(st.as_deref(), r, *b);
    }
    for (s, n, d) in &o.thin_stores {
        l = l.thin_stores(s, *n, *d);
    }
    for (s, n, d) in &o.thin_stage {
        l = l.thin_stage(s, *n, *d);
    }
    for (s, w) in &o.bin_stage {
        l = l.bin_stage(s, *w);
    }
    l
}

fn main() {
    let a: Vec<String> = std::env::args().collect();
    match a.get(1).map(|s| s.as_str()) {
        Some("text") => {
            let l = load(&a[2]);
            let k: usize = a.get(3).map_or(20, |x| x.parse().unwrap());
            for (key, v) in &l.meta {
                println!("meta {key} {v}");
            }
            for r in &l.regions {
                println!("region {} {} {:#x} {}", r.id, r.name, r.base, r.bytes);
            }
            println!("index\tkind\tstage\taddr\tsize\tregion\toffset\tdep");
            for (i, r) in l.recs.iter().take(k).enumerate() {
                let g = l.region_of(r.addr);
                println!("{i}\t{}\t{}\t{:#x}\t{}\t{}\t{}\t{}", if r.is_load() { "L" } else { "S" }, l.stage_name(r.stage), r.addr, r.size,
                    g.map_or("-", |g| g.name.as_str()), g.map_or(0, |g| r.addr - g.base),
                    if r.dep == u32::MAX { "-".into() } else { r.dep.to_string() });
            }
        }
        Some("footprint") => {
            let o = opts(&a[2..]);
            for p in &o.logs {
                let l = transform_log(load(p), &o);
                print!("{}", footprint::report(&l, &footprint::project(&l)));
            }
        }
        Some("cache") => {
            let o = opts(&a[2..]);
            let logs: Vec<Log> = o.logs.iter().map(|p| transform_log(load(p), &o)).collect();
            let refs: Vec<&Log> = logs.iter().collect();
            let r = cache::run(&o.machine, &refs, &o.copts);
            print!("{}", cache::report(&o.machine, &refs, &r));
        }
        Some("latency") => {
            let o = opts(&a[2..]);
            let raw: Vec<Log> = o.logs.iter().map(|p| transform_log(load(p), &o)).collect();
            // computed stages: priced from bytes and instructions, then out of the replay
            let computed: Vec<Vec<(String, u64, f64)>> = raw.iter().map(|l| computed_stages(l, &o)).collect();
            let logs: Vec<Log> = raw.into_iter().map(|mut l| { for (s, _, _) in &o.computed { l = l.drop_stage(s); } l }).collect();
            let refs: Vec<&Log> = logs.iter().collect();
            let r = cache::run(&o.machine, &refs, &o.copts);
            let mut p = latency::Params::of(&o.machine);
            if let Some(f) = o.fill_buffers {
                p.fill_buffers = f;
            }
            let mut m = o.machine.clone();
            let mut inflight = None;
            if let Some(q) = &o.l3_queue {
                let cores: Vec<calibrate::Core> = logs
                    .iter()
                    .enumerate()
                    .map(|(i, l)| calibrate::Core {
                        n3: (o.queue_scale * r.levels[i].iter().filter(|&&v| v >= 3).count() as f64).round() as u64,
                        insn_cycles: insns(l, &o) / o.queue_ipc,
                    })
                    .collect();
                let base = m.l3.latency;
                let (l3, n) = calibrate::fixed_point(q, base, &cores, |i, lat| {
                    let mut mm = m.clone();
                    mm.l3.latency = lat;
                    latency::project(&mm, p, &logs[i], &r.levels[i]).cycles + computed[i].iter().map(|x| x.2).sum::<f64>()
                });
                m.l3.latency = l3;
                inflight = Some((n, l3 / base, cores));
            }
            println!("# machine {}: L1 {} L2 {} L3 {:.1} cycles, DRAM {:.1} cycles, {} GHz, DRAM exposed {}", m.name, m.l1.latency, m.l2.latency, m.l3.latency, m.dram_latency, m.ghz, m.dram_exposed);
            if let Some((n, ratio, cores)) = &inflight {
                println!("# l3-queue: {n:.2} requests in flight at the fixed point, L3 latency x{ratio:.4}; per core n3 {:?}", cores.iter().map(|c| c.n3).collect::<Vec<_>>());
            }
            for (i, l) in logs.iter().enumerate() {
                println!("## log {i}: {}", o.logs[i]);
                let mut lat = latency::project(&m, p, l, &r.levels[i]);
                let extra: f64 = computed[i].iter().map(|x| x.2).sum();
                for (s, bytes, cyc) in &computed[i] {
                    println!("computed\t{s}\t{bytes} bytes\t{cyc:.0} cycles ({:.1} us)", cyc / m.ghz / 1000.0);
                }
                lat.cycles += extra;
                print!("{}", latency::report(l, &lat));
            }
        }
        Some("compute") => {
            let o = opts(&a[2..]);
            let logs: Vec<Log> = o.logs.iter().map(|p| transform_log(load(p), &o)).collect();
            let refs: Vec<&Log> = logs.iter().collect();
            let r = cache::run(&o.machine, &refs, &o.copts);
            let mut p = latency::Params::of(&o.machine);
            if let Some(f) = o.fill_buffers {
                p.fill_buffers = f;
            }
            for (i, l) in logs.iter().enumerate() {
                println!("## log {i}: {}", o.logs[i]);
                let lat = latency::project(&o.machine, p, l, &r.levels[i]);
                print!("{}", compute::report(&compute::project(&o.machine, p, l, &lat, &o.comp)));
            }
        }
        Some("core") => {
            let mut co = core_model::Opts::default();
            let mut tsv = false;
            let mut pos: Vec<String> = vec![];
            let mut i = 2;
            while i < a.len() {
                let v = |k: usize| a.get(k).cloned().unwrap_or_else(|| panic!("{} wants a value", a[k - 1]));
                match a[i].as_str() {
                    "--cpu" => { co.cpu = v(i + 1); i += 1; }
                    "--mca" => { co.mca = v(i + 1); i += 1; }
                    "--uica" => { co.uica = Some(v(i + 1)); i += 1; }
                    "--paths" => { co.max_paths = v(i + 1).parse().unwrap(); i += 1; }
                    "--seq" => { co.seq_len = v(i + 1).parse().unwrap(); i += 1; }
                    "--iterations" => { co.hz.iterations = v(i + 1).parse().unwrap(); i += 1; }
                    "--stlf-penalty" => { co.hz.stlf_fail_penalty = v(i + 1).parse().unwrap(); i += 1; }
                    "--load-latency" => { co.hz.load_latency = v(i + 1).parse().unwrap(); i += 1; }
                    "--min-insns" => { co.min_insns = v(i + 1).parse().unwrap(); i += 1; }
                    "--quiet-paths" => co.quiet_paths = true,
                    "--branch-penalty" => { co.branch_penalty = v(i + 1).parse().unwrap(); i += 1; }
                    "--dispatch" => { co.dispatch = v(i + 1).parse().unwrap(); i += 1; }
                    "--branch-probs" => {
                        let t = std::fs::read_to_string(v(i + 1)).expect("--branch-probs FILE");
                        for line in t.lines().filter(|l| l.starts_with("#calls\t")) {
                            let w: Vec<&str> = line.splitn(3, '\t').collect();
                            co.calls.insert(w[2].to_string(), w[1].parse().expect("calls"));
                        }
                        for line in t.lines().filter(|l| !l.trim().is_empty() && !l.starts_with('#')) {
                            let w: Vec<&str> = line.split_whitespace().collect();
                            let addr = u64::from_str_radix(w[0].trim_start_matches("0x"), 16).expect("hex branch address");
                            co.profile.insert(addr, w[1].parse().expect("probability taken"));
                            if let Some(n) = w.get(2) {
                                co.exec.insert(addr, n.parse().expect("executions"));
                            }
                            if let Some(r) = w.get(3) {
                                co.mispredict.insert(addr, r.parse().expect("mispredict rate"));
                            }
                        }
                        i += 1;
                    }
                    "--tsv" => tsv = true,
                    "--all-loops" => co.all_loops = true,
                    "--func-body" => co.func_body = true,
                    "--range" => {
                        let x = v(i + 1);
                        let (lo, hi) = x.split_once('-').expect("--range LO-HI");
                        let h = |s: &str| u64::from_str_radix(s.trim_start_matches("0x"), 16).expect("hex address");
                        co.range = Some((h(lo), h(hi)));
                        i += 1;
                    }
                    x => pos.push(x.to_string()),
                }
                i += 1;
            }
            if pos.len() < 2 {
                eprintln!("usage: projectors core [COPTS] BIN SYMBOL...");
                std::process::exit(2);
            }
            match core_model::analyse(&pos[0], &pos[1..], &co) {
                Ok(r) => print!("{}", if tsv { core_model::tsv(&r, &co) } else { core_model::report(&r, &co) }),
                Err(e) => {
                    eprintln!("{e}");
                    std::process::exit(1);
                }
            }
        }
        Some("combine") => {
            // --core STAGE=CYC:ITERS (STAGE `all`: the whole log), the rest as for latency
            let mut cores: Vec<(String, f64, String)> = vec![];
            let mut rest: Vec<String> = vec![];
            let mut i = 2;
            while i < a.len() {
                if a[i] == "--core" {
                    let x = a.get(i + 1).cloned().expect("--core STAGE=CYC:ITERS");
                    let (st, r) = x.split_once('=').expect("--core STAGE=CYC:ITERS");
                    let (c, n) = r.split_once(':').expect("--core STAGE=CYC:ITERS");
                    cores.push((st.to_string(), c.parse().unwrap(), n.to_string()));
                    i += 2;
                } else {
                    rest.push(a[i].clone());
                    i += 1;
                }
            }
            let o = opts(&rest);
            let logs: Vec<Log> = o.logs.iter().map(|p| transform_log(load(p), &o)).collect();
            let refs: Vec<&Log> = logs.iter().collect();
            let r = cache::run(&o.machine, &refs, &o.copts);
            let mut p = latency::Params::of(&o.machine);
            if let Some(f) = o.fill_buffers {
                p.fill_buffers = f;
            }
            for (li, l) in logs.iter().enumerate() {
                println!("## log {li}: {}", o.logs[li]);
                let lat = latency::project(&o.machine, p, l, &r.levels[li]);
                let l1: Vec<u8> = r.levels[li].iter().map(|&v| if v == 0 { 0 } else { 1 }).collect();
                let lat1 = latency::project(&o.machine, p, l, &l1);
                print!("{}", core_model::combine(l, &lat, &lat1, &cores, o.machine.ghz));
            }
        }
        Some("parallel-alloc") => {
            let mut opts = parallel_alloc::Opts::default();
            let mut sched_path: Option<String> = None;
            let mut alloc_path: Option<String> = None;
            let mut i = 2;
            while i < a.len() {
                let v = || a.get(i + 1).cloned().unwrap_or_default();
                match a[i].as_str() {
                    "--sched" => { sched_path = Some(v()); i += 1; }
                    "--alloc" => { alloc_path = Some(v()); i += 1; }
                    "--threads" => { opts.target_threads = Some(v().parse().unwrap()); i += 1; }
                    "--drop-stage" => { opts.drop_stages.push(v()); i += 1; }
                    "--scale-stage" => { opts.scale_stages.push(parse_ratio(&v())); i += 1; }
                    "--purge-off" => opts.purge_off = true,
                    "--zero-imbalance" => opts.zero_imbalance = true,
                    "--barrier-ns-2t" => { opts.probe.barrier_ns_2t = v().parse().unwrap(); i += 1; }
                    "--barrier-ns-4t" => { opts.probe.barrier_ns_4t = v().parse().unwrap(); i += 1; }
                    "--chunk-ns-2t" => { opts.probe.chunk_ns_2t = v().parse().unwrap(); i += 1; }
                    "--chunk-ns-4t" => { opts.probe.chunk_ns_4t = v().parse().unwrap(); i += 1; }
                    "--minflt-ns" => { opts.probe.minflt_ns = v().parse().unwrap(); i += 1; }
                    "--purge-ns-per-mb" => { opts.probe.purge_ns_per_mb = v().parse().unwrap(); i += 1; }
                    "--bw-contention" => { opts.probe.bw_contention = v().parse().unwrap(); i += 1; }
                    "--add-intermediate" => {
                        let x = v();
                        let parts: Vec<&str> = x.split(':').collect();
                        if parts.len() != 5 {
                            eprintln!("--add-intermediate expects NAME:ALLOC_MB:PEAK_MB:BUILD_US:DROP_US");
                            std::process::exit(2);
                        }
                        opts.intermediates.push(parallel_alloc::Intermediate {
                            name: parts[0].to_string(),
                            alloc_mb: parts[1].parse().unwrap(),
                            peak_mb: parts[2].parse().unwrap(),
                            build_us: parts[3].parse().unwrap(),
                            drop_us: parts[4].parse().unwrap(),
                        });
                        i += 1;
                    }
                    other => {
                        if sched_path.is_none() {
                            sched_path = Some(other.to_string());
                        } else {
                            eprintln!("unknown parallel-alloc arg: {other}");
                            std::process::exit(2);
                        }
                    }
                }
                i += 1;
            }
            let sp = sched_path.expect("usage: projectors parallel-alloc --sched SCHED [--alloc ALLOC] ...");
            let sched = parallel_alloc::SchedLog::read(Path::new(&sp)).unwrap_or_else(|e| {
                eprintln!("{e}");
                std::process::exit(1);
            });
            let alloc = alloc_path.map(|ap| {
                parallel_alloc::AllocLog::read(Path::new(&ap)).unwrap_or_else(|e| {
                    eprintln!("{e}");
                    std::process::exit(1);
                })
            });
            let r = parallel_alloc::project(&sched, alloc.as_ref(), &opts);
            print!("{}", parallel_alloc::format_report(&r));
        }
        _ => {
            eprintln!("usage: projectors text|footprint|cache|latency|compute|core|combine|parallel-alloc ... (see src/main.rs)");
            std::process::exit(2);
        }
    }
}
