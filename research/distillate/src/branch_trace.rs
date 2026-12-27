//! Static ELF branch-site decoder (`objdump -d` + `nm`) and streaming
//! Lackey -> Haswell TAGE/Loop/ITTAGE/RSB branch-predictor simulator.
//!
//! Operates directly on Valgrind Lackey's `I  <hex_addr>,<size>` instruction stream,
//! using a flat O(1) lookup table over `.text` so simulating millions of instructions
//! adds negligible overhead to the single-pass `lackey-stdin` distillate conversion.

use projectors::branch::{BranchPredictor, BranchStats};
use std::collections::HashMap;
use std::io::BufRead;
use std::path::Path;
use std::process::Command;

pub const SITE_NONE: u8 = 0;
pub const SITE_COND_FWD: u8 = 1;
pub const SITE_COND_BACK: u8 = 2;
pub const SITE_IND_JMP: u8 = 3;
pub const SITE_DIR_CALL: u8 = 4;
pub const SITE_IND_CALL: u8 = 5;
pub const SITE_RET: u8 = 6;
pub const SITE_DIR_JMP: u8 = 7;
pub const SITE_FUSE_CMP_TEST: u8 = 8;
pub const SITE_FUSE_ALU: u8 = 9;
pub const SITE_FUSE_INC_DEC: u8 = 10;
// Conditional branches that do NOT fuse with inc/dec (carry/overflow/parity dependent)
pub const SITE_COND_FWD_NO_INCDEC: u8 = 11;
pub const SITE_COND_BACK_NO_INCDEC: u8 = 12;

pub struct StaticBranchMap {
    pub text_vma_start: u64,
    pub text_vma_end: u64,
    pub sites: Vec<u8>,
    pub symbols: HashMap<String, u64>,
    pub func_ranges: HashMap<String, (u64, u64)>,
    #[allow(dead_code)]
    pub n_cond: usize,
    #[allow(dead_code)]
    pub n_ind: usize,
    #[allow(dead_code)]
    pub n_call: usize,
    #[allow(dead_code)]
    pub n_ret: usize,
}

fn strip_att_size_suffix(mn: &str) -> &str {
    // Strip x86 AT&T size suffixes for ALU ops only (cmpq -> cmp, testb -> test, decq -> dec, etc.)
    for base in ["cmp", "test", "add", "sub", "and", "inc", "dec"] {
        if mn == base {
            return base;
        }
        if mn.len() == base.len() + 1 && mn.starts_with(base) {
            let last = mn.as_bytes()[mn.len() - 1];
            if matches!(last, b'b' | b'w' | b'l' | b'q') {
                return base;
            }
        }
    }
    mn
}

fn classify_insn(vma: u64, insn_str: &str) -> u8 {
    let mut parts = insn_str.split_whitespace();
    let mut mn = match parts.next() {
        Some(m) => m,
        None => return SITE_NONE,
    };
    while matches!(mn, "bnd" | "notrack" | "cs" | "ds" | "es" | "fs" | "gs" | "ss" | "data16" | "rex" | "rex.W" | "rep" | "repz" | "repnz") {
        mn = match parts.next() {
            Some(m) => m,
            None => return SITE_NONE,
        };
    }
    let op = parts.next().unwrap_or("");
    match mn {
        "jz" | "je" | "jnz" | "jne" | "jl" | "jnge" | "jnl" | "jge" | "jle" | "jng" | "jnle"
        | "jg" | "js" | "jns" => {
            let target = u64::from_str_radix(op.trim_start_matches("0x"), 16).unwrap_or(vma);
            if target < vma {
                SITE_COND_BACK
            } else {
                SITE_COND_FWD
            }
        }
        "jo" | "jno" | "jb" | "jnae" | "jc" | "jnb" | "jae" | "jnc" | "jbe" | "jna" | "jnbe"
        | "ja" | "jp" | "jpe" | "jnp" | "jpo" | "jcxz" | "jecxz" | "jrcxz" | "loop" | "loope"
        | "loopz" | "loopne" | "loopnz" => {
            let target = u64::from_str_radix(op.trim_start_matches("0x"), 16).unwrap_or(vma);
            if target < vma {
                SITE_COND_BACK_NO_INCDEC
            } else {
                SITE_COND_FWD_NO_INCDEC
            }
        }
        "jmp" | "jmpq" => {
            if op.starts_with('*') {
                SITE_IND_JMP
            } else {
                SITE_DIR_JMP
            }
        }
        "call" | "callq" => {
            if op.starts_with('*') {
                SITE_IND_CALL
            } else {
                SITE_DIR_CALL
            }
        }
        "ret" | "retq" => SITE_RET,
        other => match strip_att_size_suffix(other) {
            "cmp" | "test" => SITE_FUSE_CMP_TEST,
            "add" | "sub" | "and" => SITE_FUSE_ALU,
            "inc" | "dec" => SITE_FUSE_INC_DEC,
            _ => SITE_NONE,
        },
    }
}

impl StaticBranchMap {
    /// Disassemble `binary` with `objdump -d --no-show-raw-insn` and read symbol addresses via `nm`.
    pub fn from_binary(binary: &Path) -> Self {
        let mut symbols = HashMap::new();
        if let Ok(out) = Command::new("nm").arg("-n").arg(binary).output() {
            let txt = String::from_utf8_lossy(&out.stdout);
            for line in txt.lines() {
                let mut it = line.split_whitespace();
                let Some(addr_s) = it.next() else { continue };
                let Some(_ty) = it.next() else { continue };
                let Some(name) = it.next() else { continue };
                if let Ok(addr) = u64::from_str_radix(addr_s, 16) {
                    symbols.entry(name.to_string()).or_insert(addr);
                }
            }
        }

        let out = Command::new("objdump")
            .args(["-d", "--no-show-raw-insn"])
            .arg(binary)
            .output()
            .expect("run objdump -d");
        assert!(
            out.status.success(),
            "objdump -d failed on {}: {}",
            binary.display(),
            String::from_utf8_lossy(&out.stderr)
        );
        let txt = String::from_utf8_lossy(&out.stdout);

        let mut min_vma = u64::MAX;
        let mut max_vma = 0u64;
        let mut parsed: Vec<(u64, u8)> = Vec::with_capacity(1 << 16);
        let mut func_ranges: HashMap<String, (u64, u64)> = HashMap::new();
        let mut cur_func: Option<(String, u64)> = None;
        let mut last_vma = 0u64;

        let mut n_cond = 0usize;
        let mut n_ind = 0usize;
        let mut n_call = 0usize;
        let mut n_ret = 0usize;

        for line in txt.lines() {
            if line.ends_with(">:") {
                if let Some((addr_s, rest)) = line.split_once(' ') {
                    if let Ok(addr) = u64::from_str_radix(addr_s.trim(), 16) {
                        if let Some((prev_name, prev_start)) = cur_func.take() {
                            func_ranges.insert(prev_name, (prev_start, addr.max(last_vma + 16)));
                        }
                        let fname = rest.trim().trim_start_matches('<').trim_end_matches(">:").to_string();
                        symbols.entry(fname.clone()).or_insert(addr);
                        cur_func = Some((fname, addr));
                    }
                }
                continue;
            }
            let Some((lhs, rhs)) = line.split_once(':') else { continue };
            let lhs_t = lhs.trim();
            if lhs_t.is_empty() || !lhs_t.bytes().all(|b| b.is_ascii_hexdigit()) {
                continue;
            }
            let Ok(vma) = u64::from_str_radix(lhs_t, 16) else { continue };
            if vma < min_vma { min_vma = vma; }
            if vma > max_vma { max_vma = vma; }
            last_vma = vma;

            let site = classify_insn(vma, rhs.trim());
            if site != SITE_NONE {
                parsed.push((vma, site));
                match site {
                    SITE_COND_FWD | SITE_COND_BACK | SITE_COND_FWD_NO_INCDEC | SITE_COND_BACK_NO_INCDEC => n_cond += 1,
                    SITE_IND_JMP | SITE_IND_CALL => n_ind += 1,
                    SITE_DIR_CALL => n_call += 1,
                    SITE_RET => n_ret += 1,
                    _ => {}
                }
            }
        }
        if let Some((prev_name, prev_start)) = cur_func.take() {
            func_ranges.insert(prev_name, (prev_start, last_vma + 16));
        }

        let (text_vma_start, text_vma_end, mut sites) = if min_vma <= max_vma {
            let start = min_vma;
            let end = max_vma + 1;
            (start, end, vec![SITE_NONE; (end - start) as usize])
        } else {
            (0, 0, Vec::new())
        };
        for (vma, site) in parsed {
            sites[(vma - text_vma_start) as usize] = site;
        }

        Self {
            text_vma_start,
            text_vma_end,
            sites,
            symbols,
            func_ranges,
            n_cond,
            n_ind,
            n_call,
            n_ret,
        }
    }

    #[inline]
    pub fn lookup(&self, live_pc: u64, pie_slide: u64) -> Option<u8> {
        let vma = live_pc.wrapping_sub(pie_slide);
        if vma >= self.text_vma_start && vma < self.text_vma_end {
            Some(self.sites[(vma - self.text_vma_start) as usize])
        } else {
            None
        }
    }
}

/// Streaming branch & macro-fusion tracker driven by Lackey `I  <pc>,<len>` lines.
pub struct StreamingBranchSim<'a> {
    map: &'a StaticBranchMap,
    pub pie_slide: u64,
    pub slide_ready: bool,
    pub bp: BranchPredictor,
    pub ext_taken: u64,
    pub ext_taken_by_stage: HashMap<u8, u64>,
    pub fused_pairs: u64,
    pub fused_by_stage: HashMap<u8, u64>,
    pub insns_in_text: u64,
    pub insns_ext: u64,
    prev_pc: u64,
    prev_len: u64,
    prev_site: Option<u8>,
    prev_stage: u8,
    has_prev: bool,
}

impl<'a> StreamingBranchSim<'a> {
    pub fn new(map: &'a StaticBranchMap) -> Self {
        Self {
            map,
            pie_slide: 0,
            slide_ready: false,
            bp: BranchPredictor::new(),
            ext_taken: 0,
            ext_taken_by_stage: HashMap::new(),
            fused_pairs: 0,
            fused_by_stage: HashMap::new(),
            insns_in_text: 0,
            insns_ext: 0,
            prev_pc: 0,
            prev_len: 0,
            prev_site: None,
            prev_stage: 0,
            has_prev: false,
        }
    }

    pub fn set_slide_from_sym(&mut self, sym: &str, live_addr: u64) -> bool {
        if let Some(&vma) = self.map.symbols.get(sym) {
            self.pie_slide = live_addr.wrapping_sub(vma);
            self.slide_ready = true;
            true
        } else {
            false
        }
    }

    pub fn reset_prev(&mut self) {
        self.has_prev = false;
    }

    #[inline]
    fn can_macro_fuse(prev_site: u8, cur_site: u8) -> bool {
        match prev_site {
            SITE_FUSE_CMP_TEST | SITE_FUSE_ALU => matches!(
                cur_site,
                SITE_COND_FWD | SITE_COND_BACK | SITE_COND_FWD_NO_INCDEC | SITE_COND_BACK_NO_INCDEC
            ),
            SITE_FUSE_INC_DEC => matches!(cur_site, SITE_COND_FWD | SITE_COND_BACK),
            _ => false,
        }
    }

    #[inline]
    pub fn observe_insn(&mut self, stage: u8, pc: u64, len: u64) {
        if !self.slide_ready {
            return;
        }
        let site = self.map.lookup(pc, self.pie_slide);
        if self.has_prev {
            let fallthrough = self.prev_pc.wrapping_add(self.prev_len);
            let b_last = fallthrough.wrapping_sub(1);
            match self.prev_site {
                Some(SITE_NONE) => {}
                Some(SITE_FUSE_CMP_TEST | SITE_FUSE_ALU | SITE_FUSE_INC_DEC) => {
                    if pc == fallthrough {
                        if let (Some(ps), Some(cs)) = (self.prev_site, site) {
                            if Self::can_macro_fuse(ps, cs) {
                                self.fused_pairs += 1;
                                *self.fused_by_stage.entry(stage).or_insert(0) += 1;
                            }
                        }
                    }
                }
                Some(SITE_COND_FWD | SITE_COND_FWD_NO_INCDEC) => {
                    let taken = pc != fallthrough;
                    self.bp.observe_cond(self.prev_stage, self.prev_pc, taken, false);
                    if taken {
                        self.bp.observe_taken_phr(b_last, pc);
                    }
                }
                Some(SITE_COND_BACK | SITE_COND_BACK_NO_INCDEC) => {
                    let taken = pc != fallthrough;
                    self.bp.observe_cond(self.prev_stage, self.prev_pc, taken, true);
                    if taken {
                        self.bp.observe_taken_phr(b_last, pc);
                    }
                }
                Some(SITE_IND_JMP) => {
                    self.bp.observe_indirect(self.prev_stage, self.prev_pc, pc);
                    self.bp.observe_taken_phr(b_last, pc);
                }
                Some(SITE_DIR_CALL) => {
                    self.bp.observe_call(self.prev_stage, self.prev_pc, fallthrough, pc);
                    self.bp.observe_taken_phr(b_last, pc);
                }
                Some(SITE_IND_CALL) => {
                    self.bp.observe_call(self.prev_stage, self.prev_pc, fallthrough, pc);
                    self.bp.observe_indirect(self.prev_stage, self.prev_pc, pc);
                    self.bp.observe_taken_phr(b_last, pc);
                }
                Some(SITE_RET) => {
                    self.bp.observe_ret(self.prev_stage, pc);
                    self.bp.observe_taken_phr(b_last, pc);
                }
                Some(SITE_DIR_JMP) => {
                    self.bp.observe_direct_jmp(self.prev_stage, self.prev_pc, pc);
                    self.bp.observe_taken_phr(b_last, pc);
                }
                None => {
                    if pc != fallthrough && pc != self.prev_pc {
                        self.ext_taken += 1;
                        *self.ext_taken_by_stage.entry(self.prev_stage).or_insert(0) += 1;
                        self.bp.observe_taken_phr(b_last, pc);
                    }
                    if site.is_some() {
                        self.bp.sync_rsb_on_ext_return(pc);
                    }
                }
                Some(_) => {}
            }
        }
        if site.is_some() {
            self.insns_in_text += 1;
        } else {
            self.insns_ext += 1;
        }
        self.prev_pc = pc;
        self.prev_len = len;
        self.prev_site = site;
        self.prev_stage = stage;
        self.has_prev = true;
    }

    pub fn format_summary_json(&self, stage_names: &[String]) -> String {
        let t = &self.bp.total;
        let total_taken = t.total_taken() + self.ext_taken;
        let mut stage_parts = Vec::new();
        for (i, name) in stage_names.iter().enumerate() {
            let sid = i as u8;
            let st: BranchStats = self.bp.by_stage.get(&sid).copied().unwrap_or_default();
            let ext_t = self.ext_taken_by_stage.get(&sid).copied().unwrap_or(0);
            let fused = self.fused_by_stage.get(&sid).copied().unwrap_or(0);
            if st.cond_exec == 0 && st.ind_exec == 0 && st.call_exec == 0 && st.ret_exec == 0 && ext_t == 0 && fused == 0 {
                continue;
            }
            stage_parts.push(format!(
                "\"{name}\":{{\"cond_exec\":{},\"cond_taken\":{},\"tage_cond_miss\":{},\"hsw_cond_miss\":{},\"toy_cond_miss\":{},\"ind_exec\":{},\"ittage_ind_miss\":{},\"toy_ind_miss\":{},\"call_exec\":{},\"ret_exec\":{},\"rsb_ret_miss\":{},\"direct_jmp_exec\":{},\"ext_taken\":{},\"total_taken\":{},\"fused_pairs\":{}}}",
                st.cond_exec, st.cond_taken, st.tage_cond_miss, st.hsw_cond_miss, st.toy_cond_miss,
                st.ind_exec, st.ittage_ind_miss, st.toy_ind_miss,
                st.call_exec, st.ret_exec, st.rsb_ret_miss, st.direct_jmp_exec,
                ext_t, st.total_taken() + ext_t, fused,
            ));
        }
        format!(
            "{{\"slide_ready\":{},\"insns_in_text\":{},\"insns_ext\":{},\"cond_exec\":{},\"cond_taken\":{},\"tage_cond_miss\":{},\"hsw_cond_miss\":{},\"toy_cond_miss\":{},\"ind_exec\":{},\"ittage_ind_miss\":{},\"toy_ind_miss\":{},\"call_exec\":{},\"ret_exec\":{},\"rsb_ret_miss\":{},\"direct_jmp_exec\":{},\"ext_taken\":{},\"total_taken\":{},\"fused_pairs\":{},\"by_stage\":{{{}}}}}",
            self.slide_ready, self.insns_in_text, self.insns_ext,
            t.cond_exec, t.cond_taken, t.tage_cond_miss, t.hsw_cond_miss, t.toy_cond_miss,
            t.ind_exec, t.ittage_ind_miss, t.toy_ind_miss,
            t.call_exec, t.ret_exec, t.rsb_ret_miss, t.direct_jmp_exec,
            self.ext_taken, total_taken, self.fused_pairs, stage_parts.join(","),
        )
    }
}

/// Standalone Lackey `I` stream simulator filtered to a specific function symbol (for Peer 1 probes).
pub fn run_branch_sim_stdin(binary: &Path, sym_filter: Option<&str>) {
    let map = StaticBranchMap::from_binary(binary);
    let mut sim = StreamingBranchSim::new(&map);
    let mut filter_range: Option<(u64, u64)> = None;
    let stdin = std::io::stdin();
    let mut r = std::io::BufReader::with_capacity(1 << 20, stdin.lock());
    let mut line = String::with_capacity(128);
    let mut insns_matched = 0u64;

    loop {
        line.clear();
        if r.read_line(&mut line).expect("read stdin") == 0 {
            break;
        }
        if let Some(rest) = line.trim().strip_prefix("DSTL_PIE_REF ") {
            if let Some((sym, addr_s)) = rest.split_once(':') {
                if let Ok(live_addr) = u64::from_str_radix(addr_s.trim().trim_start_matches("0x"), 16) {
                    if sim.set_slide_from_sym(sym.trim(), live_addr) {
                        if let Some(sf) = sym_filter {
                            if let Some(&(lo, hi)) = map.func_ranges.get(sf) {
                                filter_range = Some((lo.wrapping_add(sim.pie_slide), hi.wrapping_add(sim.pie_slide)));
                            }
                        }
                    }
                }
            }
            continue;
        }
        let b = line.as_bytes();
        if b.len() < 4 || b[0] != b'I' || !sim.slide_ready {
            continue;
        }
        let rest = &line[2..];
        let Some((a, s)) = rest.split_once(',') else { continue };
        let Ok(pc) = u64::from_str_radix(a.trim(), 16) else { continue };
        let Ok(len) = s.trim().parse::<u64>() else { continue };
        if let Some((lo, hi)) = filter_range {
            if pc < lo || pc >= hi {
                sim.reset_prev();
                continue;
            }
        }
        insns_matched += 1;
        sim.observe_insn(0, pc, len);
    }

    let t = &sim.bp.total;
    println!(
        "{{\"sym\":\"{}\",\"slide_ready\":{},\"insns\":{},\"fused_pairs\":{},\"cond_exec\":{},\"cond_taken\":{},\"tage_cond_miss\":{},\"hsw_cond_miss\":{},\"toy_cond_miss\":{},\"ind_exec\":{},\"ittage_ind_miss\":{},\"toy_ind_miss\":{},\"call_exec\":{},\"ret_exec\":{},\"rsb_ret_miss\":{},\"direct_jmp_exec\":{},\"total_taken\":{}}}",
        sym_filter.unwrap_or("*"),
        sim.slide_ready,
        insns_matched,
        sim.fused_pairs,
        t.cond_exec,
        t.cond_taken,
        t.tage_cond_miss,
        t.hsw_cond_miss,
        t.toy_cond_miss,
        t.ind_exec,
        t.ittage_ind_miss,
        t.toy_ind_miss,
        t.call_exec,
        t.ret_exec,
        t.rsb_ret_miss,
        t.direct_jmp_exec,
        t.total_taken() + sim.ext_taken,
    );
}
