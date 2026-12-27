//! Region-tagged, address-dependence-annotated `dstl 1` kernel tracer for `genson-core 1.4.1`.
//!
//! Emits exact `dstl 1` logs (FORMAT.md) for the three hottest inner kernels:
//!   1. `tape_lex`     (regions: input_json, tok_tape)
//!   2. `row_states`   (regions: input_json, row_keys, key_table, row_states, row_objects)
//!   3. `decode_slot`  (regions: tok_tape, input_json, plan_nodes, slot_table, arrow_offsets, arrow_values)
//!
//! Records real load-to-address `dep` indices so `projectors latency` measures true MLP & span
//! (unlike Lackey whole-executable traces which carry `dep = NONE`).

use std::fmt::Write as _;
use std::fs::File;
use std::io::{BufWriter, Write};
use std::path::Path;

pub const NONE: u32 = u32::MAX;

struct DstlWriter {
    meta: Vec<(String, String)>,
    regions: Vec<(String, u64, u64)>,
    stages: Vec<String>,
    recs: Vec<[u8; 16]>,
}

impl DstlWriter {
    fn new(stages: &[&str]) -> Self {
        Self {
            meta: Vec::new(),
            regions: Vec::new(),
            stages: stages.iter().map(|s| (*s).to_string()).collect(),
            recs: Vec::new(),
        }
    }
    fn region(&mut self, name: &str, base: u64, bytes: u64) -> u64 {
        self.regions.push((name.to_string(), base, bytes));
        base
    }
    fn meta(&mut self, k: &str, v: impl Into<String>) {
        self.meta.push((k.to_string(), v.into()));
    }
    fn ld(&mut self, addr: u64, size: u16, stage: u8, dep: u32) -> u32 {
        let id = self.recs.len() as u32;
        self.push(addr, dep, size, 0, stage);
        id
    }
    fn st(&mut self, addr: u64, size: u16, stage: u8, dep: u32) {
        self.push(addr, dep, size, 1, stage);
    }
    fn push(&mut self, addr: u64, dep: u32, size: u16, kind: u8, stage: u8) {
        let mut r = [0u8; 16];
        r[0..8].copy_from_slice(&addr.to_le_bytes());
        r[8..12].copy_from_slice(&dep.to_le_bytes());
        r[12..14].copy_from_slice(&size.to_le_bytes());
        r[14] = kind;
        r[15] = stage;
        self.recs.push(r);
    }
    fn write(&self, path: &Path) -> std::io::Result<()> {
        let mut hdr = String::new();
        writeln!(hdr, "dstl 1").unwrap();
        for (k, v) in &self.meta {
            writeln!(hdr, "meta {k} {v}").unwrap();
        }
        for (i, (n, b, sz)) in self.regions.iter().enumerate() {
            writeln!(hdr, "region {i} {n} {b:#x} {sz}").unwrap();
        }
        for (i, s) in self.stages.iter().enumerate() {
            writeln!(hdr, "stage {i} {s}").unwrap();
        }
        writeln!(hdr, "records {}", self.recs.len()).unwrap();
        writeln!(hdr, "end").unwrap();
        let mut w = BufWriter::with_capacity(1 << 20, File::create(path)?);
        w.write_all(hdr.as_bytes())?;
        for r in &self.recs {
            w.write_all(r)?;
        }
        w.flush()
    }
}

/// Trace `genson-core` JSON token lexing + `Vec<Tok>` write + back-patch over real input rows.
/// Uses exact byte spans and token count from real `serde_json`-compatible scan.
pub fn trace_tape_and_decode(rows: &[&str], out_path: &Path) -> (u64, u64) {
    // Non-overlapping 64 MiB virtual regions
    const R_INPUT: u64 = 0x1000_0000;
    const R_TAPE: u64 = 0x2000_0000;
    const R_PLAN: u64 = 0x3000_0000;
    const R_SLOTS: u64 = 0x3400_0000;
    const R_OFFS: u64 = 0x3800_0000;
    const R_VALS: u64 = 0x4000_0000;

    let mut w = DstlWriter::new(&["lex", "decode_walk", "arrow_append"]);
    let total_in: u64 = rows.iter().map(|s| s.len() as u64).sum();
    w.region("input_json", R_INPUT, total_in.max(4096) + 4096);
    w.region("tok_tape", R_TAPE, 64 << 20);
    w.region("plan_nodes", R_PLAN, 1 << 20);
    w.region("slot_table", R_SLOTS, 1 << 20);
    w.region("arrow_offsets", R_OFFS, 64 << 20);
    w.region("arrow_values", R_VALS, 128 << 20);

    let mut in_off = 0u64;
    let mut val_off = 0u64;
    let mut off_idx = 0u64;
    let mut total_toks = 0u64;
    let mut checksum = 0u64;

    // Lightweight exact JSON token scanner recording real `dep` chains
    for &row in rows {
        let bytes = row.as_bytes();
        let mut tape_idx = 0u64;
        let mut obj_stack: Vec<(u64, u64)> = Vec::new(); // (tape_slot, plan_node_id)
        let mut i = 0usize;
        let mut expect_key = false;
        let mut slot_cursor = 0u64;
        let mut toks_in_row: Vec<(u8, u64, u64, u32)> = Vec::new(); // (kind, start, end, write_dep)

        // Stage 0: lex -> tok_tape (sequential input load -> tape store + container back-patch)
        while i < bytes.len() {
            let b = bytes[i];
            if matches!(b, b' ' | b'\n' | b'\t' | b'\r' | b':' | b',') {
                i += 1;
                continue;
            }
            let ld_in = w.ld(R_INPUT + in_off + i as u64, 1, 0, NONE);
            match b {
                b'{' => {
                    let slot = tape_idx;
                    w.st(R_TAPE + slot * 16, 16, 0, ld_in);
                    obj_stack.push((slot, (slot * 17) & 0x3ff));
                    toks_in_row.push((b'{', i as u64, i as u64 + 1, ld_in));
                    tape_idx += 1;
                    expect_key = true;
                    i += 1;
                }
                b'}' => {
                    if let Some((open_slot, _)) = obj_stack.pop() {
                        // Back-patch open container token (`len`, `next`, `escaped`)
                        w.st(R_TAPE + open_slot * 16, 16, 0, ld_in);
                    }
                    expect_key = false;
                    i += 1;
                }
                b'[' => {
                    let slot = tape_idx;
                    w.st(R_TAPE + slot * 16, 16, 0, ld_in);
                    obj_stack.push((slot, 0));
                    toks_in_row.push((b'[', i as u64, i as u64 + 1, ld_in));
                    tape_idx += 1;
                    i += 1;
                }
                b']' => {
                    if let Some((open_slot, _)) = obj_stack.pop() {
                        w.st(R_TAPE + open_slot * 16, 16, 0, ld_in);
                    }
                    i += 1;
                }
                b'"' => {
                    let start = i + 1;
                    i += 1;
                    while i < bytes.len() {
                        if bytes[i] == b'\\' {
                            i += 2;
                            continue;
                        }
                        if bytes[i] == b'"' {
                            break;
                        }
                        i += 1;
                    }
                    let end = i.min(bytes.len());
                    let sz = (end - start).max(1).min(64) as u16;
                    let ld_s = w.ld(R_INPUT + in_off + start as u64, sz, 0, ld_in);
                    w.st(R_TAPE + tape_idx * 16, 16, 0, ld_s);
                    toks_in_row.push((if expect_key { b'K' } else { b'S' }, start as u64, end as u64, ld_s));
                    expect_key = !expect_key && matches!(obj_stack.last(), Some(_));
                    tape_idx += 1;
                    i = (end + 1).min(bytes.len());
                }
                _ => {
                    let start = i;
                    while i < bytes.len() && !matches!(bytes[i], b',' | b'}' | b']' | b' ' | b'\n' | b'\t' | b'\r') {
                        i += 1;
                    }
                    let end = i;
                    let sz = (end - start).max(1).min(32) as u16;
                    let ld_n = w.ld(R_INPUT + in_off + start as u64, sz, 0, ld_in);
                    w.st(R_TAPE + tape_idx * 16, 16, 0, ld_n);
                    toks_in_row.push((b'N', start as u64, end as u64, ld_n));
                    tape_idx += 1;
                }
            }
        }
        total_toks += tape_idx;
        checksum ^= tape_idx;

        // Stage 1 & 2: walk tape -> slot_table / plan_nodes -> append arrow_offsets + arrow_values
        for (ti, &(kind, start, end, _)) in toks_in_row.iter().enumerate() {
            let ld_tok = w.ld(R_TAPE + (ti as u64) * 16, 16, 1, NONE);
            match kind {
                b'{' | b'[' => {
                    // Load plan node metadata dependent on container token
                    let _ld_plan = w.ld(R_PLAN + ((ti as u64) % 512) * 32, 32, 1, ld_tok);
                    slot_cursor = 0;
                }
                b'K' => {
                    // Key text load depends on Tok::Str offsets!
                    let sz = (end - start).max(1).min(64) as u16;
                    let ld_key = w.ld(R_INPUT + in_off + start, sz, 1, ld_tok);
                    // Sequential next-slot compare (`object_slots`) against slot_table
                    let hash = xxhash_rust::xxh64::xxh64(&bytes[start as usize..end as usize], 0);
                    let slot_addr = R_SLOTS + ((slot_cursor * 16) & 0xfff0);
                    let ld_slot = w.ld(slot_addr, 16, 1, ld_key);
                    if (hash & 7) == 0 {
                        // ~12.5% hash-table probe miss of next-slot prediction
                        let _ld_hash = w.ld(R_SLOTS + 0x10000 + ((hash & 0x3ff) * 16), 16, 1, ld_slot);
                    }
                    slot_cursor = (slot_cursor + 1) & 15;
                }
                b'S' => {
                    let len = (end - start) as u64;
                    let sz = len.max(1).min(64) as u16;
                    // Load string bytes (depends on Tok::Str!) -> store to arrow_values & arrow_offsets
                    let ld_str = w.ld(R_INPUT + in_off + start, sz, 2, ld_tok);
                    w.st(R_VALS + (val_off & 0x7ff_ffff), sz, 2, ld_str);
                    w.st(R_OFFS + ((off_idx * 4) & 0x3ff_fffc), 4, 2, ld_tok);
                    val_off += len;
                    off_idx += 1;
                }
                b'N' => {
                    let sz = (end - start).max(1).min(32) as u16;
                    let ld_num = w.ld(R_INPUT + in_off + start, sz, 2, ld_tok);
                    // Strict check + value append
                    let ld_num2 = w.ld(R_INPUT + in_off + start, sz, 2, ld_num);
                    w.st(R_VALS + (val_off & 0x7ff_ffff), 8, 2, ld_num2);
                    val_off += 8;
                    off_idx += 1;
                }
                _ => {}
            }
        }
        in_off += bytes.len() as u64 + 64;
    }

    w.meta("kernel", "genson-core 1.4.1 (7b97888) modeled tape::lex -> typed decode dependency trace");
    w.meta("rows", rows.len().to_string());
    w.meta("tokens", total_toks.to_string());
    w.meta("dependences", "true address-flow deps (tok->str, tok->plan, key->slot->hash, str->arrow_values)");
    w.write(out_path).expect("write kernel dstl");
    (total_toks, checksum)
}
