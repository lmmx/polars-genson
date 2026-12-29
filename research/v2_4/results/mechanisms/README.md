# CFAR v2.4 Mechanistic Performance Interface Investigation (`mechanisms/`)

Continuation of `research/cfar-v2-4` from `0da98b4`. All frozen $\pm 5\%$ verdicts (splits A–D and AA1 confirmation) stand untouched, zero coefficients were refit to failed reserves, and no blind corpus was consumed. All artifacts live exclusively under `research/v2_4/results/mechanisms/` and were captured on cloud VM compute (4-vCPU Intel Xeon KVM VM, `lscpu` revealing 2 physical cores behind 4 vCPUs).

## 1. Executive Summary

Between-process and between-pool variance on multi-threaded `genson-core` runs is **not** unexplained random noise, nor is it recoverable from static input bytes alone. Across archived EPYC forensics (`forensics.json`), prospectively pre-registered Wave 1 development controls (`C1`–`C5`, 2,520 processes), and a fresh synthetic 8-family adversarial Wave 2 dose-response battery (`C6`, 97 cells, zero refitting), we established three core conclusions:

1. **Primary mechanism of between-process / between-pool variance (Accounts F + E-host + B):**
   - On both EPYC (`nested.json.gz`, `dispersion/scans.json.gz`) and Xeon KVM (`C1a`), zero-alloc fixed-work `scan` canaries co-move tightly with `genson-core` (`r_proc = +0.588 to +0.983`, `VRF = 2.85×–28.84×` in 10/12 cells), exhibiting `1.45–2.15×` lockstep host-rate / hyperthread-sibling shifts and cross-process temporal waves (`lag-1 ACF = +0.387` EPYC, `+0.188` Xeon).
   - Worker readiness (`C2b`: `+51.5–53.0%` on `disasters` when workers park at `500 µs`), `pool.install` futex handoff (`C1d`: `-35.4%` on `disasters/1T`), async teardown (`C2a`: `SYNC_DROP=1` cuts `outside_rows` `-4.6% to -13.9%` on all 9 $P \ge 2$ cells), and a zero-copy mimalloc heap-working-set purge cliff (`C3a` + `P6`: `335 KB` heap threshold $\to$ `+22.6–24.8%` on `sequence`) are real, manipulable Layer 2 levers.
   - Single-process wall time at $P \ge 2$ cannot recover unobservable host/HT state; guest pinning and ASLR-off fail to collapse $P \ge 2$ variance (`C4`), whereas paired warm contracts (`C3c`, `k = 16`, `var_proc ≈ 0`) achieve `sd = 0.020–0.087` at `1T/2T` (`0.025–0.055` at `1T`; `0.027–0.074` `dual_buf_fixed`) and `0.037–0.100` at `4T` (`0.037–0.090` `dual_buf_fixed`).

2. **Two-Layer + Nuisance-Dominance Interface (`I1`) strongly outperforms flat and ablated interfaces prospectively (`C6`, `n = 89` in-support cells):**
   - **Layer 1 (`work_inventory.py` + `m2_calibrate.py`):** Deterministic static simulation of pinned `7b97888` `interned.rs`/`tape.rs` pricing exact work classes (ASCII whitespace vs plain/escaped string values, allocating escaped keys, positional-cache misses, `WIDE=16` `position_maps`, per-block `obj_new`, serial `gap_r_m` dedup, `distinct_merged` merge/DAG, local + cross-thread `drop(blocks)`), calibrated strictly via standalone orthogonal micro-probes (`P1`–`P6`) with an explicit `OUT_OF_SUPPORT` guard for nested arrays/objects.
   - **Layer 2 (`m2_interfaces.py`):** HT-aware greedy list-scheduling makespan (`_ht_makespan_ns`) + explicit runtime state (`parked`, `sync_drop`, `direct_1t`, heap-cliff `purge_policy`) + admissible host box $\Theta_{\text{host}}$ + Wave 1 empirical contract noise floors (`warm` vs `fresh`) with exact Student-$t$ 95% intervals and a deterministic 6-way verdict (`OUT_OF_SUPPORT`, `REGIME_DEPENDENT`, `GO`, `STOP`, `TIE`, `UNRESOLVABLE_AT_N`).
   - **Prospective `C6` Scoreboard (95% Winkler Interval Score, lower is better; sealed at `57a5e4e` before capture `713f745`):**

| Interface | Mean Winkler | Median Winkler | MAE (log-pp) | 95% Cov | Exact Verdict | Recall | Wrong Sign | Unres Overconf |
| :--- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| `I0_naive` (flat bytes + $\pm 2.5\%$) | `1470.4` | `783.2` | `38.91` | `19.1%` | `22.5%` | `26.1%` | `6` | `15` |
| `I0_floor` (flat bytes + Wave 1 floor) | `1404.5` | `675.3` | `38.91` | `24.7%` | `29.2%` | `26.1%` | `6` | `15` |
| `I2` (ablated Layer 1 only + floor) | `375.7` | `56.7` | `14.91` | `49.4%` | `61.8%` | `73.9%` | `6` | `8` |
| **`I1` (full two-layer + $\Theta_{\text{host}}$)** | **`73.5`** | **`18.2`** | **`6.42`** | **`75.3%`** | **`73.0%`** | **`82.6%`** | **`1`** | **`4`** |

   - `I1` beats or ties every competing interface in **8 of 8 adversarial families**, improving mean Winkler score **$20.0\times$ vs `I0_naive`**, **$19.1\times$ vs strong honesty baseline `I0_floor`**, and **$5.1\times$ vs ablated Layer 1 `I2`**. On `F8b` nested lists, `I1` cleanly abstained (`OUT_OF_SUPPORT`, 3/3) while unguarded `I2` erred by `91–101 pp` (`Winkler 2,874–3,236`). On `F7b` (`MIMALLOC_PURGE_DELAY=-1` vs `0`), `I1` flagged `REGIME_DEPENDENT` when policy was unspecified and captured the empirical purge jump (`+35.6–36.6 pp` at `1T/2T` warm with `+1.0–3.8%` carryover, `+34.9 pp` carryover-free in separate `2T` processes `+7.5% -> +42.4%`, and `+22.3 pp` at `4T`).

3. **Explicitly Rejected Approaches & Unfitted Residuals (Preserved Unfiltered):**
   - **Rejected `I3` (universal canary-normalized fresh estimand `(B/C_B)/(A/C_A)`):** Failed **5/5** solo-canary invariance audits (e.g., high-churn `F5a_d512` slowed the interleaved canary by `+12.7%` at 2T and `+19.7%` at 4T relative to Arm A; short `F2/4T` slowed `+35–44%` vs solo), scoring **worse than `I1`** on the 18-cell `canary_fresh` subset (`Winkler 135.9` vs `81.6`, including a severe true-null false-positive blow-up on `F1_short_4T_cfresh` at `i3_obs = +20.25% STOP`, `W = 652.5`; `Exact 44.4%` vs `72.2%`).
   - **Six Wave 1 rejections (`wave1_findings.md`):** universal naive interleaved canary; guest CPU pinning / ASLR-off for single-process wall repeatability; abandoned-segment / dual-buffer coloring; in-call `pool.broadcast` local drop (`+11.0%` barrier overhead); mixing `CLOCK_THREAD_CPUTIME_ID` (`+24–36 µs`/call) or cross-binary runs (`~5–7%` 1T layout shifts) with bare endpoints; universal pre-wake at oversubscribed $P = 4$ (backfires `+6.2%` on `parcel/4T`).
   - **Unfitted Wave 2 sub-model residuals (`wave2_findings.md`):** linear `row_parse`/`key_member` interpolation between 4 and 15 keys folded quadratic `linear_probes` into `key_member` and undercharged $k = 1$ rows in `F7b_neg1` (explaining `I1`'s lone wrong-sign cell); `4T` 16-block splitting shrank mimalloc purge faults faster than $1/\sqrt{\text{ht\_eff}}$; contiguous heavy rows in `F6_skew_hi` gained L1 locality (`-4.3%` even at 1T) reducing 4T skew penalty from predicted `+58.3%` to observed `+27.0%`. All remain documented without refitting `C6`.

## 2. Reproducible File Index & Verification

- **Wave 0 (Archived EPYC Forensics & Pre-Registration):** `forensics.py`, `forensics.json`, `accounts.md`, `protocol.md`, `peer_review_w0.md`
- **Wave 1 (`C1`–`C5` Controls, 2,520 Processes):** `m1_obs.rs`, `m1_driver.rs`, `build_m1.py`, `m1_design.py`, `m1_capture.py`, `m1_analyze.py`, `test_m1.py`, `records/freeze_m1.json`, `records/c1..c5.json.gz`, `records/m1_summary.json`, `wave1_findings.md`, `peer_review_w1.md`
- **Wave 2 (Two-Layer Interface & `C6` Adversarial Battery, 97 Cells):** `work_inventory.py`, `m2_calibrate.py`, `m2_interfaces.py`, `m2_pair_driver.rs`, `build_m2.py`, `m2_c6.py`, `test_m2.py`, `m2_protocol.md`, `peer_review_w2_prefreeze.md`, `records/m2_calibration.json`, `records/freeze_m2.json`, `records/c6_predictions.json`, `records/c6.json.gz`, `records/c6_scores.json`, `wave2_findings.md`
- **Independent Audit:** `audit.py`, `peer_audit_final.md`

Run full verification:
```bash
/home/antigravity/cfar-venv/bin/python -m unittest discover -s research/v2_4/results/mechanisms -p "test_m*.py" -v
/home/antigravity/cfar-venv/bin/python research/v2_4/results/mechanisms/audit.py
```
