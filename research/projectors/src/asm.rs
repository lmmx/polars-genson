//! x86-64 disassembly for the core projector: `objdump -d -M intel` text parsed into functions,
//! instructions and operands; a control-flow graph per function; natural loops from dominators;
//! and the acyclic paths through an innermost loop, each with a static probability.
//!
//! Generic over any ELF binary objdump can read. Knows nothing of the program.
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::process::Command;

#[derive(Clone, Debug, PartialEq)]
pub enum Opnd {
    Reg(String),
    Imm(i64),
    Mem(Mem),
    /// a direct branch or call target, and the symbol objdump printed for it
    Target(u64, String),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Mem {
    /// access width in bytes (0: none stated, as for `lea`)
    pub size: u32,
    pub base: Option<String>,
    pub index: Option<String>,
    pub scale: i64,
    pub disp: i64,
    pub seg: Option<String>,
}

#[derive(Clone, Debug)]
pub struct Insn {
    pub addr: u64,
    pub mnem: String,
    pub ops: Vec<Opnd>,
    /// the operand text as objdump printed it (comments removed)
    pub text: String,
}

impl Insn {
    pub fn is_cond_branch(&self) -> bool {
        self.mnem.starts_with('j') && self.mnem != "jmp"
    }
    pub fn is_jmp(&self) -> bool {
        self.mnem == "jmp"
    }
    pub fn is_call(&self) -> bool {
        self.mnem == "call"
    }
    pub fn is_ret(&self) -> bool {
        self.mnem == "ret" || self.mnem == "ud2" || self.mnem == "int3" || self.mnem == "hlt"
    }
    pub fn target(&self) -> Option<u64> {
        self.ops.iter().find_map(|o| if let Opnd::Target(a, _) = o { Some(*a) } else { None })
    }
    pub fn call_name(&self) -> String {
        for o in &self.ops {
            if let Opnd::Target(a, s) = o {
                return if s.is_empty() { format!("{a:#x}") } else { s.clone() };
            }
        }
        self.text.clone()
    }
    pub fn mem(&self) -> Option<&Mem> {
        self.ops.iter().find_map(|o| if let Opnd::Mem(m) = o { Some(m) } else { None })
    }
    /// a memory operand that is actually accessed (not `lea`, not a `nop` operand)
    pub fn access(&self) -> Option<&Mem> {
        if self.mnem == "lea" || self.mnem.starts_with("nop") || self.mnem.starts_with("prefetch") {
            return None;
        }
        self.mem()
    }
    /// does it read the stack through `rsp`?
    pub fn rsp_ref(&self) -> bool {
        self.access().map_or(false, |m| m.base.as_deref() == Some("rsp") || m.index.as_deref() == Some("rsp"))
    }
    /// any operand naming `[rsp...]`, `lea` included (address-taken stack slots): the
    /// usual static "stack references" count
    pub fn rsp_operand(&self) -> bool {
        self.mem().map_or(false, |m| m.base.as_deref() == Some("rsp") || m.index.as_deref() == Some("rsp")) && !self.mnem.starts_with("nop")
    }
    /// does the memory operand get written? (first operand is memory and the op writes its dest)
    pub fn mem_is_dest(&self) -> bool {
        matches!(self.ops.first(), Some(Opnd::Mem(_))) && !no_dest_write(&self.mnem)
    }
    /// does the memory operand get read?
    pub fn mem_is_src(&self) -> bool {
        match self.ops.first() {
            Some(Opnd::Mem(_)) => !pure_store(&self.mnem),
            _ => self.access().is_some(),
        }
    }
    /// text llvm-mca's Intel parser accepts
    pub fn mca_text(&self) -> String {
        let m = self.mnem.as_str();
        if m.starts_with('j') || m == "call" || m.starts_with("loop") {
            if self.target().is_some() {
                return format!("{m} .Lt");
            }
        }
        if m == "nop" || m.ends_with(" nop") {
            return "nop".into();
        }
        let t = self.text.replace("<", "").replace(">", "");
        if t.is_empty() { m.to_string() } else { format!("{m} {t}") }
    }
}

/// mnemonics whose first operand is only read
pub fn no_dest_write(m: &str) -> bool {
    matches!(m, "cmp" | "test" | "bt" | "ucomiss" | "ucomisd" | "comiss" | "comisd" | "ptest" | "vptest" | "push")
        || m.starts_with('j')
        || m == "call"
        || m.starts_with("prefetch")
        || m.starts_with("nop")
}

/// mnemonics that write their first operand without reading it
pub fn pure_store(m: &str) -> bool {
    m.starts_with("mov") && !matches!(m, "movsb" | "movsw" | "movsq" | "movhps" | "movlps" | "movhpd" | "movlpd")
        || m.starts_with("vmov")
        || m.starts_with("set")
        || m == "movsx" || m == "movsxd"
        || m == "pop"
        || m.starts_with("cvt") || m.starts_with("vcvt")
}

fn size_of(word: &str) -> u32 {
    match word {
        "BYTE" => 1,
        "WORD" => 2,
        "DWORD" => 4,
        "QWORD" => 8,
        "TBYTE" => 10,
        "XMMWORD" | "OWORD" => 16,
        "YMMWORD" => 32,
        "ZMMWORD" => 64,
        _ => 0,
    }
}

fn parse_num(s: &str) -> Option<i64> {
    let s = s.trim();
    let (neg, s) = if let Some(r) = s.strip_prefix('-') { (true, r) } else { (false, s) };
    let v = if let Some(h) = s.strip_prefix("0x") { u64::from_str_radix(h, 16).ok()? as i64 } else { s.parse::<i64>().ok()? };
    Some(if neg { v.wrapping_neg() } else { v })
}

fn parse_mem(s: &str) -> Option<Mem> {
    // e.g. "DWORD PTR [rbp+rsi*4+0x0]", "QWORD PTR fs:0x28", "[rip+0x4793a]"
    let mut size = 0;
    let mut rest = s.trim();
    if let Some(p) = rest.find(" PTR ") {
        size = size_of(&rest[..p]);
        rest = rest[p + 5..].trim();
    }
    let mut seg = None;
    if rest.len() > 3 && rest.as_bytes()[2] == b':' {
        seg = Some(rest[..2].to_string());
        rest = &rest[3..];
    }
    let inner = if let (Some(a), Some(b)) = (rest.find('['), rest.rfind(']')) {
        &rest[a + 1..b]
    } else if seg.is_some() {
        rest
    } else {
        return None;
    };
    let mut m = Mem { size, base: None, index: None, scale: 1, disp: 0, seg };
    // split on + and - keeping the sign
    let mut terms: Vec<(i64, String)> = vec![];
    let mut cur = String::new();
    let mut sign = 1;
    for ch in inner.chars() {
        if ch == '+' || ch == '-' {
            if !cur.trim().is_empty() {
                terms.push((sign, cur.trim().to_string()));
            }
            cur.clear();
            sign = if ch == '-' { -1 } else { 1 };
        } else {
            cur.push(ch);
        }
    }
    if !cur.trim().is_empty() {
        terms.push((sign, cur.trim().to_string()));
    }
    for (sg, t) in terms {
        if let Some((r, k)) = t.split_once('*') {
            m.index = Some(r.to_string());
            m.scale = parse_num(k).unwrap_or(1);
        } else if let Some(n) = parse_num(&t) {
            m.disp += sg * n;
        } else if m.base.is_none() {
            m.base = Some(t);
        } else {
            m.index = Some(t);
            m.scale = 1;
        }
    }
    Some(m)
}

fn split_ops(s: &str) -> Vec<String> {
    let mut v = vec![];
    let mut depth = 0;
    let mut cur = String::new();
    for ch in s.chars() {
        match ch {
            '[' | '<' | '(' => depth += 1,
            ']' | '>' | ')' => depth -= 1,
            _ => {}
        }
        if ch == ',' && depth == 0 {
            v.push(cur.trim().to_string());
            cur.clear();
        } else {
            cur.push(ch);
        }
    }
    if !cur.trim().is_empty() {
        v.push(cur.trim().to_string());
    }
    v
}

fn parse_operand(s: &str, branch: bool) -> Opnd {
    let s = s.trim();
    if branch {
        // "2372d <sym+0x3bd>"
        let (a, sym) = match s.split_once(' ') {
            Some((a, r)) => (a, r.trim().trim_start_matches('<').trim_end_matches('>').to_string()),
            None => (s, String::new()),
        };
        if let Ok(x) = u64::from_str_radix(a, 16) {
            return Opnd::Target(x, sym);
        }
    }
    if s.contains('[') || s.contains(" PTR ") || (s.len() > 3 && s.as_bytes()[2] == b':' && !s.starts_with("0x")) {
        if let Some(m) = parse_mem(s) {
            return Opnd::Mem(m);
        }
    }
    if let Some(n) = parse_num(s) {
        return Opnd::Imm(n);
    }
    Opnd::Reg(s.to_string())
}

/// Parse one objdump line "  23405:\tmov    eax,DWORD PTR [rbp+rsi*4+0x0]"
pub fn parse_line(line: &str) -> Option<Insn> {
    let (a, rest) = line.split_once(":\t")?;
    let addr = u64::from_str_radix(a.trim(), 16).ok()?;
    let mut body = rest.trim().to_string();
    if let Some(p) = body.find(" #") {
        body.truncate(p);
    }
    // drop prefixes that do not change the operation
    let mut words: Vec<&str> = body.split_whitespace().collect();
    while let Some(w) = words.first() {
        if matches!(*w, "notrack" | "bnd" | "cs" | "ds" | "data16" | "rex" | "rex.W" | "addr32") && words.len() > 1 {
            words.remove(0);
        } else {
            break;
        }
    }
    if words.is_empty() {
        return None;
    }
    let mut mnem = words[0].to_string();
    let mut opstart = 1;
    if matches!(mnem.as_str(), "lock" | "rep" | "repz" | "repnz" | "repe" | "repne") && words.len() > 1 {
        mnem = format!("{} {}", mnem, words[1]);
        opstart = 2;
    }
    let optext = words[opstart..].join(" ");
    let branch = mnem.starts_with('j') || mnem == "call" || mnem.starts_with("loop");
    let ops = split_ops(&optext).iter().map(|o| parse_operand(o, branch)).collect();
    Some(Insn { addr, mnem, ops, text: optext })
}

pub struct Func {
    pub name: String,
    pub insns: Vec<Insn>,
}

/// Disassemble `bin` and return the functions whose demangled name contains one of `pats`
/// (exact match preferred when one exists).
pub fn disassemble(bin: &str, pats: &[String]) -> Result<Vec<Func>, String> {
    let out = Command::new("objdump")
        .args(["-d", "-C", "--no-show-raw-insn", "-M", "intel", "-w", bin])
        .output()
        .map_err(|e| format!("objdump: {e}"))?;
    if !out.status.success() {
        return Err(String::from_utf8_lossy(&out.stderr).into());
    }
    let text = String::from_utf8_lossy(&out.stdout);
    parse_objdump(&text, pats)
}

pub fn parse_objdump(text: &str, pats: &[String]) -> Result<Vec<Func>, String> {
    let mut all: Vec<Func> = vec![];
    let mut cur: Option<Func> = None;
    for line in text.lines() {
        // "0000000000023370 <<icr3_elim_screen::b::Elim>::eliminate>:"
        if line.ends_with(">:") && !line.starts_with(' ') {
            if let Some(f) = cur.take() {
                all.push(f);
            }
            if let Some(p) = line.find(" <") {
                let name = line[p + 2..line.len() - 2].to_string();
                cur = Some(Func { name, insns: vec![] });
            }
            continue;
        }
        if let Some(f) = cur.as_mut() {
            if let Some(i) = parse_line(line) {
                f.insns.push(i);
            }
        }
    }
    if let Some(f) = cur.take() {
        all.push(f);
    }
    let mut chosen = vec![];
    for p in pats {
        let exact: Vec<usize> = (0..all.len()).filter(|&i| all[i].name == *p).collect();
        let hits: Vec<usize> = if !exact.is_empty() { exact } else { (0..all.len()).filter(|&i| all[i].name.contains(p.as_str())).collect() };
        if hits.is_empty() {
            return Err(format!("no function matches {p:?}"));
        }
        for i in hits {
            if !chosen.contains(&i) {
                chosen.push(i);
            }
        }
    }
    chosen.sort();
    let mut out = vec![];
    for i in chosen.into_iter().rev() {
        out.push(all.swap_remove(i));
    }
    out.reverse();
    Ok(out)
}

/// A basic block: instructions `[lo, hi)` of the function.
#[derive(Clone, Debug)]
pub struct Block {
    pub lo: usize,
    pub hi: usize,
    pub succ: Vec<usize>,
    pub has_call: bool,
}

pub struct Cfg {
    pub blocks: Vec<Block>,
    pub idom: Vec<usize>,
}

pub fn cfg(f: &Func) -> Cfg {
    let n = f.insns.len();
    let at: HashMap<u64, usize> = f.insns.iter().enumerate().map(|(i, x)| (x.addr, i)).collect();
    let mut leader = BTreeSet::new();
    leader.insert(0usize);
    for (i, x) in f.insns.iter().enumerate() {
        if x.is_cond_branch() || x.is_jmp() || x.is_ret() {
            if let Some(t) = x.target().and_then(|t| at.get(&t)) {
                leader.insert(*t);
            }
            if i + 1 < n {
                leader.insert(i + 1);
            }
        }
    }
    let starts: Vec<usize> = leader.into_iter().collect();
    let idx_of: HashMap<usize, usize> = starts.iter().enumerate().map(|(b, &s)| (s, b)).collect();
    let mut blocks = vec![];
    for (b, &s) in starts.iter().enumerate() {
        let e = if b + 1 < starts.len() { starts[b + 1] } else { n };
        let last = &f.insns[e - 1];
        let mut succ = vec![];
        if last.is_cond_branch() || last.is_jmp() {
            if let Some(t) = last.target().and_then(|t| at.get(&t)) {
                succ.push(idx_of[t]);
            }
        }
        if !(last.is_jmp() || last.is_ret()) && e < n {
            if !succ.contains(&idx_of[&e]) {
                succ.push(idx_of[&e]);
            }
        }
        let has_call = f.insns[s..e].iter().any(|x| x.is_call());
        blocks.push(Block { lo: s, hi: e, succ, has_call });
    }
    // dominators (Cooper, Harvey and Kennedy), over reverse postorder from block 0
    let nb = blocks.len();
    let mut rpo = vec![];
    let mut seen = vec![false; nb];
    fn dfs(b: usize, bl: &[Block], seen: &mut [bool], out: &mut Vec<usize>) {
        let mut stack = vec![(b, 0usize)];
        seen[b] = true;
        while let Some((x, k)) = stack.pop() {
            if k < bl[x].succ.len() {
                stack.push((x, k + 1));
                let y = bl[x].succ[k];
                if !seen[y] {
                    seen[y] = true;
                    stack.push((y, 0));
                }
            } else {
                out.push(x);
            }
        }
    }
    dfs(0, &blocks, &mut seen, &mut rpo);
    rpo.reverse();
    let mut order = vec![usize::MAX; nb];
    for (i, &b) in rpo.iter().enumerate() {
        order[b] = i;
    }
    let mut preds = vec![vec![]; nb];
    for (b, x) in blocks.iter().enumerate() {
        for &s in &x.succ {
            preds[s].push(b);
        }
    }
    let mut idom = vec![usize::MAX; nb];
    idom[0] = 0;
    let mut changed = true;
    while changed {
        changed = false;
        for &b in rpo.iter().skip(1) {
            let mut new = usize::MAX;
            for &p in &preds[b] {
                if idom[p] == usize::MAX {
                    continue;
                }
                if new == usize::MAX {
                    new = p;
                    continue;
                }
                let (mut a, mut c) = (p, new);
                while a != c {
                    while order[a] > order[c] {
                        a = idom[a];
                    }
                    while order[c] > order[a] {
                        c = idom[c];
                    }
                }
                new = a;
            }
            if new != idom[b] {
                idom[b] = new;
                changed = true;
            }
        }
    }
    Cfg { blocks, idom }
}

impl Cfg {
    pub fn dominates(&self, a: usize, mut b: usize) -> bool {
        if self.idom[b] == usize::MAX {
            return false;
        }
        loop {
            if a == b {
                return true;
            }
            if b == 0 || self.idom[b] == b {
                return a == b;
            }
            b = self.idom[b];
        }
    }
}

#[derive(Clone, Debug)]
pub struct Loop {
    pub header: usize,
    pub latches: Vec<usize>,
    pub body: BTreeSet<usize>,
}

/// Natural loops (one per header, back edges merged), innermost first.
pub fn loops(c: &Cfg) -> Vec<Loop> {
    let mut by_header: BTreeMap<usize, Loop> = BTreeMap::new();
    for (u, b) in c.blocks.iter().enumerate() {
        for &h in &b.succ {
            if c.dominates(h, u) {
                let l = by_header.entry(h).or_insert(Loop { header: h, latches: vec![], body: BTreeSet::from([h]) });
                l.latches.push(u);
                let mut stack = vec![u];
                let preds: Vec<Vec<usize>> = {
                    let mut p = vec![vec![]; c.blocks.len()];
                    for (x, bb) in c.blocks.iter().enumerate() {
                        for &s in &bb.succ {
                            p[s].push(x);
                        }
                    }
                    p
                };
                while let Some(x) = stack.pop() {
                    if l.body.insert(x) {
                        for &p in &preds[x] {
                            stack.push(p);
                        }
                    }
                }
            }
        }
    }
    let mut v: Vec<Loop> = by_header.into_values().collect();
    v.sort_by_key(|l| l.body.len());
    v
}

/// Loops that contain no other loop's header.
pub fn innermost(ls: &[Loop]) -> Vec<Loop> {
    ls.iter().filter(|l| !ls.iter().any(|o| o.header != l.header && l.body.contains(&o.header))).cloned().collect()
}

/// One acyclic trip through a loop, header to a latch.
#[derive(Clone, Debug)]
pub struct Path {
    pub blocks: Vec<usize>,
    pub prob: f64,
    pub has_call: bool,
}

/// Paths from the header to a latch inside the loop body, most probable first (at most `cap`).
///
/// Branch probabilities come from `profile` (branch address -> probability taken) when it names
/// the branch; otherwise from static heuristics after Ball and Larus (1993): a successor that
/// reaches the latch only through a call gets 20%; an equality test (`je`/`jz` after `cmp` or
/// `test`) is taken 25% (`jne` 75%); otherwise 50%. Edges leaving the loop are dropped and the
/// rest renormalised.
pub fn paths(f: &Func, c: &Cfg, l: &Loop, cap: usize, profile: &HashMap<u64, f64>) -> Vec<Path> {
    // which blocks reach a latch only through a call ("cold")
    let inloop = |b: usize| l.body.contains(&b);
    let mut cold: HashMap<usize, bool> = HashMap::new();
    fn is_cold(b: usize, c: &Cfg, l: &Loop, memo: &mut HashMap<usize, bool>, depth: usize) -> bool {
        if let Some(&v) = memo.get(&b) {
            return v;
        }
        if c.blocks[b].has_call {
            memo.insert(b, true);
            return true;
        }
        if l.latches.contains(&b) || depth > 64 {
            memo.insert(b, false);
            return false;
        }
        memo.insert(b, false);
        let succ: Vec<usize> = c.blocks[b].succ.iter().copied().filter(|s| l.body.contains(s) && *s != l.header).collect();
        let v = !succ.is_empty() && succ.iter().all(|&s| is_cold(s, c, l, memo, depth + 1));
        memo.insert(b, v);
        v
    }
    for &b in &l.body {
        is_cold(b, c, l, &mut cold, 0);
    }
    let mut out = vec![];
    // best-first by probability
    let mut frontier: Vec<(f64, Vec<usize>)> = vec![(1.0, vec![l.header])];
    let mut steps = 0;
    while let Some(pos) = frontier.iter().enumerate().max_by(|a, b| a.1 .0.partial_cmp(&b.1 .0).unwrap()).map(|x| x.0) {
        steps += 1;
        if out.len() >= cap || steps > 100_000 {
            break;
        }
        let (p, path) = frontier.swap_remove(pos);
        let last = *path.last().unwrap();
        let succ: Vec<usize> = c.blocks[last].succ.iter().copied().filter(|&s| inloop(s)).collect();
        let back = succ.contains(&l.header);
        let fwd: Vec<usize> = succ.iter().copied().filter(|&s| s != l.header && !path.contains(&s)).collect();
        if fwd.is_empty() {
            if back {
                let has_call = path.iter().any(|&b| c.blocks[b].has_call);
                out.push(Path { blocks: path, prob: p, has_call });
            }
            continue;
        }
        // a latch with a forward successor too: the back edge is one of the choices
        let mut choices: Vec<(Option<usize>, f64)> = vec![];
        let mut opts: Vec<Option<usize>> = fwd.iter().map(|&s| Some(s)).collect();
        if back {
            opts.push(None);
        }
        let colds: Vec<bool> = opts.iter().map(|o| o.map_or(false, |s| cold.get(&s).copied().unwrap_or(false))).collect();
        let ncold = colds.iter().filter(|&&x| x).count();
        let nhot = opts.len() - ncold;
        // the block's terminating branch and which choice is its taken side
        let term = &f.insns[c.blocks[last].hi - 1];
        let taken_blk = if term.is_cond_branch() { term.target().and_then(|t| (0..c.blocks.len()).find(|&b| f.insns[c.blocks[b].lo].addr == t)) } else { None };
        let p_taken = if opts.len() == 2 && taken_blk.is_some() {
            if let Some(&q) = profile.get(&term.addr) {
                Some(q)
            } else if ncold == 1 {
                None
            } else {
                let m = term.mnem.as_str();
                let prev = c.blocks[last].hi.checked_sub(2).map(|k| f.insns[k].mnem.as_str()).unwrap_or("");
                let eq = prev == "cmp" || prev == "test";
                match m {
                    "je" | "jz" if eq => Some(0.25),
                    "jne" | "jnz" if eq => Some(0.75),
                    _ => Some(0.5),
                }
            }
        } else {
            None
        };
        for (o, &cd) in opts.iter().zip(&colds) {
            let w = if let Some(pt) = p_taken {
                let is_taken = match o {
                    Some(s) => Some(*s) == taken_blk,
                    None => Some(l.header) == taken_blk,
                };
                if is_taken { pt } else { 1.0 - pt }
            } else if ncold == 0 || nhot == 0 {
                1.0 / opts.len() as f64
            } else if cd {
                0.2 / ncold as f64
            } else {
                0.8 / nhot as f64
            };
            choices.push((*o, w));
        }
        for (o, w) in choices {
            match o {
                None => {
                    let has_call = path.iter().any(|&b| c.blocks[b].has_call);
                    out.push(Path { blocks: path.clone(), prob: p * w, has_call });
                }
                Some(s) => {
                    let mut np = path.clone();
                    np.push(s);
                    frontier.push((p * w, np));
                }
            }
        }
    }
    let total: f64 = out.iter().map(|p| p.prob).sum();
    if total > 0.0 {
        for p in &mut out {
            p.prob /= total;
        }
    }
    out.sort_by(|a, b| b.prob.partial_cmp(&a.prob).unwrap());
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_operands() {
        let i = parse_line("   2340f:\tmov    WORD PTR [rbp+rcx*1+0x2],0x0").unwrap();
        assert_eq!(i.mnem, "mov");
        let m = i.mem().unwrap();
        assert_eq!((m.size, m.base.as_deref(), m.index.as_deref(), m.scale, m.disp), (2, Some("rbp"), Some("rcx"), 1, 2));
        assert!(i.mem_is_dest() && !i.mem_is_src());
        let j = parse_line("   23727:\tje     233d0 <<icr3_elim_screen::b::Elim>::eliminate+0x60>").unwrap();
        assert_eq!(j.target(), Some(0x233d0));
        assert_eq!(j.mca_text(), "je .Lt");
        let k = parse_line("   234f9:\tadd    rsi,QWORD PTR [rsp]").unwrap();
        assert!(k.rsp_ref() && k.mem_is_src() && !k.mem_is_dest());
        let s = parse_line("   235aa:\tmov    QWORD PTR [rsp-0x8],rax").unwrap();
        assert_eq!(s.mem().unwrap().disp, -8);
    }

    #[test]
    fn finds_the_loop() {
        let text = "\
0000000000001000 <f>:
    1000:\tmov    eax,0x0
    1005:\tadd    eax,0x1
    1008:\tcmp    eax,0x10
    100b:\tje     1012 <f+0x12>
    100d:\tcall   2000 <g>
    1012:\tcmp    eax,0x20
    1015:\tjne    1005 <f+0x5>
    1017:\tret
";
        let f = parse_objdump(text, &["f".into()]).unwrap().pop().unwrap();
        let c = cfg(&f);
        let ls = innermost(&loops(&c));
        assert_eq!(ls.len(), 1);
        let ps = paths(&f, &c, &ls[0], 16, &HashMap::new());
        assert_eq!(ps.len(), 2);
        assert!(!ps[0].has_call && ps[1].has_call);
        assert!((ps[0].prob - 0.8).abs() < 1e-9);
    }
}
