# M1 Wave 1 · Prospectively Specified Development Controls (`C1`–`C5`)

**Status:** Peer-reviewed pre-registration protocol (incorporating all 7 pre-freeze blockers and consolidation upgrades from `peer_review_w0.md`), locked before collecting any study timings.

**Predecessor:** `0da98b4` (`research/cfar-v2-4`). All archived evidence at `0da98b4` and earlier remains byte-for-byte immutable. The frozen ±5% verdicts from splits A–D and AA1 confirmation stand.

## 1. Scope, Data Hygiene, and Compute Rules

- **Allowed development inputs:** Only the three already-opened AA1 sizing files (`disasters/plain`, `parcel/plain`, `sequence/plain`, exact SHA-256 matched to `row_fork/validation/manifest.json`). One additional already-opened file (`channel/plain`) is permitted *only* for pre-freeze harness plumbing verification and canary loop calibration; it never enters any control table.
- **Strictly excluded:** AA1 confirmation files (`co2-concentration`, `verse`, `ledgerlines`), all blind-corpus sources, and any refitting of CFAR v2.4–2.7 coefficients to splits A/B/C/D.
- **Host & software:** Cloud KVM VM (4 vCPUs, Intel Xeon @ 2.00 GHz, 1 thread/core exposed in guest topology, no `cpu.max` throttle, Linux x86-64, pinned `genson-core` commit `7b97888` built in disposable detached worktrees under `/tmp/cfar-target`). `setarch x86_64 -R` verified functional. No production merge, no edits to checked-in `genson-core`, and no hardware dispatch while the i9 queue is active.
- **Thread counts:** `P ∈ {1, 2, 3, 4}` where relevant. Including **`P = 3`** on a 4-vCPU VM explicitly separates 5-thread guest oversubscription (`P = 4`: 4 Rayon workers + 1 caller thread on 4 vCPUs) from intrinsic multi-thread scaling.
- **Telemetry boundary rule (strict):** OS telemetry (`/proc/stat` steal ticks, `/proc/self/schedstat`, and per-worker `getrusage(RUSAGE_THREAD)` / `sched_getcpu()` snapshots via existing setup/teardown `pool.broadcast`) is collected **strictly at pool boundaries—before warm-up call 0 and after the final call of each pool—NEVER inside the call loop**. Inside the call loop, bare timing records only `obs::process_cpu()` and `obs::now()`, matching AA1 `repeat.rs`.
- **Execution discipline:** Serial execution under an exclusive flock mutex (`/tmp/cfar-m1.lock`), `OPENBLAS_NUM_THREADS=1`, randomized process order within balanced epochs, zero outlier trimming, zero adaptive stopping, and immutable raw compressed archives committed before analysis.

## 2. Four Disposable Harness Builds (Pinned `7b97888`)

Consolidating into four disposable binaries built in temporary detached worktrees of `7b97888` eliminates binary-layout confounding across traced toggles while preserving an unpatched bare golden binary:

1. **`m1_bare`** — Completely unpatched `genson-core` (`MiMalloc`), zero library clock hooks. Supports fresh, warm (single-buffer or dual-buffer), canary-solo, canary-interleaved, direct-1T (canary only or paired with `m1_sync_bare`), `sched_setaffinity` pinning (applied inside `build_scoped`'s thread closure before `thread.run()`, indexed into `sorted(sched_getaffinity(0))`, verified via `sched_getcpu()` in setup `pool.broadcast`), inter-call main-thread busy-spin (`0` or `500 µs`), and pre-call `pool.broadcast(|_| ())` wake barrier.
2. **`m1_sync_bare`** — Uninstrumented bare twin with a single-lever edit replacing fire-and-forget `rayon::spawn(move || drop(builder))` (`schema.rs:825`) with synchronous `drop(builder)`. Used for C1 `direct_1t` (avoiding 1T injector-queue pileup of unfreed `SchemaBuilder`s) and C2a bare verification.
3. **`m1_sysalloc`** — Single-lever modification on `m1_bare` replacing `#[global_allocator] MiMalloc` with `std::alloc::System` (glibc malloc), used in C3a.
4. **`m1_traced`** — Unified diagnostic binary carrying three runtime atomic toggles:
   - `CAPTURE ∈ {0, 1, 2}`: `0` = off; `1` = vDSO `Instant::now()` + vDSO `sched_getcpu()` + TLS `LOG` push; `2` = mode `1` plus kernel syscall `CLOCK_THREAD_CPUTIME_ID`. Thus `1 − 0` isolates vDSO + TLS logging and `2 − 1` isolates strictly the `CLOCK_THREAD_CPUTIME_ID` kernel syscall. TLS `LOG` pages are **explicitly pre-faulted** (filled to full call-sequence capacity then `clear()`ed) in setup `pool.broadcast` before warm-up call 0.
   - `SYNC_DROP ∈ {0, 1}`: `0` = original `rayon::spawn(move || drop(builder))`; `1` = synchronous `drop(builder)`.
   - `DROP_MODE ∈ {0, 1, 2}`: `0` = original serial `drop(blocks)` on install worker; `1` (`local_bcast`) = after `merge`, `pool.broadcast` where each worker `w` drops the `RowStates` blocks it allocated; `2` (`remote_bcast`) = identical `pool.broadcast` where worker `w` drops blocks allocated by `(w + 1) % P`. Pairing `DROP_MODE = 1` vs `2` in balanced quartets within one pool holds the barrier 100% identical and cleanly isolates pure `mi_free_block_mt` cross-thread deallocation cost.

Every binary verifies output schema hash equality against `manifest.json` (and exact deterministic checksum for the zero-alloc canary) on every call including warm-ups.

## 3. Pre-Freeze Canary Calibration Formula (No Sizing Peek)

The zero-alloc deterministic `scan` kernel (`dispersion/scan.rs`, `#[inline(never)]`, `black_box`) runs `4 * P` equal tasks per call. Its per-task iteration count `n_scan(src, P)` is locked before freezing solely from **plumbing file `channel/plain`**:
- Measure 1T `channel/plain` median wall `t_chan` (`ns/byte = t_chan / 175_218`) and 1T `scan(2048)` median `ns/scan` using `m1_bare` on `channel/plain` alone.
- Compute `total_scans(src) = round(manifest_bytes(src) * (ns/byte)_chan / (ns/scan))`, and `n_scan(src, P) = max(32, round(total_scans(src) / (4 * P)))`.
- Freeze the resulting integer table in `freeze_m1.json` before touching `disasters`, `parcel`, or `sequence`.

## 4. Control Battery (`C1`–`C5`)

### C1 — Zero-Alloc Canary (Solo & Interleaved), Direct-1T vs `pool.install`, and 3-Pool Nested Telemetry
- **Purpose:** Separates exogenous process/host state (E+F) from `genson-core` mechanisms (A+B+C), directly tests canary invariance under interleaving, isolates 1T `pool.install` handoff without `rayon::spawn` queue pileup, and establishes baseline variance on this 4-vCPU Xeon VM (`P ∈ {1, 2, 3, 4}`).
- **C1a (Bare Interleaved Canary + 3-Pool Nested):** `{disasters, parcel, sequence} × P ∈ {1, 2, 3, 4}`, `n = 16` fresh processes per cell (4 epochs of 4), **3 sequential `build_scoped` pools per process**, `4` warm-up + `16` retained calls/arm interleaved in balanced ABBA/BAAB quartets (`genson` vs `canary`) using `m1_bare`. Pre-registered **predecessor-stratified analysis** (`C after G` vs `C after C`, `G after C` vs `G after G`) diagnoses asymmetric park/wake carryover.
- **C1s (Bare Solo-Canary Reference):** `{disasters, parcel, sequence} × P ∈ {1, 2, 3, 4}`, `n = 8` fresh processes per cell × 1 pool × `4` warm-up + `16` retained calls (canary only, zero `genson` in the process) using `m1_bare`. Measures uncontaminated canary CV/SD and tests canary invariance (`canary_interleaved` vs `canary_solo`).
- **C1d (Direct-1T vs Per-Call `pool.install`):** `{disasters, parcel, sequence}` at `P = 1`, `n = 16` fresh processes per arm (`k = 16` retained calls), comparing:
  - `m1_sync_bare` per-call `pool.install` vs `m1_sync_bare` single outer `pool.install` (`direct_1t`, eliminating 1T `rayon::spawn` injector pileup!), AND
  - zero-alloc canary per-call `pool.install` vs `direct_1t` (zero `drop(result)` and zero `rayon::spawn` — 100% pure `pool.install` handoff!).
- **C1b (Traced Clocks + Pool-Boundary OS Telemetry):** `{disasters, parcel, sequence} × P ∈ {1, 2, 3, 4}`, `n = 8` fresh processes per cell × 3 sequential pools × `4` warm-up + `8` retained calls/arm using `m1_traced` (`CAPTURE = 2`), capturing all 13 disjoint intervals, task wall/CPU, per-task start/end `sched_getcpu()`, and pool-boundary `RUSAGE_THREAD`, `/proc/self/schedstat`, and `/proc/stat` steal.

### C2 — Worker Readiness & Unjoined Async Teardown (`C2a` + `C2b`)
- **C2a (Paired Within-Pool Sync vs Async Builder Drop):** `{disasters, parcel, sequence} × P ∈ {1, 2, 3, 4}`, `n = 12` fresh processes per cell using `m1_traced` (`CAPTURE = 2`), interleaving `SYNC_DROP = 0` vs `SYNC_DROP = 1` in balanced ABBA/BAAB quartets (`4` warm-up + `12` retained calls/arm within the same process/pool, eliminating binary-layout and process noise), PLUS `n = 12` bare verification processes per arm (`m1_bare` vs `m1_sync_bare`, `P ∈ {1, 4}`, `k = 16`).
- **C2b (2×2 Readiness Clamp — Busy-Spin Gap × Pre-Wake Barrier):** `{disasters, parcel, sequence} × P ∈ {2, 3, 4}`, `n = 16` bare (`m1_bare`, `k = 16` retained calls/condition) + `n = 8` traced (`m1_traced`, `CAPTURE = 2`, `k = 8` retained calls/condition). Within each process/pool, balanced 4×4 Latin-square blocks cross:
  - Inter-call main-thread **busy-spin** (`0 µs` vs `500 µs`, keeping main hot on its vCPU while workers park)
  - Pre-call wake barrier (`off` vs `on`: `pool.broadcast(|_| ())` immediately before `start = now()`)
  - **4 transition warm-up calls discarded at the start of every Latin-square block** (16 warm-ups + 64 retained = 80 calls/process bare; 16 + 32 = 48 calls/process traced).

### C3 — Allocator State & Dual-Buffer Warm Alias (`C3a` + `C3b` + `C3c`)
- **C3a (Allocator & Immediate Purge Policy):** `{parcel, sequence} × P ∈ {1, 2, 4}`, `n = 16` processes × **3 sequential pools** × `k = 16` retained calls, randomized across:
  1. `mimalloc` (`MIMALLOC_PURGE_DELAY=-1`, AA1 setting)
  2. `mimalloc` (`MIMALLOC_PURGE_DELAY=0`, immediate purge — forces OS reclamation even on short 50–150 ms runs, verified via `minflt` delta)
  3. `std::alloc::System` (`m1_sysalloc`, glibc malloc)
- **C3b (Matched-Barrier Cross-Thread Drop Isolation):** `{parcel, sequence} × P ∈ {2, 4}`, `n = 12` fresh processes per cell using `m1_traced` (`CAPTURE = 2`), interleaving balanced quartets of **`DROP_MODE = 1` (`local_bcast`) vs `DROP_MODE = 2` (`remote_bcast`)** (`4` warm-up + `12` retained calls/arm) within the same pool, plus `DROP_MODE = 0` reference calls. Holds the broadcast barrier 100% identical to isolate pure `mi_free_block_mt` cost in `gap_m_ws`.
- **C3c (Single-Buffer vs Fixed-Slot Dual-Buffer Warm A/A & Finite-`k` Check):** `{disasters, parcel, sequence} × P ∈ {1, 2, 4}`, `n = 16` processes × 3 sequential pools × `k = 16` retained calls/arm (bare `m1_bare`), comparing `single_buf` (both A and B point to `&inputs[0]`) vs `dual_buf_fixed` (two byte-identical copies with **fixed buffer-to-label slot across all 3 pools of a process**). Report nested ANOVA at both `k = 8` prefix and full `k = 16`, plus quartet-bootstrap finite-`k` share.

### C4 — Static Placement, vCPU Pinning, ASLR, and Temporal Autocorrelation (`C4a` + `C4b`)
- **C4a (Deterministic `sched_setaffinity` Pinning):** `{parcel, sequence}`, `n = 12` processes × 3 sequential pools × `k = 16` retained calls (`m1_bare`, pins applied to `sorted(sched_getaffinity(0))` inside `build_scoped` before `thread.run()`):
  - `1T`: `unpinned` vs `pin_same` (main + w0 on CPU[0]) vs `pin_split` (main CPU[0], w0 CPU[1]).
  - `2T`: `unpinned` vs `pin_distinct` (main CPU[0], w0 CPU[1], w1 CPU[2]) vs **`pin_collide`** (main CPU[0], w0+w1 both on CPU[1] — explicitly interpreted as a positive control for **guest vCPU oversubscription / CFS preemption**, NOT EPYC host-SMT lockstep).
  - `3T`: `unpinned` vs `pin_distinct` (main CPU[0], w0..w2 on CPU[1..3] — zero oversubscription on 4 vCPUs).
  - `4T`: `unpinned` vs `pin_4t_share_main` (main + w0 on CPU[0], w1..w3 on CPU[1..3] — directly tests the 5-thread / 4-vCPU boundary).
- **C4b (ASLR-Off vs ASLR-On + `k = 32` + Arm-Level Temporal ACF):** `{parcel, sequence} × P ∈ {1, 2, 4}`, `n = 24` fresh processes per arm (`k = 32` retained calls/process, bare `m1_bare`), alternating randomized `ASLR_on` vs `ASLR_off` (`setarch x86_64 -R`). Reports between-process `log_sd`, `k = 8 / 16 / 32` shrinkage, arm-level lag-1/lag-2/lag-5 chronological ACF, and correlation with `/proc/stat` steal deltas.

### C5 — Same-Process Observer & Clock Perturbation
- **Design:** `{disasters, parcel, sequence} × P ∈ {1, 2, 4}`, `n = 16` processes (`m1_traced`, pre-faulted TLS `LOG`, interleaved balanced triplets of `CAPTURE = 0, 1, 2`, `4` warm-up + `12` retained calls/mode within each pool) plus `n = 16` epoch-interleaved `m1_bare` processes (`k = 12` retained calls).
- **Metrics:** Within-pool paired `CAPTURE 1 − 0` (vDSO monotonic + `sched_getcpu` + TLS logging), paired `CAPTURE 2 − 1` (pure `CLOCK_THREAD_CPUTIME_ID` kernel syscall overhead), and fresh `m1_traced(CAPTURE=0) − m1_bare` (binary-layout displacement).

## 5. Reporting & Checkpoint Rules

- Every analysis reports robust summaries (`p10`, `p50`, `p90`, IQR, MAD, log-scale nested ANOVA, quartet-bootstrap finite-`k` subtraction) alongside raw linear `cov/var` (flagging spike sensitivity).
- Every mechanistic account (A–F) receives an explicit **Supported / Secondary / Falsified** verdict on this Xeon VM contrasted with the archived EPYC forensics.
- Every rejected hypothesis or failed variance-reduction lever is explicitly recorded and checkpointed remotely before Wave 2 (`C6` + richer performance interface).
