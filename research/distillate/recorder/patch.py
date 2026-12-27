#!/usr/bin/env python3
"""Apply minimal, auditable CFAR distillate recorder hooks to a THROWAWAY worktree
of unmodified genson-core 1.4.1 (7b97888a734f96d6ccd568a9b6c2d59821e59be3).

NEVER modifies the main repository's genson-core/src/!
"""

from __future__ import annotations

import shutil
import subprocess
import sys
from pathlib import Path

BASE_COMMIT = "7b97888a734f96d6ccd568a9b6c2d59821e59be3"
REPO_ROOT = Path(__file__).resolve().parents[3]
RECORDER_DIR = Path(__file__).resolve().parent
WT = Path("/tmp/genson-cfar-wt")

DISTILL_HOOK_RS = r'''//! Throwaway recorder hooks injected by `research/distillate/recorder/patch.py`
//! into `/tmp/genson-cfar-wt` (7b97888). Never committed to shipped genson-core.

use std::fmt::Write as _;
use std::fs;
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::Instant;

pub const STAGE_NAMES: &[&str] = &[
    "rows",          // 0
    "merge",         // 1
    "write_schema",  // 2
    "rewrite",       // 3
    "materialise",   // 4
    "reorder",       // 5
    "avro",          // 6
    "normalise",     // 7
    "parquet_read",  // 8
    "extract",       // 9
    "decode",        // 10
    "conform",       // 11
    "drop",          // 12
];

pub const MARK_STAGE_EXIT_IDX: usize = 13;
pub const MARK_WIN_ENTER_IDX: usize = 14;
pub const MARK_WIN_EXIT_IDX: usize = 15;

/// Volatile marker slots written on stage/window entry/exit so Valgrind Lackey can tag
/// every memory access and instruction by stage without interfering with output.
#[no_mangle]
pub static STAGE_MARKS: [AtomicU64; 16] = [
    AtomicU64::new(0), AtomicU64::new(0), AtomicU64::new(0), AtomicU64::new(0),
    AtomicU64::new(0), AtomicU64::new(0), AtomicU64::new(0), AtomicU64::new(0),
    AtomicU64::new(0), AtomicU64::new(0), AtomicU64::new(0), AtomicU64::new(0),
    AtomicU64::new(0), AtomicU64::new(0), AtomicU64::new(0), AtomicU64::new(0),
];

pub fn marks_spec() -> String {
    let mut parts: Vec<String> = STAGE_NAMES
        .iter()
        .enumerate()
        .map(|(i, n)| format!("{n}:{:#x}", (&STAGE_MARKS[i] as *const AtomicU64) as usize))
        .collect();
    parts.push(format!("_stage_exit:{:#x}", (&STAGE_MARKS[MARK_STAGE_EXIT_IDX] as *const AtomicU64) as usize));
    parts.push(format!("_win_enter:{:#x}", (&STAGE_MARKS[MARK_WIN_ENTER_IDX] as *const AtomicU64) as usize));
    parts.push(format!("_win_exit:{:#x}", (&STAGE_MARKS[MARK_WIN_EXIT_IDX] as *const AtomicU64) as usize));
    parts.join(",")
}

pub fn stage_id(name: &str) -> u8 {
    STAGE_NAMES.iter().position(|&s| s == name).unwrap_or(0) as u8
}

#[derive(Clone, Copy)]
pub struct SchedEvent {
    pub stage: u8,
    pub kind: u8, // 0=enter, 1=exit, 2=task_start, 3=task_end, 4=barrier
    pub worker_id: u16,
    pub task_id: u32,
    pub start_ns: u64,
    pub end_ns: u64,
    pub work_bytes: u64,
}

static SCHED_ACTIVE: AtomicBool = AtomicBool::new(false);
static EPOCH: OnceLock<Instant> = OnceLock::new();
static START_NS: AtomicU64 = AtomicU64::new(0);
static EVENTS: Mutex<Vec<SchedEvent>> = Mutex::new(Vec::new());

pub fn start_sched() {
    let now = EPOCH.get_or_init(Instant::now).elapsed().as_nanos() as u64;
    START_NS.store(now, Ordering::Relaxed);
    EVENTS.lock().unwrap().clear();
    SCHED_ACTIVE.store(true, Ordering::Release);
}

#[inline(always)]
pub fn sched_active() -> bool {
    SCHED_ACTIVE.load(Ordering::Relaxed)
}

#[inline(always)]
pub fn now_ns() -> u64 {
    let ep = EPOCH.get_or_init(Instant::now);
    (ep.elapsed().as_nanos() as u64).saturating_sub(START_NS.load(Ordering::Relaxed))
}

#[inline(always)]
pub fn mark_win_enter() {
    STAGE_MARKS[MARK_WIN_ENTER_IDX].store(1, Ordering::Relaxed);
}

#[inline(always)]
pub fn mark_win_exit() {
    STAGE_MARKS[MARK_WIN_EXIT_IDX].store(1, Ordering::Relaxed);
}

#[inline(always)]
pub fn mark_enter(name: &str) {
    let id = stage_id(name);
    STAGE_MARKS[usize::from(id)].store(1, Ordering::Relaxed);
}

#[inline(always)]
pub fn mark_exit(_name: &str) {
    STAGE_MARKS[MARK_STAGE_EXIT_IDX].store(1, Ordering::Relaxed);
}

#[inline(always)]
pub fn record_stage_span(name: &str, start_ns: u64, end_ns: u64, work_bytes: u64) {
    if !sched_active() {
        return;
    }
    let id = stage_id(name);
    let wid = rayon::current_thread_index().unwrap_or(0) as u16;
    let mut evs = EVENTS.lock().unwrap();
    evs.push(SchedEvent { stage: id, kind: 0, worker_id: wid, task_id: 0, start_ns, end_ns, work_bytes });
}

#[inline(always)]
pub fn record_task(name: &str, task_id: u32, start_ns: u64, end_ns: u64, work_bytes: u64) {
    if !sched_active() {
        return;
    }
    let id = stage_id(name);
    let wid = rayon::current_thread_index().unwrap_or(0) as u16;
    let mut evs = EVENTS.lock().unwrap();
    evs.push(SchedEvent { stage: id, kind: 3, worker_id: wid, task_id, start_ns, end_ns, work_bytes });
}

pub fn stop_and_write_sched(path: &Path, threads: usize, meta: &[(&str, &str)]) {
    SCHED_ACTIVE.store(false, Ordering::Release);
    let evs = std::mem::take(&mut *EVENTS.lock().unwrap());
    let mut buf = Vec::with_capacity(256 + evs.len() * 32);
    let mut hdr = String::new();
    writeln!(hdr, "sched 1").unwrap();
    for (k, v) in meta {
        writeln!(hdr, "meta {k} {v}").unwrap();
    }
    for (i, s) in STAGE_NAMES.iter().enumerate() {
        writeln!(hdr, "stage {i} {s}").unwrap();
    }
    writeln!(hdr, "threads {threads}").unwrap();
    writeln!(hdr, "events {}", evs.len()).unwrap();
    writeln!(hdr, "end").unwrap();
    buf.extend_from_slice(hdr.as_bytes());
    for e in evs {
        buf.push(e.stage);
        buf.push(e.kind);
        buf.extend_from_slice(&e.worker_id.to_le_bytes());
        buf.extend_from_slice(&e.task_id.to_le_bytes());
        buf.extend_from_slice(&e.start_ns.to_le_bytes());
        buf.extend_from_slice(&e.end_ns.to_le_bytes());
        buf.extend_from_slice(&e.work_bytes.to_le_bytes());
    }
    fs::write(path, buf).expect("write sched 1");
}

pub fn write_alloc_log(
    path: &Path,
    records: &[(u64, u8, u8, u32, u64, u64, u64)],
    meta: &[(&str, String)],
) {
    let mut buf = Vec::with_capacity(256 + records.len() * 40);
    let mut hdr = String::new();
    writeln!(hdr, "alloc 1").unwrap();
    for (k, v) in meta {
        writeln!(hdr, "meta {k} {v}").unwrap();
    }
    for (i, s) in STAGE_NAMES.iter().enumerate() {
        writeln!(hdr, "stage {i} {s}").unwrap();
    }
    writeln!(hdr, "records {}", records.len()).unwrap();
    writeln!(hdr, "end").unwrap();
    buf.extend_from_slice(hdr.as_bytes());
    for &(id, sa, sf, cnt, ab, fb, pk) in records {
        buf.extend_from_slice(&id.to_le_bytes());
        buf.push(sa);
        buf.push(sf);
        buf.extend_from_slice(&0u16.to_le_bytes());
        buf.extend_from_slice(&cnt.to_le_bytes());
        buf.extend_from_slice(&ab.to_le_bytes());
        buf.extend_from_slice(&fb.to_le_bytes());
        buf.extend_from_slice(&pk.to_le_bytes());
    }
    fs::write(path, buf).expect("write alloc 1");
}
'''


def patch_file(path: Path, old: str, new: str, label: str) -> None:
    txt = path.read_text(encoding="utf-8")
    if new in txt:
        return
    if old not in txt:
        raise RuntimeError(f"Patch anchor not found ({label}) in {path}")
    path.write_text(txt.replace(old, new, 1), encoding="utf-8")


def main() -> None:
    if not WT.exists():
        subprocess.check_call(
            ["git", "worktree", "add", "--detach", str(WT), BASE_COMMIT],
            cwd=REPO_ROOT,
        )
    else:
        subprocess.check_call(["git", "-C", str(WT), "checkout", "--force", "--detach", BASE_COMMIT])
        subprocess.check_call(["git", "-C", str(WT), "clean", "-fd"])

    # 1. Write distill_hook.rs and expose from lib.rs
    (WT / "genson-core/src/distill_hook.rs").write_text(DISTILL_HOOK_RS, encoding="utf-8")
    patch_file(
        WT / "genson-core/src/lib.rs",
        "pub mod conform;",
        "#[doc(hidden)]\npub mod distill_hook;\n#[cfg(feature = \"parquet\")]\npub mod conform;",
        "lib.rs hook",
    )
    # Remove duplicate #[cfg(feature = "parquet")] line right before our replacement
    lib_p = WT / "genson-core/src/lib.rs"
    txt = lib_p.read_text(encoding="utf-8")
    lib_p.write_text(txt.replace("#[cfg(feature = \"parquet\")]\n#[doc(hidden)]\npub mod distill_hook;", "#[doc(hidden)]\npub mod distill_hook;"), encoding="utf-8")

    # 2. Patch phase.rs to emit stage markers and sched 1 stage spans
    patch_file(
        WT / "genson-core/src/phase.rs",
        """            pub(crate) fn $name<R>(f: impl FnOnce() -> R) -> R {
                #[cfg(feature = "alloc-stats")]
                let start = stats::enter();
                let result = f();
                #[cfg(feature = "alloc-stats")]
                stats::leave(stringify!($name), start);
                result
            }""",
        """            pub(crate) fn $name<R>(f: impl FnOnce() -> R) -> R {
                #[cfg(feature = "alloc-stats")]
                let start = stats::enter();
                let s_active = crate::distill_hook::sched_active();
                let t0 = if s_active { crate::distill_hook::now_ns() } else { 0 };
                crate::distill_hook::mark_enter(stringify!($name));
                let result = f();
                crate::distill_hook::mark_exit(stringify!($name));
                if s_active {
                    let t1 = crate::distill_hook::now_ns();
                    crate::distill_hook::record_stage_span(stringify!($name), t0, t1, 0);
                }
                #[cfg(feature = "alloc-stats")]
                stats::leave(stringify!($name), start);
                result
            }""",
        "phase.rs stages",
    )

    # 3. Also track freed_bytes in phase.rs alloc-stats for alloc 1 lifetime fidelity
    patch_file(
        WT / "genson-core/src/phase.rs",
        """    static ALLOCS: AtomicU64 = AtomicU64::new(0);
    static BYTES: AtomicU64 = AtomicU64::new(0);
    static LIVE: AtomicU64 = AtomicU64::new(0);
    static PEAK: AtomicU64 = AtomicU64::new(0);""",
        """    static ALLOCS: AtomicU64 = AtomicU64::new(0);
    static BYTES: AtomicU64 = AtomicU64::new(0);
    static FREED: AtomicU64 = AtomicU64::new(0);
    static LIVE: AtomicU64 = AtomicU64::new(0);
    static PEAK: AtomicU64 = AtomicU64::new(0);""",
        "phase.rs FREED static",
    )
    patch_file(
        WT / "genson-core/src/phase.rs",
        """        pub bytes: u64,
        pub peak_live: u64,""",
        """        pub bytes: u64,
        pub freed_bytes: u64,
        pub peak_live: u64,""",
        "phase.rs StageAllocs field",
    )
    patch_file(
        WT / "genson-core/src/phase.rs",
        """    pub(super) fn enter() -> (u64, u64) {
        PEAK.store(LIVE.load(Relaxed), Relaxed);
        (ALLOCS.load(Relaxed), BYTES.load(Relaxed))
    }

    pub(super) fn leave(stage: &'static str, (allocations, bytes): (u64, u64)) {
        STAGES.lock().unwrap().push(StageAllocs {
            stage,
            allocations: ALLOCS.load(Relaxed) - allocations,
            bytes: BYTES.load(Relaxed) - bytes,
            peak_live: PEAK.load(Relaxed),
        });
    }""",
        """    pub(super) fn enter() -> (u64, u64, u64) {
        PEAK.store(LIVE.load(Relaxed), Relaxed);
        (ALLOCS.load(Relaxed), BYTES.load(Relaxed), FREED.load(Relaxed))
    }

    pub(super) fn leave(stage: &'static str, (allocations, bytes, freed): (u64, u64, u64)) {
        STAGES.lock().unwrap().push(StageAllocs {
            stage,
            allocations: ALLOCS.load(Relaxed) - allocations,
            bytes: BYTES.load(Relaxed) - bytes,
            freed_bytes: FREED.load(Relaxed) - freed,
            peak_live: PEAK.load(Relaxed),
        });
    }""",
        "phase.rs enter/leave",
    )
    patch_file(
        WT / "genson-core/src/phase.rs",
        """        unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
            LIVE.fetch_sub(layout.size() as u64, Relaxed);
            unsafe { mimalloc::MiMalloc.dealloc(ptr, layout) }
        }""",
        """        unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
            FREED.fetch_add(layout.size() as u64, Relaxed);
            LIVE.fetch_sub(layout.size() as u64, Relaxed);
            unsafe { mimalloc::MiMalloc.dealloc(ptr, layout) }
        }""",
        "phase.rs dealloc FREED",
    )
    patch_file(
        WT / "genson-core/src/phase.rs",
        """        unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
            LIVE.fetch_sub(layout.size() as u64, Relaxed);""",
        """        unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
            FREED.fetch_add(layout.size() as u64, Relaxed);
            LIVE.fetch_sub(layout.size() as u64, Relaxed);""",
        "phase.rs realloc FREED",
    )
    patch_file(
        WT / "genson-core/src/phase.rs",
        """#[cfg(feature = "alloc-stats")]
pub use stats::{take_stats, Counting, StageAllocs};""",
        """#[cfg(feature = "alloc-stats")]
pub use stats::{take_stats, Counting, StageAllocs};

#[cfg(feature = "alloc-stats")]
pub fn record_stage<R>(stage: &'static str, f: impl FnOnce() -> R) -> R {
    let start = stats::enter();
    let res = f();
    stats::leave(stage, start);
    res
}""",
        "phase.rs record_stage",
    )

    # 4. Patch schema.rs to record per-chunk Rayon tasks in process_json_strings_interned
    patch_file(
        WT / "genson-core/src/schema.rs",
        """        json_strings
            .par_chunks(block_len)
            .map(|rows| {
                let mut states = RowStates::new();
                let rows = rows
                    .iter()
                    .map(|row| states.row(row.as_ref(), ndjson, config.wrap_root.as_deref()))
                    .collect::<Result<Vec<_>, _>>()
                    .ok()?;
                Some((states, rows))
            })""",
        """        json_strings
            .par_chunks(block_len)
            .enumerate()
            .map(|(tid, rows)| {
                let sa = crate::distill_hook::sched_active();
                let t0 = if sa { crate::distill_hook::now_ns() } else { 0 };
                let mut states = RowStates::new();
                let out = rows
                    .iter()
                    .map(|row| states.row(row.as_ref(), ndjson, config.wrap_root.as_deref()))
                    .collect::<Result<Vec<_>, _>>()
                    .ok()?;
                if sa {
                    let wb: u64 = rows.iter().map(|r| r.as_ref().len() as u64).sum();
                    crate::distill_hook::record_task("rows", tid as u32, t0, crate::distill_hook::now_ns(), wb);
                }
                Some((states, out))
            })""",
        "schema.rs interned task hook",
    )
    patch_file(
        WT / "genson-core/src/schema.rs",
        """        let mut forced: Vec<(Option<SchemaBuilder>, u64)> =
            distinct[new.clone()].par_iter().map(force).collect();""",
        """        let mut forced: Vec<(Option<SchemaBuilder>, u64)> = distinct[new.clone()]
            .par_iter()
            .enumerate()
            .map(|(ti, item)| {
                let sa = crate::distill_hook::sched_active();
                let t0 = if sa { crate::distill_hook::now_ns() } else { 0 };
                let res = force(item);
                if sa {
                    crate::distill_hook::record_task(
                        "merge",
                        (new.start + ti) as u32,
                        t0,
                        crate::distill_hook::now_ns(),
                        1,
                    );
                }
                res
            })
            .collect();""",
        "schema.rs merge_forced_rows task hook",
    )

    # 5. Patch parquet.rs to record per-range Rayon tasks in read_string_column_parts
    patch_file(
        WT / "genson-core/src/parquet.rs",
        """        Some(ranges) => ranges
            .into_par_iter()
            .map(|rows| read(Some(rows)))
            .collect(),""",
        """        Some(ranges) => ranges
            .into_par_iter()
            .enumerate()
            .map(|(tid, rows)| {
                let sa = crate::distill_hook::sched_active();
                let t0 = if sa { crate::distill_hook::now_ns() } else { 0 };
                let nr = (rows.end - rows.start) as u64;
                let res = read(Some(rows));
                if sa {
                    crate::distill_hook::record_task("parquet_read", tid as u32, t0, crate::distill_hook::now_ns(), nr);
                }
                res
            })
            .collect(),""",
        "parquet.rs task hook",
    )

    # 6. Copy distill_driver.rs and kernel_trace.rs into throwaway worktree examples/
    shutil.copy2(RECORDER_DIR / "distill_driver.rs", WT / "genson-core/examples/distill_driver.rs")
    shutil.copy2(RECORDER_DIR / "kernel_trace.rs", WT / "genson-core/examples/kernel_trace.rs")
    print(f"Patched throwaway worktree {WT} at {BASE_COMMIT}")


if __name__ == "__main__":
    main()
