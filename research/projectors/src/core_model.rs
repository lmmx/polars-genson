//! The core projector: what the CPU core does with a compiled loop, from the binary alone.
//!
//! Inputs are an ELF binary and function symbols (or an explicit address range). For each
//! innermost loop of each function it extracts the loop body from the disassembly, runs llvm-mca
//! (and uiCA when given) for a stated CPU model, runs the assembly check and recurrence of
//! [`crate::hazard`], and reports cycles per iteration, the bottleneck and the critical chain.
//! Knows nothing of the program that was compiled.
use crate::asm::{self, Cfg, Func, Insn, Loop, Path};
use crate::hazard::{self, Check, Kind};
use std::fmt::Write as _;
use std::process::Command;

#[derive(Clone, Debug)]
pub struct Opts {
    pub cpu: String,
    pub mca: String,
    pub uica: Option<String>,
    pub max_paths: usize,
    pub seq_len: usize,
    pub mca_iterations: usize,
    pub range: Option<(u64, u64)>,
    pub hz: hazard::Params,
    pub min_insns: usize,
    pub quiet_paths: bool,
    /// llvm-mca -dispatch (0: the model's own width)
    pub dispatch: usize,
    /// every natural loop, not only the innermost (or, with a profile, the hot ones)
    pub all_loops: bool,
    /// branch address -> probability taken (from a profile)
    pub profile: std::collections::HashMap<u64, f64>,
    /// function name -> calls (from a profile)
    pub calls: std::collections::HashMap<String, f64>,
    /// branch address -> executions (from a profile)
    pub exec: std::collections::HashMap<u64, f64>,
    /// branch address -> mispredicts per execution (from a profile's simulated predictor)
    pub mispredict: std::collections::HashMap<u64, f64>,
    /// cycles lost per mispredicted branch
    pub branch_penalty: f64,
    /// analyze loop-free functions as a straight-line region when no natural loops are found
    pub func_body: bool,
}

fn default_mca() -> String {
    for cand in ["llvm-mca", "llvm-mca-18", "llvm-mca-19", "llvm-mca-17"] {
        if let Ok(st) = std::process::Command::new(cand)
            .arg("--version")
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status()
        {
            if st.success() {
                return cand.into();
            }
        }
    }
    "llvm-mca".into()
}

impl Default for Opts {
    fn default() -> Self {
        Opts {
            cpu: "skylake".into(),
            mca: default_mca(),
            uica: None,
            max_paths: 32,
            seq_len: 32,
            mca_iterations: 20,
            range: None,
            hz: hazard::Params::default(),
            min_insns: 1,
            quiet_paths: false,
            dispatch: 4,
            all_loops: false,
            profile: Default::default(),
            mispredict: Default::default(),
            exec: Default::default(),
            calls: Default::default(),
            branch_penalty: 16.0,
            func_body: false,
        }
    }
}

#[derive(Clone, Debug, Default)]
pub struct Mca {
    pub iterations: f64,
    pub instructions: f64,
    pub cycles: f64,
    pub uops: f64,
    pub dispatch_width: f64,
    pub ipc: f64,
    pub block_rthroughput: f64,
    pub resource_pct: f64,
    pub data_dep_pct: f64,
    pub reg_dep_pct: f64,
    pub mem_dep_pct: f64,
    /// most loaded resource and its cycles per iteration of the region
    pub top_port: String,
    pub top_port_cycles: f64,
    /// per instruction of the region: (uops, latency)
    pub info: Vec<(f64, f64)>,
    /// critical sequence: (region index, annotation)
    pub critical: Vec<(usize, String)>,
    pub ok: bool,
    pub err: String,
}

fn num_after(s: &str, key: &str) -> Option<f64> {
    let l = s.lines().find(|l| l.trim_start().starts_with(key))?;
    l[l.find(key)? + key.len()..].trim().trim_start_matches(':').trim().split_whitespace().next()?.parse().ok()
}

fn pct_after(s: &str, key: &str) -> f64 {
    s.lines()
        .find(|l| l.trim_start().starts_with(key))
        .and_then(|l| {
            let a = l.find('[')?;
            let b = l.find('%')?;
            l[a + 1..b].trim().parse().ok()
        })
        .unwrap_or(0.0)
}

/// Run llvm-mca on `lines` (Intel syntax), `iters` iterations.
pub fn run_mca(o: &Opts, lines: &[String], iters: usize, noalias: bool) -> Mca {
    let mut src = String::from(".intel_syntax noprefix\n");
    for l in lines {
        src.push_str(l);
        src.push('\n');
    }
    src.push_str(".Lt:\n");
    let dir = std::env::temp_dir();
    let path = dir.join(format!("core-projector-{}-{}.s", std::process::id(), rand_tag(&src)));
    if let Err(e) = std::fs::write(&path, &src) {
        return Mca { err: e.to_string(), ..Default::default() };
    }
    let out = Command::new(&o.mca)
        .arg(format!("-mcpu={}", o.cpu))
        .arg(format!("-iterations={iters}"))
        .arg("-bottleneck-analysis")
        .arg("-instruction-info")
        .arg("-resource-pressure")
        .arg("-timeline=false")
        .arg(format!("-noalias={noalias}"))
        .args(if o.dispatch > 0 { vec![format!("-dispatch={}", o.dispatch)] } else { vec![] })
        .arg(&path)
        .output();
    let _ = std::fs::remove_file(&path);
    let out = match out {
        Ok(x) => x,
        Err(e) => return Mca { err: format!("{}: {e}", o.mca), ..Default::default() },
    };
    let s = String::from_utf8_lossy(&out.stdout).to_string();
    if !out.status.success() {
        return Mca { err: String::from_utf8_lossy(&out.stderr).lines().take(3).collect::<Vec<_>>().join(" | "), ..Default::default() };
    }
    parse_mca(&s)
}

fn rand_tag(s: &str) -> u64 {
    let mut h: u64 = 1469598103934665603;
    for b in s.bytes() {
        h ^= b as u64;
        h = h.wrapping_mul(1099511628211);
    }
    h
}

pub fn parse_mca(s: &str) -> Mca {
    let mut m = Mca { ok: true, ..Default::default() };
    m.iterations = num_after(s, "Iterations:").unwrap_or(1.0);
    m.instructions = num_after(s, "Instructions:").unwrap_or(0.0);
    m.cycles = num_after(s, "Total Cycles:").unwrap_or(0.0);
    m.uops = num_after(s, "Total uOps:").unwrap_or(0.0);
    m.dispatch_width = num_after(s, "Dispatch Width:").unwrap_or(0.0);
    m.ipc = num_after(s, "IPC:").unwrap_or(0.0);
    m.block_rthroughput = num_after(s, "Block RThroughput:").unwrap_or(0.0);
    m.resource_pct = pct_after(s, "Resource Pressure");
    m.data_dep_pct = pct_after(s, "Data Dependencies:");
    m.reg_dep_pct = pct_after(s, "- Register Dependencies");
    m.mem_dep_pct = pct_after(s, "- Memory Dependencies");
    // instruction info
    let mut lines = s.lines();
    while let Some(l) = lines.next() {
        if l.starts_with("[1]") && l.contains("Instructions:") {
            for r in lines.by_ref() {
                let w: Vec<&str> = r.split_whitespace().collect();
                if w.len() < 3 {
                    break;
                }
                match (w[0].parse::<f64>(), w[1].parse::<f64>()) {
                    (Ok(u), Ok(lat)) => m.info.push((u, lat)),
                    _ => break,
                }
            }
            break;
        }
    }
    // resource pressure per iteration
    let names: Vec<(String, String)> = s
        .lines()
        .filter_map(|l| {
            let t = l.trim();
            if t.starts_with('[') && t.contains("- ") && !t.contains('%') {
                let (a, b) = t.split_once("- ")?;
                Some((a.trim().to_string(), b.trim().to_string()))
            } else {
                None
            }
        })
        .collect();
    let mut it = s.lines();
    while let Some(l) = it.next() {
        if l.starts_with("Resource pressure per iteration:") {
            let hdr = it.next().unwrap_or("");
            let vals = it.next().unwrap_or("");
            let h: Vec<&str> = hdr.split_whitespace().collect();
            let v: Vec<&str> = vals.split_whitespace().collect();
            for (k, x) in h.iter().zip(v.iter()) {
                if let Ok(c) = x.parse::<f64>() {
                    if c > m.top_port_cycles {
                        m.top_port_cycles = c;
                        m.top_port = names.iter().find(|n| n.0 == *k).map(|n| n.1.clone()).unwrap_or(k.to_string());
                    }
                }
            }
            break;
        }
    }
    // critical sequence
    let mut in_crit = false;
    for l in s.lines() {
        if l.starts_with("Critical sequence") {
            in_crit = true;
            continue;
        }
        if in_crit {
            if l.starts_with("Instruction Info") {
                break;
            }
            if l.contains("+---->") || l.contains("+----<") {
                let t = l.split(['<', '>']).last().unwrap_or("").trim();
                if let Some(dot) = t.find('.') {
                    if let Ok(k) = t[..dot].trim().parse::<usize>() {
                        let ann = l.find("##").map(|p| l[p + 2..].trim().to_string()).unwrap_or_default();
                        m.critical.push((k, ann));
                    }
                }
            }
        }
    }
    m
}

impl Mca {
    pub fn cycles_per_iter(&self, insns_per_iter: f64) -> f64 {
        if self.instructions > 0.0 && insns_per_iter > 0.0 {
            self.cycles / (self.instructions / insns_per_iter)
        } else {
            0.0
        }
    }
}

#[derive(Clone, Debug)]
pub struct PathResult {
    pub path: Path,
    pub insns: usize,
    pub mca: Mca,
    pub mca_alias: Mca,
    pub cycles: f64,
    pub cycles_alias: f64,
}

#[derive(Clone, Debug)]
pub struct LoopResult {
    pub func: String,
    pub index: usize,
    pub header: u64,
    pub lo: u64,
    pub hi: u64,
    pub body_insns: usize,
    pub paths: Vec<PathResult>,
    /// expected instructions per iteration (over call-free paths)
    pub insns_per_iter: f64,
    /// llvm-mca on the probability-ordered sequence of call-free paths
    pub mixed: Mca,
    pub mixed_cycles: f64,
    pub mixed_cycles_alias: f64,
    pub uica: Option<f64>,
    pub check: Check,
    pub estimate: f64,
    pub bottleneck: String,
    pub cold_share: f64,
    /// mispredicts per iteration and their cycles, when a profile gave rates
    pub mispredicts: f64,
    pub branch_cycles: Option<f64>,
    pub interval: f64,
    pub interval_nobranch: f64,
    /// executions of the loop's most-executed profiled branch (its trips), 0 without a profile
    pub heat: f64,
}

#[derive(Clone, Debug)]
pub struct FuncResult {
    pub name: String,
    pub insns: usize,
    pub rsp_refs: usize,
    pub rsp_loads: usize,
    pub rsp_stores: usize,
    pub calls: usize,
    pub frame: i64,
    pub loops: Vec<LoopResult>,
}

fn frame_size(f: &Func) -> i64 {
    f.insns
        .iter()
        .take(16)
        .find_map(|i| {
            if i.mnem == "sub" {
                if let (Some(asm::Opnd::Reg(r)), Some(asm::Opnd::Imm(k))) = (i.ops.first(), i.ops.get(1)) {
                    if r == "rsp" {
                        return Some(*k);
                    }
                }
            }
            None
        })
        .unwrap_or(0)
}

pub fn analyse(bin: &str, syms: &[String], o: &Opts) -> Result<Vec<FuncResult>, String> {
    let funcs = asm::disassemble(bin, syms)?;
    Ok(funcs.iter().map(|f| analyse_func(f, o)).collect())
}

pub fn analyse_func(f: &Func, o: &Opts) -> FuncResult {
    let c = asm::cfg(f);
    let all = asm::loops(&c);
    // a loop's heat: the most executions of any profiled branch ending one of its blocks
    let heat = |l: &Loop| -> f64 { l.body.iter().filter_map(|&b| o.exec.get(&f.insns[c.blocks[b].hi - 1].addr).copied()).fold(0.0, f64::max) };
    let mut lps: Vec<Loop> = if o.all_loops {
        all.clone()
    } else if !o.exec.is_empty() && all.iter().any(|l| heat(l) > 0.0) {
        // hot loops: at least 5% of the hottest loop's executions, and not mostly carried by
        // an inner loop (an inner loop with half its executions is reported instead)
        let top = all.iter().map(|l| heat(l)).fold(0.0, f64::max);
        all.iter()
            .filter(|l| heat(l) >= 0.05 * top)
            .filter(|l| !all.iter().any(|q| q.header != l.header && l.body.contains(&q.header) && q.body.len() < l.body.len() && heat(q) >= 0.5 * heat(l)))
            .cloned()
            .collect()
    } else {
        asm::innermost(&all)
    };
    let mut range_mode = false;
    if let Some((lo, hi)) = o.range {
        // one region, address order, treated as a single path
        let blocks: std::collections::BTreeSet<usize> =
            (0..c.blocks.len()).filter(|&b| f.insns[c.blocks[b].lo].addr >= lo && f.insns[c.blocks[b].hi - 1].addr <= hi).collect();
        if let Some(&h) = blocks.iter().next() {
            lps = vec![Loop { header: h, latches: vec![*blocks.iter().last().unwrap()], body: blocks }];
            range_mode = true;
        }
    } else if o.func_body && lps.is_empty() && !c.blocks.is_empty() {
        // Straight-line / acyclic hot function: pick executed blocks (or entry prefix up to 160 insns)
        // so llvm-mca-18 measures real compiled-code IPC instead of assuming 4.0 dispatch ceiling.
        let mut blocks = std::collections::BTreeSet::new();
        let mut count = 0usize;
        let has_prof = c.blocks.iter().any(|bl| o.exec.contains_key(&f.insns[bl.hi - 1].addr));
        if has_prof {
            // Sort blocks by execution count descending and include top hot blocks up to 160 insns
            let mut ranked: Vec<(f64, usize)> = (0..c.blocks.len())
                .map(|b| {
                    let ex = o.exec.get(&f.insns[c.blocks[b].hi - 1].addr).copied().unwrap_or(0.0);
                    (ex, b)
                })
                .filter(|&(ex, _)| ex > 0.0)
                .collect();
            ranked.sort_by(|a, b| b.0.total_cmp(&a.0));
            for (_, b) in ranked {
                let len = c.blocks[b].hi - c.blocks[b].lo;
                if count + len > 160 && !blocks.is_empty() {
                    break;
                }
                blocks.insert(b);
                count += len;
            }
        }
        if blocks.is_empty() {
            for b in 0..c.blocks.len() {
                let len = c.blocks[b].hi - c.blocks[b].lo;
                if count + len > 160 && !blocks.is_empty() {
                    break;
                }
                blocks.insert(b);
                count += len;
            }
        }
        if let Some(&h) = blocks.iter().next() {
            lps = vec![Loop { header: h, latches: vec![*blocks.iter().last().unwrap()], body: blocks }];
            range_mode = true;
        }
    }
    lps.sort_by_key(|l| c.blocks[l.header].lo);
    let mut loops = vec![];
    for (k, l) in lps.iter().enumerate() {
        let n: usize = l.body.iter().map(|&b| c.blocks[b].hi - c.blocks[b].lo).sum();
        if n < o.min_insns {
            continue;
        }
        loops.push(analyse_loop(f, &c, l, k, o, range_mode));
    }
    FuncResult {
        name: f.name.clone(),
        insns: f.insns.len(),
        rsp_refs: f.insns.iter().filter(|i| i.rsp_operand()).count(),
        rsp_loads: f.insns.iter().filter(|i| i.rsp_ref() && i.mem_is_src()).count(),
        rsp_stores: f.insns.iter().filter(|i| i.rsp_ref() && i.mem_is_dest()).count(),
        calls: f.insns.iter().filter(|i| i.is_call()).count(),
        frame: frame_size(f),
        loops,
    }
}

fn path_insns(c: &Cfg, p: &Path) -> Vec<usize> {
    p.blocks.iter().flat_map(|&b| c.blocks[b].lo..c.blocks[b].hi).collect()
}

fn mca_lines(insns: &[Insn], idx: &[usize]) -> Vec<String> {
    idx.iter().map(|&i| insns[i].mca_text()).collect()
}

fn analyse_loop(f: &Func, c: &Cfg, l: &Loop, k: usize, o: &Opts, range_mode: bool) -> LoopResult {
    let body: Vec<usize> = l.body.iter().flat_map(|&b| c.blocks[b].lo..c.blocks[b].hi).collect();
    let lo = body.iter().map(|&i| f.insns[i].addr).min().unwrap_or(0);
    let hi = body.iter().map(|&i| f.insns[i].addr).max().unwrap_or(0);
    let paths = if range_mode {
        vec![Path { blocks: l.body.iter().copied().collect(), prob: 1.0, has_call: l.body.iter().any(|&b| c.blocks[b].has_call) }]
    } else {
        asm::paths(f, c, l, o.max_paths, &o.profile)
    };
    // latencies from llvm-mca's table over the whole body (address order), else the fallback
    let mut lat: Vec<f64> = f.insns.iter().map(hazard::fallback_latency).collect();
    let body_mca = run_mca(o, &mca_lines(&f.insns, &body), 1, true);
    if body_mca.ok && body_mca.info.len() == body.len() {
        for (j, &i) in body.iter().enumerate() {
            lat[i] = body_mca.info[j].1;
        }
    }
    let mut prs = vec![];
    for p in &paths {
        let idx = path_insns(c, p);
        let lines = mca_lines(&f.insns, &idx);
        let m = run_mca(o, &lines, o.mca_iterations.max(50), true);
        let ma = run_mca(o, &lines, o.mca_iterations.max(50), false);
        let n = idx.len() as f64;
        prs.push(PathResult { path: p.clone(), insns: idx.len(), cycles: m.cycles_per_iter(n), cycles_alias: ma.cycles_per_iter(n), mca: m, mca_alias: ma });
    }
    let cold_share: f64 = prs.iter().filter(|p| p.path.has_call).map(|p| p.path.prob).sum();
    let insns_per_iter: f64 = prs.iter().map(|p| p.insns as f64 * p.path.prob).sum();
    // mispredicts per iteration: each profiled branch's rate times the share of trips through it
    let mut mispredicts = 0.0;
    let mut profiled = false;
    for &b in &l.body {
        let t = &f.insns[c.blocks[b].hi - 1];
        if let Some(&r) = o.mispredict.get(&t.addr) {
            profiled = true;
            let share: f64 = prs.iter().filter(|p| p.path.blocks.contains(&b)).map(|p| p.path.prob).sum();
            mispredicts += share * r;
        }
    }
    let branch_cycles = if profiled { Some(mispredicts * o.branch_penalty) } else { None };
    // the mixed sequence: call-free paths in proportion to their probability
    // the mixed region: every path at its share (a call is one instruction to llvm-mca: the
    // callee's own time is not modelled)
    let all_p: Vec<f64> = prs.iter().map(|p| p.path.prob).collect();
    let sched = hazard::schedule(&all_p, o.seq_len.max(1));
    let seq_idx: Vec<Vec<usize>> = sched.iter().map(|&j| path_insns(c, &prs[j].path)).collect();
    let flat: Vec<usize> = seq_idx.iter().flatten().copied().collect();
    let lines = mca_lines(&f.insns, &flat);
    let mixed = run_mca(o, &lines, o.mca_iterations, true);
    let mixed_alias = run_mca(o, &lines, o.mca_iterations, false);
    let per = |m: &Mca| if m.ok && m.instructions > 0.0 { m.cycles / (m.iterations * sched.len() as f64) } else { 0.0 };
    let mixed_cycles = per(&mixed);
    let mixed_cycles_alias = per(&mixed_alias);
    // hazards and recurrence over a longer sequence, including the cold paths at their share
    let all_probs: Vec<f64> = prs.iter().map(|p| p.path.prob).collect();
    let hz_sched = hazard::schedule(&all_probs, o.hz.iterations);
    let hz_seq: Vec<Vec<usize>> = hz_sched.iter().map(|&j| path_insns(c, &prs[j].path)).collect();
    let mut chk = hazard::check(&f.insns, &hz_seq, &lat, &o.hz);
    // findings over every path: the probability schedule plus each path twice in a row and
    // once before and after the most probable one (rare paths still meet their neighbours)
    let mut cov_seq = hz_seq.clone();
    for j in 0..prs.len() {
        for k in [j, j, 0, j] {
            cov_seq.push(path_insns(c, &prs[k].path));
        }
    }
    let cov = hazard::check(&f.insns, &cov_seq, &lat, &o.hz);
    chk.events = cov.events;
    chk.rsp_loads = cov.rsp_loads;
    chk.rsp_stores = cov.rsp_stores;
    chk.calls = cov.calls;
    // the interval model: the same execution with a dispatch width, a reorder buffer and, from
    // the profile, mispredicted branches restarting the front end at their resolution
    let mut ip = o.hz.clone();
    ip.width = if o.dispatch > 0 { o.dispatch as f64 } else { 4.0 };
    ip.branch_penalty = o.branch_penalty;
    ip.mispredict = o.mispredict.clone();
    let interval = hazard::check(&f.insns, &hz_seq, &lat, &ip).recurrence;
    ip.mispredict.clear();
    let interval_nobranch = hazard::check(&f.insns, &hz_seq, &lat, &ip).recurrence;
    let uica = o.uica.as_ref().and_then(|u| run_uica(u, &f.insns, &flat, sched.len()));
    let resource = mixed_cycles;
    let estimate = resource.max(interval).max(uica.unwrap_or(0.0));
    let branch_cycles = if profiled { Some(interval - interval_nobranch) } else { branch_cycles };
    let bottleneck = if profiled && interval > resource * 1.05 && interval - interval_nobranch > 0.5 * (interval - resource) {
        format!("branch mispredicts and their resolution ({:.2}/iter; +{:.1} cycles/iter)", mispredicts, interval - interval_nobranch)
    } else if interval > resource * 1.05 && chk.recurrence > 0.8 * interval {
        if chk.recurrence_through_memory {
            "dependency chain through store forwarding".to_string()
        } else {
            "dependency chain (registers)".to_string()
        }
    } else if interval > resource * 1.05 {
        "front end / dispatch width (interval model)".to_string()
    } else if uica.map_or(false, |u| u > resource * 1.05) {
        "front end (uiCA)".to_string()
    } else if mixed.dispatch_width > 0.0 && mixed.uops / mixed.cycles.max(1.0) >= 0.9 * mixed.dispatch_width {
        "front end / dispatch width".to_string()
    } else if mixed.data_dep_pct > mixed.resource_pct {
        "dependency chain (llvm-mca, registers)".to_string()
    } else if !mixed.top_port.is_empty() {
        format!("ports: {} ({:.1} cycles/iter)", mixed.top_port, mixed.top_port_cycles / sched.len() as f64)
    } else {
        "unknown (llvm-mca unavailable)".to_string()
    };
    LoopResult {
        func: f.name.clone(),
        index: k,
        header: f.insns[c.blocks[l.header].lo].addr,
        lo,
        hi,
        body_insns: body.len(),
        paths: prs,
        insns_per_iter,
        mixed,
        mixed_cycles,
        mixed_cycles_alias,
        uica,
        check: chk,
        estimate,
        bottleneck,
        cold_share,
        mispredicts,
        branch_cycles,
        interval,
        interval_nobranch,
        heat: l.body.iter().filter_map(|&b| o.exec.get(&f.insns[c.blocks[b].hi - 1].addr).copied()).fold(0.0, f64::max),
    }
}

/// uiCA (Abel and Reineke) when installed: assemble the sequence and ask for its throughput.
fn run_uica(uica: &str, insns: &[Insn], idx: &[usize], iters_in_seq: usize) -> Option<f64> {
    let mut src = String::from(".intel_syntax noprefix\n");
    for &i in idx {
        src.push_str(&insns[i].mca_text());
        src.push('\n');
    }
    src.push_str(".Lt:\n");
    let dir = std::env::temp_dir();
    let tag = rand_tag(&src);
    let s = dir.join(format!("core-uica-{tag}.s"));
    let ob = dir.join(format!("core-uica-{tag}.o"));
    std::fs::write(&s, &src).ok()?;
    let ok = Command::new("as").arg(&s).arg("-o").arg(&ob).status().ok()?.success();
    let _ = std::fs::remove_file(&s);
    if !ok {
        return None;
    }
    let out = Command::new("python3").arg(uica).arg(&ob).args(["-arch", "SKL", "-TPonly"]).output().ok()?;
    let _ = std::fs::remove_file(&ob);
    let t: f64 = String::from_utf8_lossy(&out.stdout).trim().lines().last()?.trim().parse().ok()?;
    Some(t / iters_in_seq as f64)
}

fn fmt_addrs(v: &[u64]) -> String {
    if v.is_empty() {
        return "-".into();
    }
    v.iter().map(|a| format!("{a:x}")).collect::<Vec<_>>().join(" ")
}

pub fn report(rs: &[FuncResult], o: &Opts) -> String {
    let mut s = String::new();
    let _ = writeln!(
        s,
        "# core: cpu {}, dispatch {}; llvm-mca -bottleneck-analysis (loads assumed L1 hits; memory aliasing ignored unless -noalias=false, shown as 'alias'); recurrence: unlimited resources, store forwarding {} cycles, failed forwarding +{} cycles",
        o.cpu, if o.dispatch > 0 { o.dispatch.to_string() } else { "model".into() }, o.hz.load_latency, o.hz.stlf_fail_penalty
    );
    if !o.profile.is_empty() {
        let _ = writeln!(s, "# branch probabilities: {} from a profile, the rest static", o.profile.len());
    }
    for f in rs {
        let _ = writeln!(s, "\nfunction {}\n  {} insns, frame {} B, rsp refs {} ({} loads, {} stores), calls {}, loops reported {}", f.name, f.insns, f.frame, f.rsp_refs, f.rsp_loads, f.rsp_stores, f.calls, f.loops.len());
        let tot: f64 = f.loops.iter().map(|l| l.heat * l.estimate).sum();
        if tot > 0.0 {
            let calls = o.calls.get(&f.name).copied().unwrap_or(0.0);
            let per = if calls > 0.0 { format!(", {:.4e} a call over {calls:.0} calls", tot / calls) } else { String::new() };
            let _ = writeln!(s, "  predicted cycles in its loops (profile trips x estimate): {tot:.4e}{per}");
        }
        for l in &f.loops {
            let _ = writeln!(s, "\n  loop {} header {:x} [{:x}..{:x}], {} body insns, {} paths ({:.0}% of trips on paths with calls)", l.index, l.header, l.lo, l.hi, l.body_insns, l.paths.len(), 100.0 * l.cold_share);
            let _ = writeln!(
                s,
                "    estimate {:.1} cycles/iter = max(llvm-mca {:.1} [alias {:.1}], interval {:.1}{}); recurrence {:.1}{}; {:.1} insns/iter, IPC {:.2}, Block RThroughput {:.1}/{} trips",
                l.estimate,
                l.mixed_cycles,
                l.mixed_cycles_alias,
                l.interval,
                l.uica.map(|u| format!(", uiCA {u:.1}")).unwrap_or_default(),
                l.check.recurrence,
                l.branch_cycles.map(|b| format!(", of which mispredicts {b:.1} ({:.3}/iter)", l.mispredicts)).unwrap_or(", mispredicts not modelled (no profile)".into()),
                l.insns_per_iter,
                l.mixed.ipc,
                l.mixed.block_rthroughput,
                o.seq_len
            );
            let _ = writeln!(s, "    bottleneck: {}", l.bottleneck);
            if l.heat > 0.0 {
                let _ = writeln!(s, "    profile: {:.0} trips, so {:.3e} cycles in this loop", l.heat, l.heat * l.estimate);
            }
            if l.mixed.ok {
                let _ = writeln!(s, "    llvm-mca pressure: resources {:.1}%, data dependencies {:.1}% (registers {:.1}%, memory {:.1}%); top resource {}", l.mixed.resource_pct, l.mixed.data_dep_pct, l.mixed.reg_dep_pct, l.mixed.mem_dep_pct, l.mixed.top_port);
            } else {
                let _ = writeln!(s, "    llvm-mca: {}", l.mixed.err);
            }
            let c = &l.check;
            let _ = writeln!(s, "    spills: {} rsp loads [{}], {} rsp stores [{}]", c.rsp_loads.len(), fmt_addrs(&c.rsp_loads), c.rsp_stores.len(), fmt_addrs(&c.rsp_stores));
            let _ = writeln!(s, "    calls in loop: {}", if c.calls.is_empty() { "-".to_string() } else { c.calls.iter().map(|(a, n)| format!("{a:x} {n}")).collect::<Vec<_>>().join("; ") });
            for (kind, label) in [(Kind::PartialForward, "partial store forwarding (narrow store, wider load)"), (Kind::Reload, "stored and reloaded"), (Kind::PossiblePartial, "possible partial forwarding (same field, unproven element)")] {
                let ev: Vec<_> = c.events.iter().filter(|e| e.kind == kind).collect();
                if ev.is_empty() {
                    let _ = writeln!(s, "    {label}: none");
                    continue;
                }
                let _ = writeln!(s, "    {label}: {}", ev.len());
                for e in ev.iter().take(24) {
                    let _ = writeln!(
                        s,
                        "      store {:x} ({}B) -> load {:x} ({}B), {}{} x{}",
                        e.store,
                        e.store_w,
                        e.load,
                        e.load_w,
                        if e.cross { "next iteration" } else { "same iteration" },
                        if e.via_stack { ", stack" } else { "" },
                        e.count
                    );
                }
            }
            if !c.chain.is_empty() {
                let _ = writeln!(s, "    critical chain (last iterations, recurrence model):");
                for k in c.chain.iter().rev().take(40).collect::<Vec<_>>().into_iter().rev() {
                    let _ = writeln!(s, "      {:>8x}  {:<15} +{:>4.1}  {}", k.addr, k.edge, k.lat, k.text);
                }
            }
            if l.mixed.ok && !l.mixed.critical.is_empty() {
                let _ = writeln!(s, "    llvm-mca critical sequence (indices into the mixed region): {}", l.mixed.critical.iter().filter(|x| !x.1.is_empty()).take(8).map(|x| format!("{}:{}", x.0, x.1)).collect::<Vec<_>>().join("; "));
            }
            if !o.quiet_paths {
                let _ = writeln!(s, "    path\tprob\tinsns\tcall\tmca_cyc\talias_cyc\trthru\tblocks");
                for (j, p) in l.paths.iter().enumerate() {
                    let _ = writeln!(s, "    {j}\t{:.3}\t{}\t{}\t{:.1}\t{:.1}\t{:.1}\t{}", p.path.prob, p.insns, p.path.has_call as u8, p.cycles, p.cycles_alias, p.mca.block_rthroughput, p.path.blocks.len());
                }
            }
        }
    }
    s
}

/// One row per loop, tab-separated, for scripts.
pub fn tsv(rs: &[FuncResult], o: &Opts) -> String {
    let mut s = String::from("function\tloop\theader\tbody_insns\tinsns_per_iter\tmca_cycles\tmca_alias_cycles\trecurrence\tinterval\tuica\tbranch_cycles\testimate\tbottleneck\tfunc_rsp_refs\tloop_rsp_loads\tloop_rsp_stores\tloop_calls\tpartial_forwards\treloads_cross\treloads_same\tpossible_partial\theat\tloop_cycles\tcalls\n");
    for f in rs {
        for l in &f.loops {
            let c = &l.check;
            let n = |k: Kind, cross: Option<bool>| c.events.iter().filter(|e| e.kind == k && cross.map_or(true, |x| e.cross == x)).count();
            let _ = writeln!(
                s,
                "{}\t{}\t{:x}\t{}\t{:.1}\t{:.2}\t{:.2}\t{:.2}\t{:.2}\t{}\t{}\t{:.2}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{:.0}\t{:.4e}\t{:.0}",
                f.name,
                l.index,
                l.header,
                l.body_insns,
                l.insns_per_iter,
                l.mixed_cycles,
                l.mixed_cycles_alias,
                c.recurrence,
                l.interval,
                l.uica.map(|u| format!("{u:.2}")).unwrap_or("-".into()),
                l.branch_cycles.map(|u| format!("{u:.2}")).unwrap_or("-".into()),
                l.estimate,
                l.bottleneck,
                f.rsp_refs,
                c.rsp_loads.len(),
                c.rsp_stores.len(),
                c.calls.len(),
                n(Kind::PartialForward, None),
                n(Kind::Reload, Some(true)),
                n(Kind::Reload, Some(false)),
                n(Kind::PossiblePartial, None),
                l.heat,
                l.heat * l.estimate,
                o.calls.get(&f.name).copied().unwrap_or(0.0)
            );
        }
    }
    s
}

/// Per stage: core cycles (cycles per iteration x iterations, from `core`) joined with the
/// memory replay of the same stage (`lat`) and the same replay with every load an L1 hit
/// (`lat_l1`). The core model already charges L1 hits, so the memory side adds only the
/// difference, the *stall*: `overlap = max(core, memory replay)` assumes misses hide under
/// core work; `serial = core + stall` assumes none do. The side that dominates is named.
pub fn combine(log: &crate::log::Log, lat: &crate::latency::Latency, lat_l1: &crate::latency::Latency, cores: &[(String, f64, String)], ghz: f64) -> String {
    let us = |c: f64| c / ghz / 1000.0;
    let mut s = String::new();
    let _ = writeln!(s, "# combine: core cycles/iter x iterations against the memory replay; stall = replay - all-L1 replay; at {ghz} GHz");
    let _ = writeln!(s, "stage\titers\tcore_cyc_iter\tcore_us\tmem_us\tstall_us\toverlap_us\tserial_us\tmem_cyc_iter\tdominant");
    for (st, cpi, n) in cores {
        // `all`: the whole log, for stages that interleave (their active spans overlap, so
        // per-stage times do not add)
        let (mem, mem1, recs, loads) = if st == "all" {
            (lat.cycles, lat_l1.cycles, log.recs.len() as f64, lat.stages.iter().map(|x| x.1.loads).sum::<u64>() as f64)
        } else {
            let Some(si) = log.stages.iter().position(|x| x == st) else {
                let _ = writeln!(s, "{st}\t-\t{cpi}\t-\t-\t-\t-\t-\t-\tstage not in log");
                continue;
            };
            let x = &lat.stages[si].1;
            let recs = log.recs.iter().filter(|r| usize::from(r.stage) == si).count() as f64;
            (x.cycles, lat_l1.stages[si].1.cycles, recs, x.loads as f64)
        };
        let iters: f64 = match n.as_str() {
            "records" => recs,
            "loads" => loads,
            t if t.starts_with("records/") => recs / t[8..].parse::<f64>().unwrap(),
            t => t.parse().unwrap_or_else(|_| panic!("ITERS {t}: a number, records, loads or records/K")),
        };
        let core = cpi * iters;
        let stall = (mem - mem1).max(0.0);
        let overlap = core.max(mem);
        let serial = core + stall;
        let dom = if core >= mem { if stall > 0.25 * core { "core (misses not hidden would add >25%)" } else { "core" } } else { "memory" };
        let _ = writeln!(
            s,
            "{st}\t{iters:.0}\t{cpi:.2}\t{:.1}\t{:.1}\t{:.1}\t{:.1}\t{:.1}\t{:.2}\t{dom}",
            us(core),
            us(mem),
            us(stall),
            us(overlap),
            us(serial),
            if iters > 0.0 { mem / iters } else { 0.0 }
        );
    }
    s
}
