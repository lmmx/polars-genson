//! Streaming converter from Valgrind Lackey (`--tool=lackey --trace-mem=yes`) stdin/file
//! directly into `dstl 1` without materializing multi-GB text traces on disk.
//!
//! Stage markers are 1-byte/8-byte stores to known addresses exported by the throwaway
//! `distill_driver` binary (`STAGE_MARKS_ADDRS`).
//! Each marker encodes `(stage_id << 1) | enter_or_exit` via the distinct marker slot address
//! (`mark_base + stage_id * 8` for enter, or `mark_exit_addr` to return to `after`/`outside`).

use crate::branch_trace::{StaticBranchMap, StreamingBranchSim};
use crate::log::{Log, NONE};
use std::io::{self, BufRead, BufReader};
use std::path::Path;

pub struct Converted {
    pub log: Log,
    pub instructions: Vec<u64>,
    pub accesses: Vec<u64>,
    pub branch_json: Option<String>,
}

pub struct Marks {
    pub names: Vec<String>,
    pub enter_addrs: Vec<u64>,
    pub stage_exit_addr: u64,
    pub win_enter_addr: u64,
    pub win_exit_addr: u64,
}

/// Parse `NAME:0xADDR,...` marker table printed by `distill_driver --print-marks` or `DSTL_MARKS ...`.
pub fn parse_marks(spec: &str) -> Marks {
    let mut names = vec!["before".to_string(), "glue".to_string()];
    let mut enter_addrs = Vec::new();
    let mut stage_exit_addr = 0u64;
    let mut win_enter_addr = 0u64;
    let mut win_exit_addr = 0u64;
    for part in spec.split(',') {
        let part = part.trim();
        if part.is_empty() {
            continue;
        }
        let Some((k, v)) = part.split_once(':') else { continue };
        let Ok(a) = u64::from_str_radix(v.trim_start_matches("0x"), 16) else { continue };
        match k {
            "_stage_exit" => stage_exit_addr = a,
            "_win_enter" => win_enter_addr = a,
            "_win_exit" | "_exit" => win_exit_addr = a,
            _ => {
                names.push(k.to_string());
                enter_addrs.push(a);
            }
        }
    }
    names.push("after".to_string());
    Marks {
        names,
        enter_addrs,
        stage_exit_addr,
        win_enter_addr,
        win_exit_addr,
    }
}

/// Convert Lackey stream from `reader` (either stdin or a file).
/// Records only accesses inside the measured window (between `_win_enter` / first stage marker
/// and `_win_exit` marker) unless `include_outer` is true. Preserves inter-stage accesses under
/// the `"glue"` stage so instruction/miss totals match the unmodified Callgrind toggle window.
/// When `binary_path` is provided, also runs the hardware-faithful Haswell TAGE/Loop/ITTAGE/RSB
/// branch predictor in the exact same single pass.
pub fn convert_stream<R: BufRead>(
    reader: R,
    mark_spec: &str,
    kernel_meta: &str,
    include_outer: bool,
    binary_path: Option<&Path>,
) -> Converted {
    let mut marks = parse_marks(mark_spec);
    let stage_names = marks.names.clone();
    let stage_refs: Vec<&str> = stage_names.iter().map(String::as_str).collect();
    let glue_id = 1u8;
    let after_id = (stage_names.len() - 1) as u8;
    let mut log = Log::new(&stage_refs);
    let _all = log.region("address-space", 0, 1u64 << 62);

    let bmap = binary_path.map(StaticBranchMap::from_binary);
    let mut bsim = bmap.as_ref().map(StreamingBranchSim::new);
    if let (Some(sim), Some(&first_mark)) = (bsim.as_mut(), marks.enter_addrs.first()) {
        sim.set_slide_from_sym("STAGE_MARKS", first_mark);
    }

    let mut stage = 0u8;
    let mut in_window = include_outer;
    let mut live_marks_seen = false;
    let mut insns = vec![0u64; stage_names.len()];
    let mut accs = vec![0u64; stage_names.len()];
    let mut line = String::with_capacity(128);
    let mut reader = reader;

    loop {
        line.clear();
        if reader.read_line(&mut line).expect("read lackey line") == 0 {
            break;
        }
        // Handle live in-process PIE marker line emitted by `distill_driver --emit-marks`
        if let Some(spec) = line.trim().strip_prefix("DSTL_MARKS ") {
            let live = parse_marks(spec);
            if live.enter_addrs.len() == marks.enter_addrs.len() {
                marks.enter_addrs = live.enter_addrs;
                marks.stage_exit_addr = live.stage_exit_addr;
                marks.win_enter_addr = live.win_enter_addr;
                marks.win_exit_addr = live.win_exit_addr;
                live_marks_seen = true;
                if let (Some(sim), Some(&first_mark)) = (bsim.as_mut(), marks.enter_addrs.first()) {
                    sim.set_slide_from_sym("STAGE_MARKS", first_mark);
                }
            } else {
                eprintln!(
                    "[lackey] warning: DSTL_MARKS count mismatch (live={} init={})",
                    live.enter_addrs.len(),
                    marks.enter_addrs.len()
                );
            }
            continue;
        }
        let b = line.as_bytes();
        if b.len() < 4 {
            continue;
        }
        if b[0] == b'I' {
            if in_window {
                insns[usize::from(stage)] += 1;
                if let Some(sim) = bsim.as_mut() {
                    if let Some((a, s)) = line[2..].split_once(',') {
                        if let (Ok(pc), Ok(len)) = (
                            u64::from_str_radix(a.trim(), 16),
                            s.trim().parse::<u64>(),
                        ) {
                            sim.observe_insn(stage, pc, len);
                        }
                    }
                }
            } else if let Some(sim) = bsim.as_mut() {
                sim.reset_prev();
            }
            continue;
        }
        if b[0] != b' ' {
            continue;
        }
        let kind = b[1];
        let rest = &line[3..];
        let Some((a, s)) = rest.split_once(',') else { continue };
        let Ok(addr) = u64::from_str_radix(a.trim(), 16) else { continue };
        let Ok(size) = s.trim().parse::<usize>() else { continue };

        if kind == b'S' || kind == b'M' {
            if marks.win_exit_addr != 0 && addr == marks.win_exit_addr {
                stage = after_id;
                in_window = include_outer;
                continue;
            }
            if marks.win_enter_addr != 0 && addr == marks.win_enter_addr {
                stage = glue_id;
                in_window = true;
                continue;
            }
            if marks.stage_exit_addr != 0 && addr == marks.stage_exit_addr {
                if in_window {
                    stage = glue_id;
                }
                continue;
            }
            if let Some(pos) = marks.enter_addrs.iter().position(|&m| m == addr) {
                stage = (pos + 2) as u8;
                in_window = true;
                continue;
            }
        }
        if !in_window {
            continue;
        }
        match kind {
            b'L' => {
                log.ld(addr, size, stage, NONE);
                accs[usize::from(stage)] += 1;
            }
            b'S' => {
                log.st(addr, size, stage, NONE);
                accs[usize::from(stage)] += 1;
            }
            b'M' => {
                log.ld(addr, size, stage, NONE);
                log.st(addr, size, stage, NONE);
                accs[usize::from(stage)] += 2;
            }
            _ => {}
        }
    }

    let stage_insns_str: Vec<String> = stage_names
        .iter()
        .zip(insns.iter())
        .map(|(n, c)| format!("{n} {c}"))
        .collect();
    log.meta("kernel", kernel_meta);
    log.meta("live_marks", if live_marks_seen { "true" } else { "false" });
    log.meta("dependences", "none (whole-executable Lackey trace; see kernel_trace for dep-annotated hot kernels)");
    log.meta("instructions", stage_insns_str.join(" "));
    log.meta("total_instructions", insns.iter().sum::<u64>().to_string());
    let branch_json = bsim.map(|sim| sim.format_summary_json(&stage_names));
    if let Some(ref bj) = branch_json {
        log.meta("branch_sim", bj.clone());
    }
    Converted {
        log,
        instructions: insns,
        accesses: accs,
        branch_json,
    }
}

pub fn convert_from_stdin(
    mark_spec: &str,
    kernel_meta: &str,
    out_path: &Path,
    include_outer: bool,
    binary_path: Option<&Path>,
) {
    let stdin = io::stdin();
    let r = BufReader::with_capacity(1 << 20, stdin.lock());
    let conv = convert_stream(r, mark_spec, kernel_meta, include_outer, binary_path);
    conv.log.write(out_path).expect("write dstl 1");
    let tot_i: u64 = conv.instructions.iter().sum();
    let tot_a: u64 = conv.accesses.iter().sum();
    let live = conv.log.meta.iter().find(|(k, _)| k == "live_marks").map_or("false", |(_, v)| v.as_str());
    let branch_field = match conv.branch_json {
        Some(ref bj) => format!(",\"branch_sim\":{bj}"),
        None => String::new(),
    };
    println!(
        "{{\"out\":\"{}\",\"live_marks\":{live},\"total_insns\":{tot_i},\"total_accesses\":{tot_a},\"stage_insns\":{:?}{branch_field}}}",
        out_path.display(),
        conv.log.stages.iter().zip(conv.instructions.iter()).map(|(s, n)| format!("{s}={n}")).collect::<Vec<_>>(),
    );
}
