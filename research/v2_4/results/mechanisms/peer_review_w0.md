# Wave 0 Independent Pre-Freeze Review Record

This record preserves the independent peer critique of Wave 0 (`forensics.py`, `forensics.json`, `accounts.md`) and the draft Wave 1 `C1`–`C5` protocol (`protocol.md`) conducted prior to building harnesses, freezing `freeze_m1.json`, or collecting any study timings.

## 1. Wave 0 Forensics Verification & Corrections Applied

- **Lockstep bimodality confirmed:** `0 / 1 / 2` slow-pair partition across all 12 4T reps in `dispersion/scans.json.gz` (`0` odd-worker states, pairwise diffs `0.08–1.62 µs`), with immediate acceleration back to solo speed when a sibling finishes first (rep 1). Kept physical attribution open between 2-way SMT contention and 2 guest vCPUs time-sliced on one physical core with unsubtracted steal (`2.14–2.35×` in `scan.rs` vs `1.49–1.63×` in `nested`).
- **Slot-flipping and finite-`k=8` audit confirmed:** Re-indexing warm contrasts by physical buffer (`buf1 − buf0`) did not restore positive warm process variance (`≤ 0` in 6/9 cells, `< 0.001` in 8/9 cells), falsifying a dominant process-static dual-buffer page-coloring offset on EPYC. Quartet-preserving bootstrap confirmed `k = 8` call noise accounts for 55.5%–118.4% (median 88.5%) of warm `ms_pool` and 38.5%–95.8% (median 60.6%) of fresh `ms_pool`; naive i.i.d. bootstrap was 1.4–2.4× larger than quartet-preserving bootstrap in warm, independently proving positive within-quartet call autocorrelation.
- **Fixes applied to `forensics.py` and `accounts.md`:**
  1. Matched `variance.py`'s `log(median(raw))` exactly in `fresh_k8_pool_noise` (replacing `median(log(raw))`), reproducing `components.json` identically.
  2. Emitted separate `two_other` and `three_other` concurrency buckets in `forensics.json`.
  3. Synchronized every figure in `accounts.md` verbatim to regenerated `forensics.json` (`6/9` vs `7/9`, `579` cross-source pairs, exact `p90` intervals, exact `parcel/2T` and `sequence/2T` percentages).

## 2. Seven Pre-Freeze Blockers Resolved in `protocol.md`

1. **C1 `direct_1t` `rayon::spawn` queue-pileup bug:** Running 40 calls inside one outer `pool.install` on a 1T pool would prevent the worker from draining `rayon::spawn(drop(builder))` between calls. Resolved by running `direct_1t` vs `per_call_1t` on `m1_sync_bare` and on the zero-alloc canary (zero `rayon::spawn`, zero `drop(result)`).
2. **C1 canary interleaving carryover:** `G` ends with serial `outside_rows` (parking workers) plus `rayon::spawn`, while `C` ends hot after its `4P` fork. Resolved by adding an uncontaminated **solo-canary arm (`C1s`, `n = 8`)** and pre-registering **predecessor-stratified analysis** (`C after G` vs `C after C`, `G after C` vs `G after G`).
3. **C3b `m1_localdrop` barrier confounder:** Adding `pool.broadcast` inside timing would inject a 40–150 µs barrier to measure a 5–20 µs drop, and dropping `result` on the worker would distort `post`. Resolved by keeping `pool.install` boundaries untouched and pairing matched-barrier runtime modes **`DROP_MODE = 1` (`local_bcast`) vs `DROP_MODE = 2` (`remote_bcast`, worker `w` drops `(w+1)%P`'s blocks)** in within-pool quartets alongside unmodified `DROP_MODE = 0`.
4. **Per-call `/proc` telemetry perturbation:** Reading `/proc/stat` or `/proc/self/schedstat` between calls would inject 30–100 µs of kernel I/O and park Rayon workers. Resolved by strictly enforcing **pool-boundary-only** OS telemetry (before warm-up call 0 and after the final call).
5. **C2b transition warm-ups and `thread::sleep` confounder:** `thread::sleep(500µs)` parks the main thread and suffers timer slack. Resolved by using **`500 µs` main-thread busy-spin** (`spin_loop()`) and discarding **4 transition warm-up calls** at the start of every Latin-square block.
6. **C4a `pin_collide` interpretation & `4T` arm:** Clarified that `pin_collide` (two workers on one guest vCPU) tests **guest vCPU oversubscription / CFS preemption**, not EPYC host-SMT lockstep. Added `4T` (`unpinned` vs `pin_4t_share_main`) to test the 5-thread/4-vCPU boundary, indexing into `sorted(sched_getaffinity(0))` inside `build_scoped` before `thread.run()`.
7. **C5 `CAPTURE` separation & TLS `LOG` pre-faulting:** Moved vDSO `sched_getcpu()` into `CAPTURE = 1` so `2 − 1` isolates purely the `CLOCK_THREAD_CPUTIME_ID` kernel syscall, and required explicit pre-faulting of TLS `LOG` pages in setup `pool.broadcast` before warm-ups.

## 3. Consolidation & Power Upgrades Applied

- Consolidated 7 disposable binaries to **4 binaries** (`m1_bare`, `m1_sync_bare`, `m1_sysalloc`, and unified `m1_traced` with runtime `CAPTURE`, `SYNC_DROP`, `DROP_MODE`), removing binary-layout confounding and enabling paired within-pool quartets in C2a and C3b.
- Replaced `MIMALLOC_PURGE_DELAY=10` with **`MIMALLOC_PURGE_DELAY=0`** (immediate purge) in C3a so OS reclamation is exercised on short runs.
- Trimmed `P = 3` from C3c (`384 → 288` processes) to fund C1s solo-canary and C4a `4T` pinning within the serial capture budget.
- Locked the C1 canary iteration calibration formula strictly to plumbing file `channel/plain` with zero peeking at sizing inputs.
