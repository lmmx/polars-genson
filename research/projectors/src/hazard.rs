//! The assembly check and the loop-carried recurrence of the core projector.
//!
//! A loop's paths are executed *symbolically*, several iterations in a row: every register holds
//! a linear expression over opaque atoms (the loop's entry registers, loaded values, results of
//! operations it does not interpret), and every store is remembered with its address expression,
//! width and value. Two addresses are the same when their expressions differ by a constant, so a
//! store and a later load of the same word are matched exactly even when the code computes the
//! address two different ways (`[rbp+rsi*4]` with `rsi = x*4` against `[rbp+rcx+2]` with
//! `rcx = x<<4`), and a value stored in one iteration and loaded in the next is followed through
//! memory. From that the check reports, each with instruction addresses:
//!
//! - stack-pointer loads and stores (spills and reloads) and calls inside the loop;
//! - **partial store-to-load forwarding**: a load overlapping an earlier, still-recent store that
//!   does not contain it (typically a narrow store then a wider load of the same word), which
//!   Intel cores cannot forward: the load waits for the store to commit;
//! - **values stored and reloaded**, within an iteration (spill and reload) or across iterations
//!   (loop state kept in memory);
//! - *possible* partial forwarding where the two addresses are the same field of a same-stride
//!   array but different (unknown) elements, reported separately.
//!
//! The same execution, with each instruction's latency (from llvm-mca's instruction table, or a
//! fallback table) and unlimited execution resources, times the **recurrence**: the cycles per
//! iteration of the longest loop-carried dependency chain, including chains through store
//! forwarding (a successful forward costs the load latency; a failed one a stated penalty more).
//! llvm-mca does not model either; it assumes loads never wait on stores (`-noalias=true`) or
//! only orders them (`-noalias=false`).
use crate::asm::{Insn, Mem, Opnd};
use std::collections::{BTreeMap, HashMap};

pub type Atom = u32;

#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Lin {
    pub terms: Vec<(Atom, i64)>,
    pub c: i64,
}

impl Lin {
    pub fn konst(c: i64) -> Lin {
        Lin { terms: vec![], c }
    }
    pub fn atom(a: Atom) -> Lin {
        Lin { terms: vec![(a, 1)], c: 0 }
    }
    pub fn add(&self, o: &Lin, k: i64) -> Lin {
        let mut m: BTreeMap<Atom, i64> = self.terms.iter().copied().collect();
        for &(a, x) in &o.terms {
            *m.entry(a).or_insert(0) += x.wrapping_mul(k);
        }
        Lin { terms: m.into_iter().filter(|&(_, x)| x != 0).collect(), c: self.c.wrapping_add(o.c.wrapping_mul(k)) }
    }
    pub fn mul(&self, k: i64) -> Lin {
        if k == 0 {
            return Lin::konst(0);
        }
        Lin { terms: self.terms.iter().map(|&(a, x)| (a, x.wrapping_mul(k))).collect(), c: self.c.wrapping_mul(k) }
    }
    pub fn single(&self) -> Option<Atom> {
        if self.c == 0 && self.terms.len() == 1 && self.terms[0].1 == 1 {
            Some(self.terms[0].0)
        } else {
            None
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
enum Key {
    Init(String),
    Op(String, Vec<Lin>),
    Trunc(Lin, u32),
    Fresh(u64),
}

struct Atoms {
    map: HashMap<Key, Atom>,
    bits: Vec<u32>,
    fresh: u64,
}

impl Atoms {
    fn get(&mut self, k: Key, bits: u32) -> Atom {
        if let Some(&a) = self.map.get(&k) {
            return a;
        }
        let a = self.bits.len() as Atom;
        self.bits.push(bits);
        self.map.insert(k, a);
        a
    }
    fn fresh(&mut self, bits: u32) -> Atom {
        self.fresh += 1;
        self.get(Key::Fresh(self.fresh), bits)
    }
    fn op(&mut self, name: &str, args: Vec<Lin>) -> Lin {
        Lin::atom(self.get(Key::Op(name.into(), args), 64))
    }
    /// the largest value `l` can take, if all its coefficients and constant are non-negative
    fn max(&self, l: &Lin) -> Option<u128> {
        if l.c < 0 {
            return None;
        }
        let mut m = l.c as u128;
        for &(a, k) in &l.terms {
            if k < 0 {
                return None;
            }
            let b = self.bits[a as usize];
            if b >= 64 {
                return None;
            }
            m += k as u128 * ((1u128 << b) - 1);
        }
        Some(m)
    }
    /// zero-extended low `bits` of `l`
    fn trunc(&mut self, l: &Lin, bits: u32) -> Lin {
        if bits >= 64 {
            return l.clone();
        }
        if l.terms.is_empty() {
            return Lin::konst(((l.c as u64) & ((1u64 << bits) - 1)) as i64);
        }
        if let Some(m) = self.max(l) {
            if m < (1u128 << bits) {
                return l.clone();
            }
        }
        Lin::atom(self.get(Key::Trunc(l.clone(), bits), bits))
    }
}

/// x86-64 register name -> (family, width in bits, high byte)
pub fn reg(name: &str) -> Option<(String, u32, bool)> {
    let n = name.to_ascii_lowercase();
    let legacy = [("a", "rax"), ("b", "rbx"), ("c", "rcx"), ("d", "rdx")];
    for (l, f) in legacy {
        if n == format!("r{l}x") {
            return Some((f.into(), 64, false));
        }
        if n == format!("e{l}x") {
            return Some((f.into(), 32, false));
        }
        if n == format!("{l}x") {
            return Some((f.into(), 16, false));
        }
        if n == format!("{l}l") {
            return Some((f.into(), 8, false));
        }
        if n == format!("{l}h") {
            return Some((f.into(), 8, true));
        }
    }
    for f in ["si", "di", "bp", "sp"] {
        let fam = format!("r{f}");
        if n == fam {
            return Some((fam, 64, false));
        }
        if n == format!("e{f}") {
            return Some((fam, 32, false));
        }
        if n == f {
            return Some((fam, 16, false));
        }
        if n == format!("{f}l") {
            return Some((fam, 8, false));
        }
    }
    if let Some(r) = n.strip_prefix('r') {
        let digits: String = r.chars().take_while(|c| c.is_ascii_digit()).collect();
        if !digits.is_empty() {
            let fam = format!("r{digits}");
            return match &r[digits.len()..] {
                "" => Some((fam, 64, false)),
                "d" => Some((fam, 32, false)),
                "w" => Some((fam, 16, false)),
                "b" => Some((fam, 8, false)),
                _ => None,
            };
        }
    }
    for (p, w) in [("xmm", 128), ("ymm", 256), ("zmm", 512)] {
        if let Some(d) = n.strip_prefix(p) {
            if d.chars().all(|c| c.is_ascii_digit()) && !d.is_empty() {
                return Some((format!("v{d}"), w, false));
            }
        }
    }
    if n == "rip" {
        return Some(("rip".into(), 64, false));
    }
    None
}

fn reads_flags(m: &str) -> bool {
    m.starts_with("cmov") || m.starts_with("set") || m == "adc" || m == "sbb" || m == "rcl" || m == "rcr" || (m.starts_with('j') && m != "jmp")
}

fn writes_flags(m: &str) -> bool {
    matches!(
        m,
        "add" | "sub" | "and" | "or" | "xor" | "cmp" | "test" | "inc" | "dec" | "neg" | "shl" | "shr" | "sar" | "sal" | "rol" | "ror" | "imul" | "mul"
            | "bt" | "bts" | "btr" | "btc" | "popcnt" | "lzcnt" | "tzcnt" | "bsf" | "bsr" | "adc" | "sbb" | "shld" | "shrd" | "andn" | "blsr" | "blsi"
            | "ptest" | "vptest" | "ucomiss" | "ucomisd" | "comiss" | "comisd"
    )
}

/// does the instruction read its destination register too?
fn reads_dest(m: &str, nops: usize) -> bool {
    if m.starts_with("mov") || m.starts_with("vmov") || m == "lea" || m.starts_with("set") || m == "pop" || m.starts_with("cvt") || m.starts_with("vcvt") {
        return false;
    }
    if m == "imul" && nops == 3 {
        return false;
    }
    if m.starts_with('v') && nops >= 3 && !m.contains("fmadd") && !m.contains("fmsub") && !m.starts_with("vpblend") {
        return false;
    }
    if m.starts_with("pext") || m.starts_with("pdep") || m == "andn" || m.starts_with("bzhi") || m.starts_with("shlx") || m.starts_with("shrx") || m.starts_with("sarx") || m == "popcnt" || m == "lzcnt" || m == "tzcnt" {
        return false;
    }
    !matches!(m, "cmp" | "test" | "push" | "call" | "ret" | "nop")
}

/// static latency when llvm-mca's table is not available
pub fn fallback_latency(i: &Insn) -> f64 {
    let m = i.mnem.as_str();
    let load = i.access().is_some() && i.mem_is_src();
    let base = if m == "imul" || m == "mul" || m == "popcnt" || m == "lzcnt" || m == "tzcnt" || m == "bsf" || m == "bsr" || m.starts_with("crc32") || m.starts_with("pext") || m.starts_with("pdep") {
        3.0
    } else if m.starts_with("div") || m.starts_with("idiv") {
        26.0
    } else if m == "lea" && i.mem().map_or(false, |x| x.base.is_some() && x.index.is_some() && x.disp != 0) {
        3.0
    } else if m.contains("pclmul") {
        7.0
    } else {
        1.0
    };
    if load {
        5.0 + if m.starts_with("mov") || m.starts_with("vmov") { 0.0 } else { base }
    } else {
        base
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Kind {
    /// a load overlapping a recent store that does not contain it: cannot forward
    PartialForward,
    /// a load of exactly (or within) a recent store: forwarded
    Reload,
    /// a narrow store and a wider load of the same field of possibly different elements
    PossiblePartial,
}

#[derive(Clone, Debug)]
pub struct Event {
    pub kind: Kind,
    pub store: u64,
    pub store_w: u32,
    pub load: u64,
    pub load_w: u32,
    /// the store came from an earlier iteration
    pub cross: bool,
    pub via_stack: bool,
    pub count: u64,
}

#[derive(Clone, Debug)]
pub struct ChainLink {
    pub addr: u64,
    pub text: String,
    pub edge: &'static str,
    pub lat: f64,
}

#[derive(Clone, Debug, Default)]
pub struct Check {
    pub rsp_loads: Vec<u64>,
    pub rsp_stores: Vec<u64>,
    pub calls: Vec<(u64, String)>,
    pub events: Vec<Event>,
    /// cycles per iteration of the longest loop-carried chain (unlimited resources)
    pub recurrence: f64,
    pub recurrence_through_memory: bool,
    pub chain: Vec<ChainLink>,
    pub iterations: usize,
    pub mispredicts: u64,
}

#[derive(Clone, Debug)]
pub struct Params {
    pub stlf_fail_penalty: f64,
    pub load_latency: f64,
    pub iterations: usize,
    /// interval mode: instructions dispatched a cycle (0: unlimited, the pure recurrence)
    pub width: f64,
    /// interval mode: reorder buffer entries
    pub rob: usize,
    /// interval mode: cycles from a mispredicted branch's resolution to the next dispatch
    pub branch_penalty: f64,
    /// interval mode: branch address -> mispredicts per execution
    pub mispredict: HashMap<u64, f64>,
}

impl Default for Params {
    fn default() -> Self {
        Params { stlf_fail_penalty: 11.0, load_latency: 5.0, iterations: 64, width: 0.0, rob: 224, branch_penalty: 16.0, mispredict: HashMap::new() }
    }
}

struct Store {
    addr: Lin,
    base: Option<Atom>,
    w: u32,
    val: Lin,
    ready: f64,
    inst: usize,
    sidx: usize,
    iter: usize,
    stack: bool,
}

#[derive(Clone)]
struct RegVal {
    v: Lin,
    ready: f64,
    inst: Option<usize>,
}

/// Run `seq` (a sequence of paths, each a list of indices into `insns`) symbolically.
/// `lat[i]` is instruction i's latency.
pub fn check(insns: &[Insn], seq: &[Vec<usize>], lat: &[f64], p: &Params) -> Check {
    let mut at = Atoms { map: HashMap::new(), bits: vec![], fresh: 0 };
    let mut regs: HashMap<String, RegVal> = HashMap::new();
    let mut stores: Vec<Store> = vec![];
    // per dynamic instance: (static index, iteration, ready, predecessor instance, edge)
    let mut inst: Vec<(usize, usize, f64, Option<usize>, &'static str)> = vec![];
    let mut ev: BTreeMap<(Kind, u64, u64, bool), Event> = BTreeMap::new();
    let mut iter_end: Vec<f64> = vec![];
    let mut flags = RegVal { v: Lin::konst(0), ready: 0.0, inst: None };
    let mut mem_gen: u64 = 0;
    // interval mode: dispatch clock, in-order retirement, reorder buffer, mispredict accumulators
    let mut fetch: f64 = 0.0;
    let mut last_retire: f64 = 0.0;
    let mut rob: std::collections::VecDeque<f64> = Default::default();
    let mut acc: HashMap<u64, f64> = HashMap::new();
    let mut mispredicts = 0u64;

    let mut out = Check::default();
    let mut seen_static: std::collections::BTreeSet<usize> = Default::default();
    for path in seq {
        for &s in path {
            if !seen_static.insert(s) {
                continue;
            }
            let x = &insns[s];
            if x.rsp_ref() {
                if x.mem_is_dest() {
                    out.rsp_stores.push(x.addr);
                }
                if x.mem_is_src() || x.mnem == "push" {
                    out.rsp_loads.push(x.addr);
                }
            }
            if x.is_call() {
                out.calls.push((x.addr, x.call_name()));
            }
        }
    }
    out.rsp_loads.sort();
    out.rsp_stores.sort();
    out.calls.sort();
    out.rsp_loads.dedup();
    out.rsp_stores.dedup();

    let read_reg = |regs: &mut HashMap<String, RegVal>, at: &mut Atoms, name: &str| -> RegVal {
        let Some((fam, w, hi)) = reg(name) else {
            return RegVal { v: Lin::konst(0), ready: 0.0, inst: None };
        };
        let full = regs.entry(fam.clone()).or_insert_with(|| RegVal { v: Lin::atom(at.get(Key::Init(fam.clone()), 64)), ready: 0.0, inst: None }).clone();
        let v = if hi {
            at.op("hi8", vec![full.v.clone()])
        } else if w < 64 && !fam.starts_with('v') {
            at.trunc(&full.v, w)
        } else {
            full.v.clone()
        };
        RegVal { v, ready: full.ready, inst: full.inst }
    };

    for (it, path) in seq.iter().enumerate() {
        let mut iter_max: f64 = 0.0;
        for &s in path {
            let x = &insns[s];
            let m = x.mnem.as_str();
            let id = inst.len();
            let mut ready: f64 = 0.0;
            if p.width > 0.0 {
                let mut d = fetch;
                if rob.len() >= p.rob.max(1) {
                    d = d.max(*rob.front().unwrap());
                }
                fetch = d + 1.0 / p.width;
                ready = d;
            }
            let mut pred: Option<usize> = None;
            let mut edge: &'static str = "start";
            let consider = |r: f64, i: Option<usize>, e: &'static str, ready: &mut f64, pred: &mut Option<usize>, edge: &mut &'static str| {
                if r > *ready || pred.is_none() && i.is_some() && r >= *ready {
                    *ready = r;
                    *pred = i;
                    *edge = e;
                }
            };
            // address of the memory operand
            let mut addr: Option<(Lin, Option<Atom>, u32, bool)> = None;
            if let Some(mo) = x.mem() {
                let Mem { size, base, index, scale, disp, seg } = mo.clone();
                let mut a = Lin::konst(disp);
                let mut b = None;
                if seg.is_some() {
                    a = a.add(&Lin::atom(at.get(Key::Init(format!("seg:{}", seg.clone().unwrap())), 64)), 1);
                }
                if let Some(bn) = &base {
                    if bn == "rip" {
                        a = Lin::konst((x.addr as i64).wrapping_add(disp));
                        b = Some(at.get(Key::Init("rip".into()), 64));
                    } else {
                        let r = read_reg(&mut regs, &mut at, bn);
                        consider(r.ready, r.inst, "addr", &mut ready, &mut pred, &mut edge);
                        b = r.v.single().or_else(|| Some(at.get(Key::Op("base".into(), vec![r.v.clone()]), 64)));
                        a = a.add(&r.v, 1);
                    }
                }
                if let Some(ix) = &index {
                    let r = read_reg(&mut regs, &mut at, ix);
                    consider(r.ready, r.inst, "addr", &mut ready, &mut pred, &mut edge);
                    a = a.add(&r.v, scale);
                }
                let stack = base.as_deref() == Some("rsp");
                addr = Some((a, b, size, stack));
            }
            let addr_ready = ready;
            // source registers
            let nops = x.ops.len();
            let mut srcs: Vec<RegVal> = vec![];
            let zero_idiom = (m == "xor" || m == "sub" || m == "pxor" || m == "xorps" || m == "vpxor" || m == "vxorps") && nops >= 2 && x.ops[nops - 1] == x.ops[nops - 2];
            let dest_reads = reads_dest(m, nops) && !zero_idiom;
            for (k, o) in x.ops.iter().enumerate() {
                if let Opnd::Reg(r) = o {
                    let is_dest = k == 0 && !crate::asm::no_dest_write(m);
                    if is_dest && !dest_reads {
                        continue;
                    }
                    if zero_idiom {
                        continue;
                    }
                    srcs.push(read_reg(&mut regs, &mut at, r));
                }
            }
            for r in &srcs {
                consider(r.ready, r.inst, "reg", &mut ready, &mut pred, &mut edge);
            }
            if reads_flags(m) && !m.starts_with('j') {
                consider(flags.ready, flags.inst, "flags", &mut ready, &mut pred, &mut edge);
            }
            // memory read
            let mut loaded: Option<Lin> = None;
            let l = lat[s];
            let mut lat_after = l;
            if let (Some((a, b, w, _stack)), true) = (addr.clone(), x.access().is_some() && (x.mem_is_src() || m == "pop")) {
                let w = if w == 0 { 8 } else { w };
                let op_lat = (l - p.load_latency).max(if m.starts_with("mov") || m.starts_with("vmov") || m == "pop" { 0.0 } else { 1.0 });
                lat_after = op_lat;
                let mut mem_ready = addr_ready + p.load_latency;
                let mut mem_pred = None;
                let mut mem_edge = "load";
                let mut found = false;
                for st in stores.iter().rev() {
                    let d = a.add(&st.addr, -1);
                    if d.terms.is_empty() {
                        let off = d.c;
                        let overlap = off < st.w as i64 && off + w as i64 > 0;
                        if !overlap {
                            continue;
                        }
                        let contained = off >= 0 && off + w as i64 <= st.w as i64;
                        let cross = st.iter != it;
                        let kind = if contained { Kind::Reload } else { Kind::PartialForward };
                        let e = ev.entry((kind, insns[st.sidx].addr, x.addr, cross)).or_insert(Event {
                            kind,
                            store: insns[st.sidx].addr,
                            store_w: st.w,
                            load: x.addr,
                            load_w: w,
                            cross,
                            via_stack: st.stack,
                            count: 0,
                        });
                        e.count += 1;
                        if contained {
                            let r = st.ready + p.load_latency;
                            if r > mem_ready {
                                mem_ready = r;
                                mem_pred = Some(st.inst);
                                mem_edge = "store-forward";
                            }
                            loaded = Some(if off == 0 && w == st.w {
                                st.val.clone()
                            } else if off == 0 {
                                at.trunc(&st.val, 8 * w)
                            } else {
                                at.op("extract", vec![st.val.clone(), Lin::konst(off), Lin::konst(w as i64)])
                            });
                        } else {
                            let r = st.ready + p.load_latency + p.stlf_fail_penalty;
                            if r > mem_ready {
                                mem_ready = r;
                                mem_pred = Some(st.inst);
                                mem_edge = "failed-forward";
                            }
                            loaded = Some(Lin::atom(at.fresh(8 * w)));
                        }
                        found = true;
                        break;
                    } else if st.base.is_some() && st.base == b && st.w < w {
                        // same base, different (unknown) elements: same field of a same-stride array?
                        let g = d.terms.iter().filter(|t| Some(t.0) != b).fold(0i64, |g, t| gcd(g, t.1.abs()));
                        if g > 0 {
                            let r = d.c.rem_euclid(g);
                            let overlap = r < st.w as i64 || r + w as i64 > g;
                            if overlap {
                                let e = ev.entry((Kind::PossiblePartial, insns[st.sidx].addr, x.addr, st.iter != it)).or_insert(Event {
                                    kind: Kind::PossiblePartial,
                                    store: insns[st.sidx].addr,
                                    store_w: st.w,
                                    load: x.addr,
                                    load_w: w,
                                    cross: st.iter != it,
                                    via_stack: st.stack,
                                    count: 0,
                                });
                                e.count += 1;
                            }
                        }
                    }
                }
                if !found {
                    loaded = Some(Lin::atom(at.get(Key::Op(format!("load{w}:{mem_gen}"), vec![a.clone()]), 8 * w.min(8))));
                }
                consider(mem_ready, mem_pred, mem_edge, &mut ready, &mut pred, &mut edge);
            }
            let done = ready + if x.access().is_some() && x.mem_is_src() { lat_after } else { l };
            // the value written
            let src_val = |k: usize, at: &mut Atoms, regs: &mut HashMap<String, RegVal>| -> Lin {
                match x.ops.get(k) {
                    Some(Opnd::Reg(r)) => read_reg(regs, at, r).v,
                    Some(Opnd::Imm(v)) => Lin::konst(*v),
                    Some(Opnd::Mem(_)) => {
                        if m == "lea" {
                            addr.clone().map(|a| a.0).unwrap_or(Lin::konst(0))
                        } else {
                            loaded.clone().unwrap_or_else(|| Lin::atom(at.fresh(64)))
                        }
                    }
                    _ => Lin::konst(0),
                }
            };
            let dest_val: Option<Lin> = if zero_idiom {
                Some(Lin::konst(0))
            } else {
                match m {
                    "mov" | "movabs" | "movq" | "movd" | "movaps" | "movups" | "movdqa" | "movdqu" | "vmovaps" | "vmovups" | "vmovdqa" | "vmovdqu" | "lea" => Some(src_val(1, &mut at, &mut regs)),
                    "movzx" => {
                        let v = src_val(1, &mut at, &mut regs);
                        let w = match x.ops.get(1) {
                            Some(Opnd::Reg(r)) => reg(r).map(|t| t.1).unwrap_or(64),
                            Some(Opnd::Mem(mm)) => 8 * mm.size,
                            _ => 64,
                        };
                        Some(at.trunc(&v, w))
                    }
                    "add" => Some(src_val(0, &mut at, &mut regs).add(&src_val(1, &mut at, &mut regs), 1)),
                    "sub" => Some(src_val(0, &mut at, &mut regs).add(&src_val(1, &mut at, &mut regs), -1)),
                    "inc" => Some(src_val(0, &mut at, &mut regs).add(&Lin::konst(1), 1)),
                    "dec" => Some(src_val(0, &mut at, &mut regs).add(&Lin::konst(-1), 1)),
                    "neg" => Some(src_val(0, &mut at, &mut regs).mul(-1)),
                    "shl" | "sal" => match x.ops.get(1) {
                        Some(Opnd::Imm(k)) if *k >= 0 && *k < 63 => Some(src_val(0, &mut at, &mut regs).mul(1i64 << k)),
                        _ => None,
                    },
                    "imul" => match (nops, x.ops.get(nops - 1)) {
                        (3, Some(Opnd::Imm(k))) => Some(src_val(1, &mut at, &mut regs).mul(*k)),
                        _ => None,
                    },
                    "and" => match x.ops.get(1) {
                        Some(Opnd::Imm(k)) if *k > 0 && (*k as u64 + 1).is_power_of_two() => {
                            let v = src_val(0, &mut at, &mut regs);
                            Some(at.trunc(&v, (*k as u64 + 1).trailing_zeros()))
                        }
                        _ => None,
                    },
                    _ => None,
                }
            };
            // writes
            let writes_reg = matches!(x.ops.first(), Some(Opnd::Reg(_))) && !crate::asm::no_dest_write(m);
            if writes_reg {
                let Opnd::Reg(r) = &x.ops[0] else { unreachable!() };
                if let Some((fam, w, hi)) = reg(r) {
                    let srcvals: Vec<Lin> = (0..nops).map(|k| src_val(k, &mut at, &mut regs)).collect();
                    let v = dest_val.clone().unwrap_or_else(|| at.op(m, srcvals));
                    let v = if fam.starts_with('v') {
                        v
                    } else if w == 32 {
                        at.trunc(&v, 32)
                    } else if w < 32 || hi {
                        let old = read_reg(&mut regs, &mut at, &fam).v;
                        {
                            let t = at.trunc(&v, w);
                            at.op(if hi { "merge_hi8" } else { "merge" }, vec![old, t, Lin::konst(w as i64)])
                        }
                    } else {
                        v
                    };
                    regs.insert(fam, RegVal { v, ready: done, inst: Some(id) });
                }
            }
            if m == "push" || m == "pop" {
                let r = read_reg(&mut regs, &mut at, "rsp");
                let nv = r.v.add(&Lin::konst(if m == "push" { -8 } else { 8 }), 1);
                regs.insert("rsp".into(), RegVal { v: nv, ready: r.ready, inst: r.inst });
            }
            if writes_flags(m) {
                flags = RegVal { v: Lin::konst(0), ready: done, inst: Some(id) };
            }
            if x.is_call() {
                for f in ["rax", "rcx", "rdx", "rsi", "rdi", "r8", "r9", "r10", "r11"] {
                    let a = at.fresh(64);
                    regs.insert(f.into(), RegVal { v: Lin::atom(a), ready: done, inst: Some(id) });
                }
                for k in 0..16 {
                    let a = at.fresh(128);
                    regs.insert(format!("v{k}"), RegVal { v: Lin::atom(a), ready: done, inst: Some(id) });
                }
                // the callee is assumed not to write memory the loop reads (as llvm-mca's
                // -noalias); its own time is not modelled
                mem_gen += 1;
            }
            // memory write
            if let (Some((a, b, w, stack)), true) = (addr.clone(), x.access().is_some() && x.mem_is_dest()) {
                let w = if w == 0 { 8 } else { w };
                let v = match x.ops.get(1) {
                    Some(Opnd::Reg(r)) => {
                        let rv = read_reg(&mut regs, &mut at, r);
                        consider(rv.ready, rv.inst, "data", &mut ready, &mut pred, &mut edge);
                        if m == "mov" || m.starts_with("movap") || m.starts_with("movup") || m.starts_with("movdq") || m.starts_with("vmov") {
                            at.trunc(&rv.v, 8 * w)
                        } else {
                            dest_val.clone().unwrap_or_else(|| Lin::atom(at.fresh(8 * w)))
                        }
                    }
                    Some(Opnd::Imm(k)) if m == "mov" => Lin::konst(*k),
                    _ => dest_val.clone().unwrap_or_else(|| Lin::atom(at.fresh(8 * w))),
                };
                let sready = ready.max(done - l + 1.0);
                stores.push(Store { addr: a, base: b, w, val: v, ready: sready, inst: id, sidx: s, iter: it, stack });
                if stores.len() > 256 {
                    stores.remove(0);
                }
            }
            if m == "push" {
                let r = read_reg(&mut regs, &mut at, "rsp");
                stores.push(Store { addr: r.v, base: None, w: 8, val: Lin::konst(0), ready: done, inst: id, sidx: s, iter: it, stack: true });
            }
            let _ = mem_gen;
            inst.push((s, it, done, pred, edge));
            if p.width > 0.0 {
                last_retire = last_retire.max(done);
                rob.push_back(last_retire);
                if rob.len() > p.rob.max(1) {
                    rob.pop_front();
                }
                if x.is_cond_branch() {
                    if let Some(&r) = p.mispredict.get(&x.addr) {
                        let a = acc.entry(x.addr).or_insert(0.0);
                        *a += r;
                        if *a >= 1.0 {
                            *a -= 1.0;
                            mispredicts += 1;
                            fetch = fetch.max(done + p.branch_penalty);
                        }
                    }
                }
                iter_max = iter_max.max(last_retire);
            } else {
                iter_max = iter_max.max(done);
            }
        }
        iter_end.push(iter_end.last().copied().unwrap_or(0.0).max(iter_max));
    }
    let n = iter_end.len();
    out.iterations = n;
    out.mispredicts = mispredicts;
    if n >= 4 {
        let h = n / 2;
        out.recurrence = (iter_end[n - 1] - iter_end[h - 1]) / (n - h) as f64;
    } else if n > 0 {
        out.recurrence = iter_end[n - 1] / n as f64;
    }
    // the critical chain: walk back from the last instruction to finish
    if let Some((mut cur, _)) = inst.iter().enumerate().max_by(|a, b| a.1 .2.partial_cmp(&b.1 .2).unwrap()) {
        let last_it = inst[cur].1;
        let mut chain = vec![];
        loop {
            let (s, it, done, pred, edge) = inst[cur];
            if it + 1 < last_it {
                break;
            }
            let own = match pred {
                Some(q) if inst[q].1 + 1 >= last_it => done - inst[q].2,
                _ => lat[s],
            };
            chain.push(ChainLink { addr: insns[s].addr, text: format!("{} {}", insns[s].mnem, insns[s].text), edge, lat: own });
            match pred {
                Some(q) => cur = q,
                None => break,
            }
        }
        chain.reverse();
        out.recurrence_through_memory = chain.iter().any(|c| c.edge == "store-forward" || c.edge == "failed-forward");
        out.chain = chain;
    }
    out.events = ev.into_values().collect();
    out
}

fn gcd(a: i64, b: i64) -> i64 {
    if b == 0 {
        a
    } else {
        gcd(b, a % b)
    }
}

/// A deterministic sequence of `n` path choices whose frequencies follow `probs`
/// (largest accumulated deficit first).
pub fn schedule(probs: &[f64], n: usize) -> Vec<usize> {
    let mut acc = vec![0.0; probs.len()];
    let mut out = vec![];
    for _ in 0..n {
        for (a, p) in acc.iter_mut().zip(probs) {
            *a += p;
        }
        let k = (0..probs.len()).max_by(|&a, &b| acc[a].partial_cmp(&acc[b]).unwrap()).unwrap_or(0);
        acc[k] -= 1.0;
        out.push(k);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::asm::parse_line;

    fn prog(lines: &[&str]) -> Vec<Insn> {
        lines.iter().map(|l| parse_line(l).unwrap()).collect()
    }

    /// The elimination step's hazard in miniature: the next node is loaded through the sentinel
    /// at [rbp+0]; its side-0 link is read 32 bits wide at node*16; a 16-bit store clears the
    /// upper half of the *next* node's link; next iteration that node is the one read.
    #[test]
    fn finds_partial_forward_across_iterations() {
        let p = prog(&[
            "  10:\tmovzx  r12d,WORD PTR [rbp+0x0]",
            "  15:\tlea    esi,[r12*4+0x0]",
            "  1d:\tmov    eax,DWORD PTR [rbp+rsi*4+0x0]",
            "  21:\tmovzx  ecx,ax",
            "  24:\tshl    ecx,0x4",
            "  27:\tmov    WORD PTR [rbp+rcx*1+0x2],0x0",
            "  2e:\tmov    WORD PTR [rbp+0x0],ax",
            "  32:\tjmp    10 <f>",
        ]);
        let lat: Vec<f64> = p.iter().map(fallback_latency).collect();
        let seq: Vec<Vec<usize>> = (0..16).map(|_| (0..p.len()).collect()).collect();
        let c = check(&p, &seq, &lat, &Params::default());
        let pf: Vec<&Event> = c.events.iter().filter(|e| e.kind == Kind::PartialForward).collect();
        assert_eq!(pf.len(), 1, "{:?}", c.events);
        assert_eq!((pf[0].store, pf[0].store_w, pf[0].load, pf[0].load_w, pf[0].cross), (0x27, 2, 0x1d, 4, true));
        let rl: Vec<&Event> = c.events.iter().filter(|e| e.kind == Kind::Reload && e.cross).collect();
        assert!(rl.iter().any(|e| e.store == 0x2e && e.load == 0x10));
        assert!(c.recurrence > 15.0, "{}", c.recurrence);
        assert!(c.recurrence_through_memory);
    }

    #[test]
    fn matching_widths_forward() {
        let p = prog(&[
            "  10:\tmovzx  r12d,WORD PTR [rbp+0x0]",
            "  15:\tlea    esi,[r12*4+0x0]",
            "  1d:\tmovzx  eax,WORD PTR [rbp+rsi*4+0x0]",
            "  21:\tmov    ecx,eax",
            "  24:\tshl    ecx,0x4",
            "  27:\tmov    WORD PTR [rbp+rcx*1+0x2],0x0",
            "  2e:\tmov    WORD PTR [rbp+0x0],ax",
            "  32:\tjmp    10 <f>",
        ]);
        let lat: Vec<f64> = p.iter().map(fallback_latency).collect();
        let seq: Vec<Vec<usize>> = (0..16).map(|_| (0..p.len()).collect()).collect();
        let c = check(&p, &seq, &lat, &Params::default());
        assert!(!c.events.iter().any(|e| e.kind == Kind::PartialForward), "{:?}", c.events);
    }

    #[test]
    fn schedule_follows_probabilities() {
        let s = schedule(&[0.75, 0.25], 8);
        assert_eq!(s.iter().filter(|&&k| k == 0).count(), 6);
    }
}
