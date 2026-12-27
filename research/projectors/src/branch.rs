//! Hardware-faithful Haswell-class branch predictor projector (TAGE + Loop + ITTAGE + RSB)
//! alongside a toy 2-bit/1-target-BTB reference (matching Callgrind `--branch-sim=yes`).
//!
//! Generic over any dynamic branch stream `(pc, kind, taken, target)`; zero codebase coupling.
//!
//! Architecture (standard published Haswell-class parameters, Seznec ISCA 2006 / JILP 2011):
//!   - **Conditional TAGE**:
//!       * Base bimodal table: 16K entries, 2-bit saturating counters
//!       * 6 tagged tables with geometric global-history lengths `[4, 8, 16, 32, 64, 128]`,
//!         2048 entries each, 10-bit tags, 3-bit signed prediction counters, 2-bit useful bits
//!       * 64-entry Loop Predictor (4-way, 10-bit tag, 10-bit trip count, 2-bit confidence)
//!   - **Indirect ITTAGE**:
//!       * Base 512-entry BTB + 4 tagged tables with geometric history lengths `[4, 12, 32, 64]`,
//!         1024 entries each, 12-bit tags, 2-bit useful bits
//!   - **Return Stack Buffer (RSB)**: 16-entry circular stack (Haswell hardware depth)
//!   - **Taken-branch counter**: tracks total taken branches for Haswell front-end fetch limit
//!     (measured ~1.7 cyc/taken-branch on controlled VM probes).

use std::collections::HashMap;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BranchKind {
    Cond,
    Indirect,
    Call,
    Ret,
    DirectJmp,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct BranchStats {
    pub cond_exec: u64,
    pub cond_taken: u64,
    pub tage_cond_miss: u64,
    pub hsw_cond_miss: u64,
    pub toy_cond_miss: u64,
    pub ind_exec: u64,
    pub ittage_ind_miss: u64,
    pub toy_ind_miss: u64,
    pub call_exec: u64,
    pub ret_exec: u64,
    pub rsb_ret_miss: u64,
    pub direct_jmp_exec: u64,
}

impl BranchStats {
    pub fn total_taken(&self) -> u64 {
        self.cond_taken + self.ind_exec + self.call_exec + self.ret_exec + self.direct_jmp_exec
    }
    pub fn add(&mut self, other: &BranchStats) {
        self.cond_exec += other.cond_exec;
        self.cond_taken += other.cond_taken;
        self.tage_cond_miss += other.tage_cond_miss;
        self.hsw_cond_miss += other.hsw_cond_miss;
        self.toy_cond_miss += other.toy_cond_miss;
        self.ind_exec += other.ind_exec;
        self.ittage_ind_miss += other.ittage_ind_miss;
        self.toy_ind_miss += other.toy_ind_miss;
        self.call_exec += other.call_exec;
        self.ret_exec += other.ret_exec;
        self.rsb_ret_miss += other.rsb_ret_miss;
        self.direct_jmp_exec += other.direct_jmp_exec;
    }
}

#[derive(Clone, Copy, Default)]
struct TageEntry {
    valid: bool,
    tag: u16,
    ctr: i8, // 3-bit signed: -4..=3; >= 0 predicts taken
    u: u8,   // 2-bit useful: 0..=3
}

#[derive(Clone, Copy, Default)]
struct LoopEntry {
    tag: u16,
    past_iter: u16,
    cur_iter: u16,
    conf: u8, // 0..=3 (predicts exit when conf >= 2 && past_iter > 0)
}

#[derive(Clone, Copy, Default)]
struct IttageEntry {
    valid: bool,
    tag: u16,
    target: u64,
    u: u8,
}

const TAGE_HIST_LENS: [usize; 6] = [4, 8, 16, 32, 64, 128];
const TAGE_ENTRIES: usize = 2048;
const TAGE_MASK: usize = TAGE_ENTRIES - 1;
const BIMODAL_ENTRIES: usize = 16384;
const BIMODAL_MASK: usize = BIMODAL_ENTRIES - 1;

const ITTAGE_HIST_LENS: [usize; 4] = [12, 32, 72, 160];
const ITTAGE_ENTRIES: usize = 1024;
const ITTAGE_MASK: usize = ITTAGE_ENTRIES - 1;

const LOOP_SETS: usize = 16;
const LOOP_WAYS: usize = 4;

const RSB_SIZE: usize = 16;

/// 256-bit finite-horizon global branch & target history register (4 x u64).
#[derive(Clone, Copy, Default)]
struct GlobalHist {
    w: [u64; 4],
}

impl GlobalHist {
    #[inline]
    fn push_bits(&mut self, val: u64, nbits: u32) {
        let shift = 64 - nbits;
        let c0 = self.w[0] >> shift;
        let c1 = self.w[1] >> shift;
        let c2 = self.w[2] >> shift;
        self.w[0] = (self.w[0] << nbits) | (val & ((1u64 << nbits) - 1));
        self.w[1] = (self.w[1] << nbits) | c0;
        self.w[2] = (self.w[2] << nbits) | c1;
        self.w[3] = (self.w[3] << nbits) | c2;
    }

    #[inline]
    fn push_bit(&mut self, taken: bool, _pc: u64) {
        self.push_bits(u64::from(taken), 1);
    }

    #[inline]
    fn push_target(&mut self, pc: u64, target: u64) {
        // Compress (pc, target) into 8 finite-horizon history bits without nearby-target collisions
        let h = ((target >> 1) ^ (target >> 9) ^ (pc >> 2)) & 0xff;
        self.push_bits(h, 8);
    }

    /// Fold the newest `bits` (up to 256) of GHR into a 64-bit hash.
    #[inline]
    fn fold(&self, bits: usize) -> u64 {
        let mut acc = 0u64;
        let mut rem = bits.min(256);
        let mut idx = 0usize;
        while rem > 0 && idx < 4 {
            let take = rem.min(64);
            let mask = if take == 64 { u64::MAX } else { (1u64 << take) - 1 };
            acc ^= mix64((self.w[idx] & mask).wrapping_add((idx as u64 + 1).wrapping_mul(0x9e37_79b9)));
            rem -= take;
            idx += 1;
        }
        mix64(acc)
    }
}

#[inline]
fn mix64(mut x: u64) -> u64 {
    x ^= x >> 30;
    x = x.wrapping_mul(0xbf58_476d_1ce4_e5b9);
    x ^= x >> 27;
    x = x.wrapping_mul(0x94d0_49bb_1331_11eb);
    x ^ (x >> 31)
}

/// Published Intel Haswell-class Conditional Branch Predictor (Half&Half, IEEE S&P 2023):
/// - 186-bit Path History Register (PHR): 93 taken branches x 2 bits, updated ONLY on taken
///   branches via `PHR = (PHR << 2) ^ footprint16(B_last, Target)`.
/// - 3 tagged 4-way set-associative PHTs (512 sets x 4 ways = 2048 entries each, 9-bit index
///   including PC[4], 9-bit tag, 3-bit signed prediction counter, 2-bit usefulness).
/// - Assumption (explicitly flagged): history lengths `[22, 58, 186]` bits are published for
///   Skylake and assumed here for Haswell; base bimodal table is modeled as 4096 2-bit entries
///   indexed by `PC[15:4]`.
#[derive(Clone, Copy, Default)]
struct HswEntry {
    valid: bool,
    tag: u16,
    ctr: i8, // -4..=3; >= 0 predicts taken
    u: u8,   // 0..=3
}

const HSW_HIST_LENS: [usize; 3] = [22, 58, 186];
const HSW_SETS: usize = 512;
const HSW_WAYS: usize = 4;
const HSW_BIMODAL_ENTRIES: usize = 4096;
const HSW_PHR_TOP_MASK: u64 = (1u64 << 58) - 1; // 186 = 64 + 64 + 58

struct HaswellCbp {
    phr: [u64; 3],
    bimodal: Vec<u8>,
    tables: [Vec<HswEntry>; 3],
    cond_count: u64,
    rng: u64,
}

impl HaswellCbp {
    fn new() -> Self {
        Self {
            phr: [0; 3],
            bimodal: vec![2; HSW_BIMODAL_ENTRIES],
            tables: std::array::from_fn(|_| vec![HswEntry::default(); HSW_SETS * HSW_WAYS]),
            cond_count: 0,
            rng: 0xd1b5_4a32_d192_ed03,
        }
    }

    #[inline]
    fn footprint16(b_last: u64, target: u64) -> u16 {
        let b = |bit: u32| (b_last >> bit) & 1;
        let t = |bit: u32| (target >> bit) & 1;
        let f = (b(6) ^ t(0))
            | ((b(7) ^ t(1)) << 1)
            | ((b(10) ^ t(2)) << 2)
            | ((b(11) ^ t(3)) << 3)
            | ((b(14) ^ t(4)) << 4)
            | ((b(15) ^ t(5)) << 5)
            | (b(4) << 6)
            | (b(5) << 7)
            | (b(8) << 8)
            | (b(9) << 9)
            | (b(12) << 10)
            | (b(13) << 11)
            | (b(16) << 12)
            | (b(17) << 13)
            | (b(18) << 14)
            | (b(19) << 15);
        f as u16
    }

    #[inline]
    fn push_taken(&mut self, b_last: u64, target: u64) {
        let fp = u64::from(Self::footprint16(b_last, target));
        let c0 = self.phr[0] >> 62;
        let c1 = self.phr[1] >> 62;
        self.phr[0] = (self.phr[0] << 2) ^ fp;
        self.phr[1] = (self.phr[1] << 2) | c0;
        self.phr[2] = ((self.phr[2] << 2) | c1) & HSW_PHR_TOP_MASK;
    }

    #[inline]
    fn fold_phr(&self, bits: usize) -> u64 {
        let mut acc = 0u64;
        let mut rem = bits.min(186);
        let mut idx = 0usize;
        while rem > 0 && idx < 3 {
            let take = rem.min(64);
            let mask = if take == 64 { u64::MAX } else { (1u64 << take) - 1 };
            acc ^= mix64((self.phr[idx] & mask).wrapping_add((idx as u64 + 1).wrapping_mul(0x9e37_79b9)));
            rem -= take;
            idx += 1;
        }
        mix64(acc)
    }

    #[inline]
    fn set_tag(&self, table: usize, pc: u64) -> (usize, u16) {
        let hlen = HSW_HIST_LENS[table];
        let fh = self.fold_phr(hlen);
        let salt = (table as u64 + 1).wrapping_mul(0x632b_e59b_d9b4_e019);
        // 9-bit set index incorporating PC[4] explicitly (Half&Half)
        let pc4 = ((pc >> 4) & 1) as usize;
        let h_idx = mix64(pc ^ fh ^ salt);
        let set = (((h_idx as usize) & (HSW_SETS - 1)) & !1) | pc4;
        let h_tag = mix64((pc >> 1) ^ fh.rotate_left(17) ^ (salt << 3));
        (set, (h_tag & 0x1ff) as u16)
    }

    #[inline]
    fn next_rng(&mut self) -> u64 {
        self.rng ^= self.rng << 13;
        self.rng ^= self.rng >> 7;
        self.rng ^= self.rng << 17;
        self.rng
    }

    fn predict_and_update(&mut self, pc: u64, taken: bool) -> bool {
        self.cond_count += 1;
        let b_idx = ((pc >> 4) as usize) & (HSW_BIMODAL_ENTRIES - 1);
        let base_pred = self.bimodal[b_idx] >= 2;

        let mut provider: Option<(usize, usize)> = None;
        let mut alt_pred = base_pred;
        let mut sets = [0usize; 3];
        let mut tags = [0u16; 3];
        for t in 0..3 {
            let (set, tg) = self.set_tag(t, pc);
            sets[t] = set;
            tags[t] = tg;
            let base = set * HSW_WAYS;
            for w in 0..HSW_WAYS {
                let e = &self.tables[t][base + w];
                if e.valid && e.tag == tg {
                    if let Some((pt, pslot)) = provider {
                        alt_pred = self.tables[pt][pslot].ctr >= 0;
                    }
                    provider = Some((t, base + w));
                    break;
                }
            }
        }
        let pred = match provider {
            Some((pt, pslot)) => self.tables[pt][pslot].ctr >= 0,
            None => base_pred,
        };
        let miss = pred != taken;

        if let Some((pt, pslot)) = provider {
            let e = &mut self.tables[pt][pslot];
            if taken {
                if e.ctr < 3 { e.ctr += 1; }
            } else if e.ctr > -4 {
                e.ctr -= 1;
            }
            if pred != alt_pred {
                if pred == taken {
                    if e.u < 3 { e.u += 1; }
                } else if e.u > 0 {
                    e.u -= 1;
                }
            }
        } else {
            self.bimodal[b_idx] = if taken {
                (self.bimodal[b_idx] + 1).min(3)
            } else {
                self.bimodal[b_idx].saturating_sub(1)
            };
        }

        if miss {
            let start_t = provider.map_or(0, |(pt, _)| pt + 1);
            if start_t < 3 {
                let mut allocated = false;
                let r = (self.next_rng() as usize) & 1;
                for t in start_t..3 {
                    let base = sets[t] * HSW_WAYS;
                    let mut chosen: Option<usize> = None;
                    for w in 0..HSW_WAYS {
                        let e = &self.tables[t][base + w];
                        if !e.valid || e.u == 0 {
                            chosen = Some(base + w);
                            break;
                        }
                    }
                    if let Some(slot) = chosen {
                        self.tables[t][slot] = HswEntry {
                            valid: true,
                            tag: tags[t],
                            ctr: if taken { 0 } else { -1 },
                            u: 0,
                        };
                        allocated = true;
                        if r == 0 || t + 1 >= 3 {
                            break;
                        }
                    }
                }
                if !allocated {
                    for t in start_t..3 {
                        let base = sets[t] * HSW_WAYS;
                        for w in 0..HSW_WAYS {
                            self.tables[t][base + w].u = self.tables[t][base + w].u.saturating_sub(1);
                        }
                    }
                }
            }
        }

        if (self.cond_count & 0x3_ffff) == 0 {
            for t in 0..3 {
                for e in &mut self.tables[t] {
                    e.u >>= 1;
                }
            }
        }
        miss
    }
}

pub struct BranchPredictor {
    // TAGE
    bimodal: Vec<u8>, // 2-bit: 0..=3, >=2 taken
    tage: [Vec<TageEntry>; 6],
    loops: Vec<LoopEntry>, // LOOP_SETS * LOOP_WAYS
    // Published Haswell 186-bit PHR + 3x4-way PHT
    hsw: HaswellCbp,
    // ITTAGE
    base_btb: Vec<u64>, // 512 entries
    ittage: [Vec<IttageEntry>; 4],
    // RSB
    rsb: [u64; RSB_SIZE],
    rsb_top: usize,
    // Global history
    ghr: GlobalHist,
    // Toy Callgrind-equivalent reference (6-bit GHR XOR PC into 16K 2-bit + 512-entry 1-target BTB)
    toy_cond: Vec<u8>,
    toy_ghr: u16,
    toy_btb: Vec<u64>,
    // Counters
    branch_count: u64,
    rng: u64,
    pub total: BranchStats,
    pub by_stage: HashMap<u8, BranchStats>,
}

impl Default for BranchPredictor {
    fn default() -> Self {
        Self::new()
    }
}

impl BranchPredictor {
    pub fn new() -> Self {
        Self {
            bimodal: vec![2; BIMODAL_ENTRIES],
            tage: std::array::from_fn(|_| vec![TageEntry::default(); TAGE_ENTRIES]),
            loops: vec![LoopEntry::default(); LOOP_SETS * LOOP_WAYS],
            hsw: HaswellCbp::new(),
            base_btb: vec![0; 512],
            ittage: std::array::from_fn(|_| vec![IttageEntry::default(); ITTAGE_ENTRIES]),
            rsb: [0; RSB_SIZE],
            rsb_top: 0,
            ghr: GlobalHist::default(),
            toy_cond: vec![2; 16384],
            toy_ghr: 0,
            toy_btb: vec![0; 512],
            branch_count: 0,
            rng: 0x9e37_79b9_7f4a_7c15,
            total: BranchStats::default(),
            by_stage: HashMap::new(),
        }
    }

    /// Update the Haswell PHR with a taken branch's last instruction byte address and target.
    #[inline]
    pub fn observe_taken_phr(&mut self, b_last: u64, target: u64) {
        self.hsw.push_taken(b_last, target);
    }

    #[inline]
    fn next_rng(&mut self) -> u64 {
        self.rng ^= self.rng << 13;
        self.rng ^= self.rng >> 7;
        self.rng ^= self.rng << 17;
        self.rng
    }

    #[inline]
    fn tage_idx_tag(&self, table: usize, pc: u64) -> (usize, u16) {
        let hlen = TAGE_HIST_LENS[table];
        let fh = self.ghr.fold(hlen);
        let salt = (table as u64 + 1).wrapping_mul(0x9e37_79b9);
        let h1 = mix64(pc ^ fh ^ salt);
        let h2 = mix64((pc >> 1) ^ (fh.rotate_left(13)) ^ (salt << 3));
        ((h1 as usize) & TAGE_MASK, (h2 & 0x3ff) as u16)
    }

    #[inline]
    fn ittage_idx_tag(&self, table: usize, pc: u64) -> (usize, u16) {
        let hlen = ITTAGE_HIST_LENS[table];
        let fh = self.ghr.fold(hlen);
        let salt = (table as u64 + 17).wrapping_mul(0x517c_c1b7);
        let h1 = mix64(pc ^ fh ^ salt);
        let h2 = mix64((pc >> 2) ^ (fh.rotate_left(9)) ^ (salt << 5));
        ((h1 as usize) & ITTAGE_MASK, (h2 & 0xfff) as u16)
    }

    pub fn observe_cond(&mut self, stage: u8, pc: u64, taken: bool, is_back_edge: bool) {
        self.branch_count += 1;
        // 1. Toy Callgrind-equivalent reference (6-bit GHR XOR PC into 16K 2-bit table)
        let toy_idx = (((pc >> 1) as usize) ^ (self.toy_ghr as usize)) & 0x3fff;
        let toy_pred = self.toy_cond[toy_idx] >= 2;
        let toy_miss = toy_pred != taken;
        self.toy_cond[toy_idx] = if taken {
            (self.toy_cond[toy_idx] + 1).min(3)
        } else {
            self.toy_cond[toy_idx].saturating_sub(1)
        };
        self.toy_ghr = ((self.toy_ghr << 1) | u16::from(taken)) & 0x3f;

        // 2. TAGE prediction
        let b_idx = ((pc >> 1) as usize) & BIMODAL_MASK;
        let base_pred = self.bimodal[b_idx] >= 2;

        let mut provider: Option<(usize, usize)> = None;
        let mut alt_pred = base_pred;
        let mut idxs = [0usize; 6];
        let mut tags = [0u16; 6];
        for t in 0..6 {
            let (ix, tg) = self.tage_idx_tag(t, pc);
            idxs[t] = ix;
            tags[t] = tg;
            if self.tage[t][ix].valid && self.tage[t][ix].tag == tg {
                if let Some((pt, pix)) = provider {
                    alt_pred = self.tage[pt][pix].ctr >= 0;
                }
                provider = Some((t, ix));
            }
        }
        let tage_pred = match provider {
            Some((pt, pix)) => self.tage[pt][pix].ctr >= 0,
            None => base_pred,
        };

        // 3. Loop predictor override on back-edges
        let mut final_pred = tage_pred;
        let mut loop_used = false;
        let mut loop_slot: Option<usize> = None;
        if is_back_edge {
            let set = ((pc >> 2) as usize) & (LOOP_SETS - 1);
            let ltag = ((pc >> 6) & 0x3ff) as u16;
            let base = set * LOOP_WAYS;
            for w in 0..LOOP_WAYS {
                if self.loops[base + w].tag == ltag && self.loops[base + w].past_iter > 0 {
                    loop_slot = Some(base + w);
                    break;
                }
            }
            if let Some(s) = loop_slot {
                let le = &self.loops[s];
                if le.conf >= 2 && le.past_iter > 0 {
                    // Back-edge normally taken while cur_iter < past_iter, not-taken on exit
                    final_pred = le.cur_iter + 1 < le.past_iter;
                    loop_used = true;
                }
            }
        }

        let tage_miss = final_pred != taken;

        // Update Loop Predictor on back-edges
        if is_back_edge {
            let set = ((pc >> 2) as usize) & (LOOP_SETS - 1);
            let ltag = ((pc >> 6) & 0x3ff) as u16;
            let base = set * LOOP_WAYS;
            let slot = loop_slot.unwrap_or_else(|| {
                // Find empty or lowest-conf slot
                let mut best = base;
                for w in 1..LOOP_WAYS {
                    if self.loops[base + w].conf < self.loops[best].conf {
                        best = base + w;
                    }
                }
                self.loops[best] = LoopEntry { tag: ltag, past_iter: 0, cur_iter: 0, conf: 0 };
                best
            });
            let le = &mut self.loops[slot];
            if taken {
                le.cur_iter = le.cur_iter.saturating_add(1);
                if le.past_iter > 0 && le.cur_iter > le.past_iter {
                    le.conf = 0;
                }
            } else {
                // Loop exited
                let trip = le.cur_iter.saturating_add(1);
                if le.past_iter == trip {
                    le.conf = (le.conf + 1).min(3);
                } else {
                    le.past_iter = trip;
                    le.conf = 0;
                }
                le.cur_iter = 0;
            }
        }

        // Update TAGE tables
        if let Some((pt, pix)) = provider {
            let e = &mut self.tage[pt][pix];
            if taken {
                if e.ctr < 3 { e.ctr += 1; }
            } else if e.ctr > -4 {
                e.ctr -= 1;
            }
            if tage_pred != alt_pred {
                if tage_pred == taken {
                    if e.u < 3 { e.u += 1; }
                } else if e.u > 0 {
                    e.u -= 1;
                }
            }
        } else {
            self.bimodal[b_idx] = if taken {
                (self.bimodal[b_idx] + 1).min(3)
            } else {
                self.bimodal[b_idx].saturating_sub(1)
            };
        }

        // Allocate on TAGE mispredict (if not predicted cleanly by loop predictor)
        if tage_pred != taken && !(loop_used && !tage_miss) {
            let start_t = provider.map_or(0, |(pt, _)| pt + 1);
            if start_t < 6 {
                let mut allocated = false;
                let r = (self.next_rng() as usize) & 1;
                for t in start_t..6 {
                    let ix = idxs[t];
                    if !self.tage[t][ix].valid || self.tage[t][ix].u == 0 {
                        self.tage[t][ix] = TageEntry {
                            valid: true,
                            tag: tags[t],
                            ctr: if taken { 0 } else { -1 },
                            u: 0,
                        };
                        allocated = true;
                        if r == 0 || t + 1 >= 6 {
                            break;
                        }
                    }
                }
                if !allocated {
                    for t in start_t..6 {
                        let ix = idxs[t];
                        self.tage[t][ix].u = self.tage[t][ix].u.saturating_sub(1);
                    }
                }
            }
        }

        // Periodic graceful reset of useful bits (every 256K branches)
        if (self.branch_count & 0x3_ffff) == 0 {
            for t in 0..6 {
                for e in &mut self.tage[t] {
                    e.u >>= 1;
                }
            }
        }

        // 4. Published Haswell 186-bit PHR + 3x4-way PHT (PHR updated by caller on taken branch)
        let hsw_miss = self.hsw.predict_and_update(pc, taken);

        // Update GHR
        self.ghr.push_bit(taken, pc);

        // Record stats
        let rec = |st: &mut BranchStats| {
            st.cond_exec += 1;
            if taken { st.cond_taken += 1; }
            if tage_miss { st.tage_cond_miss += 1; }
            if hsw_miss { st.hsw_cond_miss += 1; }
            if toy_miss { st.toy_cond_miss += 1; }
        };
        rec(&mut self.total);
        rec(self.by_stage.entry(stage).or_default());
    }

    pub fn observe_indirect(&mut self, stage: u8, pc: u64, target: u64) {
        self.branch_count += 1;
        // 1. Toy 512-entry direct-mapped BTB (Callgrind model)
        let btb_idx = ((pc >> 1) as usize) & 511;
        let toy_miss = self.toy_btb[btb_idx] != target;
        self.toy_btb[btb_idx] = target;

        // 2. ITTAGE prediction
        let base_t = self.base_btb[btb_idx];
        let mut provider: Option<(usize, usize)> = None;
        let mut alt_t = base_t;
        let mut idxs = [0usize; 4];
        let mut tags = [0u16; 4];
        for t in 0..4 {
            let (ix, tg) = self.ittage_idx_tag(t, pc);
            idxs[t] = ix;
            tags[t] = tg;
            if self.ittage[t][ix].valid && self.ittage[t][ix].tag == tg {
                if let Some((pt, pix)) = provider {
                    alt_t = self.ittage[pt][pix].target;
                }
                provider = Some((t, ix));
            }
        }
        let pred_t = match provider {
            Some((pt, pix)) => self.ittage[pt][pix].target,
            None => base_t,
        };
        let ittage_miss = pred_t != target;

        // Update ITTAGE
        if let Some((pt, pix)) = provider {
            let e = &mut self.ittage[pt][pix];
            if pred_t != alt_t {
                if !ittage_miss {
                    if e.u < 3 { e.u += 1; }
                } else if e.u > 0 {
                    e.u -= 1;
                }
            }
            if ittage_miss && e.u == 0 {
                e.target = target;
            }
        } else {
            self.base_btb[btb_idx] = target;
        }

        if ittage_miss {
            let start_t = provider.map_or(0, |(pt, _)| pt + 1);
            let mut allocated = false;
            for t in start_t..4 {
                let ix = idxs[t];
                if !self.ittage[t][ix].valid || self.ittage[t][ix].u == 0 {
                    self.ittage[t][ix] = IttageEntry { valid: true, tag: tags[t], target, u: 0 };
                    allocated = true;
                    break;
                }
            }
            if !allocated {
                for t in start_t..4 {
                    let ix = idxs[t];
                    self.ittage[t][ix].u = self.ittage[t][ix].u.saturating_sub(1);
                }
            }
            self.base_btb[btb_idx] = target;
        }

        if (self.branch_count & 0x3_ffff) == 0 {
            for t in 0..4 {
                for e in &mut self.ittage[t] {
                    e.u >>= 1;
                }
            }
        }

        self.ghr.push_target(pc, target);

        let rec = |st: &mut BranchStats| {
            st.ind_exec += 1;
            if ittage_miss { st.ittage_ind_miss += 1; }
            if toy_miss { st.toy_ind_miss += 1; }
        };
        rec(&mut self.total);
        rec(self.by_stage.entry(stage).or_default());
    }

    pub fn observe_call(&mut self, stage: u8, pc: u64, return_pc: u64, target: u64) {
        self.rsb_top = (self.rsb_top + 1) & (RSB_SIZE - 1);
        self.rsb[self.rsb_top] = return_pc;
        self.ghr.push_target(pc, target);
        self.total.call_exec += 1;
        self.by_stage.entry(stage).or_default().call_exec += 1;
    }

    pub fn observe_ret(&mut self, stage: u8, target: u64) {
        let pred = self.rsb[self.rsb_top];
        self.rsb_top = self.rsb_top.wrapping_sub(1) & (RSB_SIZE - 1);
        let miss = pred != target;
        let rec = |st: &mut BranchStats| {
            st.ret_exec += 1;
            if miss { st.rsb_ret_miss += 1; }
        };
        rec(&mut self.total);
        rec(self.by_stage.entry(stage).or_default());
    }

    /// Pop the RSB when an external (non-.text) `ret` returns directly to the predicted `.text`
    /// return PC so calls into libc/PLT do not permanently desynchronize the `.text`-only RSB.
    #[inline]
    pub fn sync_rsb_on_ext_return(&mut self, target: u64) {
        if self.rsb[self.rsb_top] == target {
            self.rsb_top = self.rsb_top.wrapping_sub(1) & (RSB_SIZE - 1);
        }
    }

    pub fn observe_direct_jmp(&mut self, stage: u8, pc: u64, target: u64) {
        self.ghr.push_target(pc, target);
        self.total.direct_jmp_exec += 1;
        self.by_stage.entry(stage).or_default().direct_jmp_exec += 1;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tage_and_ittage_match_haswell_probe_archetypes() {
        let n = 50_000usize;
        // 1. Periodic-16 conditional: TAGE << 2%, toy ~31%
        let pat16 = [1, 0, 1, 1, 0, 1, 0, 0, 1, 1, 1, 0, 0, 1, 0, 0];
        let mut bp = BranchPredictor::new();
        for i in 0..n {
            bp.observe_cond(0, 0x424df, pat16[i % 16] != 0, false);
            bp.observe_cond(0, 0x424fa, true, true);
        }
        let tage_r = bp.total.tage_cond_miss as f64 / n as f64;
        let toy_r = bp.total.toy_cond_miss as f64 / n as f64;
        assert!(tage_r < 0.02, "TAGE should nail periodic16, got {tage_r:.4}");
        assert!(toy_r > 0.20, "Toy predictor should mispredict periodic16, got {toy_r:.4}");

        // 2. PRNG 50/50 conditional: both ~50%
        let mut bp2 = BranchPredictor::new();
        let mut s: u64 = 0x517c_c1b7_2722_0a95;
        for _ in 0..n {
            s ^= s << 13; s ^= s >> 7; s ^= s << 17;
            bp2.observe_cond(0, 0x424df, (s & 1) != 0, false);
        }
        let r2 = bp2.total.tage_cond_miss as f64 / n as f64;
        assert!((r2 - 0.5).abs() < 0.03, "PRNG50 should be ~0.50, got {r2:.4}");

        // 3. Indirect FSM-16: ITTAGE < 2%, toy BTB = 100%!
        let fsm16 = [0u64, 1, 2, 1, 3, 1, 4, 5, 0, 1, 6, 1, 7, 1, 2, 5];
        let mut bp3 = BranchPredictor::new();
        for i in 0..n {
            let t = 0x42550 + fsm16[i % 16] * 6;
            bp3.observe_indirect(0, 0x4251e, t);
            bp3.observe_cond(0, 0x42585, true, true);
        }
        let it_r = bp3.total.ittage_ind_miss as f64 / n as f64;
        let bt_r = bp3.total.toy_ind_miss as f64 / n as f64;
        assert!(it_r < 0.02, "ITTAGE should nail ind_fsm16, got {it_r:.4}");
        assert!(bt_r > 0.98, "Toy BTB should miss ~100% on ind_fsm16, got {bt_r:.4}");

        // 4. Indirect PRNG-8: both ~87.5%
        let mut bp4 = BranchPredictor::new();
        let mut s4: u64 = 0x9e37_79b9_7f4a_7c15;
        for _ in 0..n {
            s4 ^= s4 << 13; s4 ^= s4 >> 7; s4 ^= s4 << 17;
            bp4.observe_indirect(0, 0x4251e, 0x42550 + (s4 & 7) * 6);
        }
        let it_r4 = bp4.total.ittage_ind_miss as f64 / n as f64;
        assert!((it_r4 - 0.875).abs() < 0.03, "ind_prng8 should be ~0.875, got {it_r4:.4}");

        // 5. Variable periodic short loops: TAGE+Loop < 2%, toy > 100%!
        let lens = [4, 7, 3, 9, 5, 11, 2, 7];
        let mut bp5 = BranchPredictor::new();
        for i in 0..10_000 {
            let k = lens[i % lens.len()];
            for j in 0..k {
                bp5.observe_cond(0, 0x42610, j + 1 < k, true);
            }
            bp5.observe_cond(0, 0x42620, true, true);
        }
        let r5 = bp5.total.tage_cond_miss as f64 / 10_000.0;
        let toy5 = bp5.total.toy_cond_miss as f64 / 10_000.0;
        assert!(r5 < 0.05, "TAGE+Loop should nail periodic short loops, got {r5:.4}");
        assert!(toy5 > 0.90, "Toy should mispredict periodic short loops, got {toy5:.4}");
    }

    #[test]
    fn haswell_cbp_matches_probe_archetypes() {
        let n = 50_000usize;
        // Simulate exact probe_cond_loop x86 addresses (je at 0x5a1ff len 2 -> 0x5a20a,
        // jmp at 0x5a208 len 2 -> 0x5a211, jne at 0x5a21a len 2 -> 0x5a1f7)
        let run_pat = |pat: &[u8]| -> f64 {
            let mut bp = BranchPredictor::new();
            for &tk in pat {
                let taken = tk != 0;
                bp.observe_cond(0, 0x5a1ff, taken, false);
                if taken {
                    bp.observe_taken_phr(0x5a200, 0x5a20a);
                } else {
                    bp.observe_direct_jmp(0, 0x5a208, 0x5a211);
                    bp.observe_taken_phr(0x5a209, 0x5a211);
                }
                bp.observe_cond(0, 0x5a21a, true, true);
                bp.observe_taken_phr(0x5a21b, 0x5a1f7);
            }
            bp.total.hsw_cond_miss as f64 / pat.len() as f64
        };

        let pat16_base = [1u8, 0, 1, 1, 0, 1, 0, 0, 1, 1, 1, 0, 0, 1, 0, 0];
        let pat16: Vec<u8> = (0..n).map(|i| pat16_base[i % 16]).collect();
        let r16 = run_pat(&pat16);
        assert!(r16 < 0.05, "HaswellCbp should learn periodic16 via PHR, got {r16:.4}");

        let mut s: u64 = 0x517c_c1b7_2722_0a95;
        let mut next = || { s ^= s << 13; s ^= s >> 7; s ^= s << 17; s };
        let prng50: Vec<u8> = (0..n).map(|_| (next() & 1) as u8).collect();
        let r50 = run_pat(&prng50);
        assert!((r50 - 0.5).abs() < 0.05, "HaswellCbp PRNG50 should be ~0.50, got {r50:.4}");

        let mut s2: u64 = 0x517c_c1b7_2722_0a95;
        let mut next2 = || { s2 ^= s2 << 13; s2 ^= s2 >> 7; s2 ^= s2 << 17; s2 };
        let mut corr12 = vec![0u8; n];
        for i in 0..n {
            corr12[i] = if (i % 24) < 12 { (next2() & 1) as u8 } else { corr12[i - 12] };
        }
        let rc = run_pat(&corr12);
        assert!(rc < 0.48, "HaswellCbp should run cleanly on correlated12, got {rc:.4}");
    }
}
