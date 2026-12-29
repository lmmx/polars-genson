# Wave 2 (M2) Prospective Evaluation Findings, Ablations & Rejected Interfaces

All numbers below are strictly prospective: `records/m2_calibration.json`, `records/freeze_m2.json`, and `records/c6_predictions.json` were sealed and pushed at commit `57a5e4e` **before** a single `C6` timing ran; immutable raw `records/c6.json.gz` (97 cells, 133.1 s serial under `/tmp/cfar-m1.lock`) was committed and pushed at `713f745` **before** locked `m2_c6.py score` produced `records/c6_scores.json`. Zero parameters were refit to `C6`, splits A–D, or AA1 confirmation.

## 1. Headline Prospective Scoreboard (`n = 89` In-Support Cells)

Primary metric: strictly proper 95% Winkler Interval Score on $y = 100 \ln(T_B / T_A)$ (lower is better; width plus $40\times$ out-of-interval distance).

| Interface | Description | Mean Winkler | Median Winkler | MAE (log-pp) | RMSE (log-pp) | 95% Cov | Exact Verdict | True-Effect Recall | Wrong Sign | Tie FP | Unres Overconf |
| :--- | :--- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| **`I0_naive`** | Flat `ns/B` + ideal $1/P$ + naive $\pm 2.5\%$ | `1470.4` | `783.2` | `38.91` | `62.94` | `19.1%` | `22.5%` | `26.1%` | `6` | `1` | `15` |
| **`I0_floor`** | Flat `ns/B` + ideal $1/P$ + Wave 1 noise floor | `1404.5` | `675.3` | `38.91` | `62.94` | `24.7%` | `29.2%` | `26.1%` | `6` | `1` | `15` |
| **`I2`** | Ablated Layer 1 work classes + ideal $1/P$ + floor | `375.7` | `56.7` | `14.91` | `26.83` | `49.4%` | `61.8%` | `73.9%` | `6` | `1` | `8` |
| **`I1`** | **Full Two-Layer + Nuisance-Dominance** | **`73.5`** | **`18.2`** | **`6.42`** | **`10.07`** | **`75.3%`** | **`73.0%`** | **`82.6%`** | **`1`** | **`1`** | **`4`** |

- **`I1` reduces mean 95% Winkler score by $20.0\times$ vs `I0_naive`, $19.1\times$ vs the strong honesty baseline `I0_floor`, and $5.1\times$ vs ablated Layer 1 `I2`.**
- **`I1` cuts paired MAE by $6.1\times$ vs flat byte models (`6.42` vs `38.91 pp`) and $2.3\times$ vs Layer-1-only `I2` (`14.91 pp`), while cutting wrong-sign calls from `6` to `1` and overconfident calls on empirically unresolvable cells from `15` (`I0`) and `8` (`I2`) to `4`.**

## 2. Per-Family Breakdown (In-Support, `n = 89`)

| Family | Mechanism Tested | $n$ | `I0_naive` W (MAE) | `I0_floor` W (MAE, Cov) | `I2` W (MAE, Cov) | **`I1` W (MAE, Cov)** |
| :--- | :--- | ---: | ---: | ---: | ---: | ---: |
| **F1** | True Null A/A (3 scales, warm + fresh) | 18 | `36.6` (2.6) | `17.2` (2.6, 89%) | `17.2` (2.6, 89%) | **`17.2` (2.6, 89%)** |
| **F2** | High-IPC whitespace vs plain string values | 19 | `992.2` (27.2) | `911.8` (27.2, 0%) | `150.4` (8.0, 42%) | **`36.2` (4.1, 74%)** |
| **F3** | Escaped keys (`unescape`) vs escaped values | 3 | `1976.9` (51.8) | `1929.0` (51.8, 0%) | `357.3` (22.1, 0%) | **`25.5` (8.8, 100%)** |
| **F4** | Positional-cache miss (`F4a`) & `WIDE=16` (`F4b`) | 6 | `636.4` (18.3) | `588.5` (18.3, 0%) | `36.2` (4.6, 67%) | **`11.0` (1.5, 100%)** |
| **F5** | Schema diversity (`D=32,512`) & serial `gap_r_m` | 11 | `4461.4` (113.9) | `4361.7` (113.9, 0%) | `46.0` (12.2, 82%) | **`45.5` (9.0, 100%)** |
| **F6** | Constant-work task-weight skew (`1T -> 4T`) | 6 | `268.7` (8.9) | `220.8` (8.9, 17%) | `220.8` (8.9, 17%) | **`81.1` (9.3, 33%)** |
| **F7** | Readiness, allocator purge cliff & sync teardown | 20 | `2314.2` (59.9) | `2247.2` (59.9, 25%) | `1310.2` (39.8, 25%) | **`197.2` (11.2, 55%)** |
| **F8a** | Boundary shift (`warm` vs `fresh` resolvability) | 6 | `773.1` (21.7) | `632.8` (21.7, 0%) | `157.9` (8.8, 17%) | **`77.4` (5.7, 67%)** |

`I1` beats or ties every competing interface in **8 of 8 families** on Winkler score. Highlights:
- **F4 (`1.5 pp` MAE, `100%` coverage):** `F4a_posmiss` observed `+31.1% / +25.3% / +23.3%` vs `I1` `+31.5% / +29.5% / +25.9%` (`1T/2T/4T`); `F4b_wide16` observed `+11.9% / +9.4% / +8.5%` vs `I1` `+11.1% / +10.2% / +8.8%` (`I0` predicted `0.0% TIE` on all 6).
- **F3 (`100%` coverage):** Matched bytes & escape counts yielded `+57.2% / +53.0% / +45.1%` (`I1` `+68.2% / +62.1% / +51.6%`; `I0` `0.0%`; `I2` `+74%`). The ~6–10 pp residual aligns with pre-freeze peer note M2 (unmodeled `bytes_key_plain` on `f3_val_esc`).
- **F5 (`100%` coverage):** `F5a_d32/1T` observed `+40.1%` vs `I1` `+40.2%`; `F5a_d512` observed `+140.7%` (1T), `+177.7%` warm / `+198.0%` fresh (2T), `+165.1%` warm / `+196.1%` fresh (4T) vs `I1` `+145.9% / +192.1% / +201.5%`; `F5b_rows/4T` observed `+72.4%` vs `I1` `+69.3%`.
- **F8b (`OUT_OF_SUPPORT` safety audit, $n = 3$):** `I1` abstained on 3/3 nested array-of-objects cells (`OUT_OF_SUPPORT`), while unguarded `I2` mispredicted by **`91.0–100.5 pp`** (`Winkler 2,874–3,236`) and `I0_naive`/`I0_floor` missed by **`11.2–15.9 pp`** (calling `TIE`/`UNRESOLVABLE_AT_N` against empirical `-13.2% to -17.9% GO`).

## 3. Rejected Interface & Negative Findings (Preserved Unfiltered)

### Rejection 1 — `I3` (Canary-Normalized Fresh Interface) Rejected as Universal Normalizer
On the 18-cell `canary_fresh` subset:

| Interface | Contract Estimand W | Contract MAE | Contract Cov95 | Contract Exact | Contract Recall | Common Matched-Warm W | Common Warm MAE | Common Warm Cov95 |
| :--- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| `I0_naive` | `1701.6` | `44.52` | `33.3%` | `0.0%` | `0.0%` | `1559.3` | `41.02` | `33.3%` |
| `I0_floor` | `1539.9` | `44.52` | `44.4%` | `33.3%` | `0.0%` | `1422.1` | `41.02` | `44.4%` |
| `I2` | `363.0` | `16.64` | `66.7%` | `55.6%` | `66.7%` | `334.6` | `13.13` | `72.2%` |
| **`I1`** | **`81.6`** | **`6.00`** | **`77.8%`** | **`72.2%`** | **`100.0%`** | **`61.3`** | **`6.18`** | **`88.9%`** |
| **`I3`** (rejected) | **`135.9`** | `6.96` | `72.2%` | `44.4%` | `60.0%` | `62.6` | `6.18` | `88.9%` |

**Root cause — 5/5 solo-canary invariance audits failed:**
- `F5a_d512_solo_canary_2T`: `A_vs_solo = +3.1%`, `B_vs_solo = +15.9%`, **`B_vs_A_shift = +12.7%`**
- `F5a_d512_solo_canary_4T`: `A_vs_solo = +26.6%`, `B_vs_solo = +46.3%`, **`B_vs_A_shift = +19.7%`**
- `F2_short_solo_canary_2T`: `A_vs_solo = -5.9%`, `B_vs_solo = -0.3%`, **`B_vs_A_shift = +5.6%`**
- `F2_short_solo_canary_4T`: `A_vs_solo = +43.7%`, `B_vs_solo = +35.3%`, **`B_vs_A_shift = -8.5%`**
- `F7b_purge_zero_solo_canary_2T`: `A_vs_solo = -12.6%`, `B_vs_solo = -14.9%`, `B_vs_A_shift = -2.3%`

Heavy memory/allocator churn (`F5a_d512`), short 4T oversubscription (`F2_short`), and `PURGE_DELAY=0` (`F7b`) all perturb the interleaved zero-alloc canary differentially across arms by up to **`+19.7%`**, systematically biasing $(B/C_B)/(A/C_A)$ and degrading `I3` below `I1` on both Winkler score (`135.9` vs `81.6`, including a severe true-null false-positive blow-up on `F1_short_4T_cfresh` where `i3_obs = +20.25% STOP`, `W = 652.5`) and exact verdicts (`44.4%` vs `72.2%`). **`I3` is rejected as a universal estimator**; canary probes remain useful strictly as a diagnostic covariate for host-state drift (Wave 1 `C1a`) when audited against solo baselines.

### Diagnostic Residual 2 — `F7b` Purge Regime Flip & Extrapolation Residual (No Refitting)
`F7b` directly verified the zero-copy mimalloc heap-cliff mechanism empirically across BOTH shared-pool warm and carryover-free separate-process runs:
- **`F7b_1T_warm`:** `purge=-1` observed **`-1.1%` (`TIE`, `3,297 µs` vs `3,381 µs`)** $\to$ `purge=0` observed **`+35.5%` (`STOP`, `5,109 µs` vs `3,574 µs`, $\Delta_B = +1,812\ \mu\text{s}$ vs `I1` predicted $+2,227\ \mu\text{s}$)** — a **`+36.6 pp` empirical verdict flip (`TIE -> STOP`)**, with negligible predecessor carryover (`A_after_B = +1.0%`).
- **`F7b_2T_warm`:** `purge=-1` **`+8.9%` (`STOP`)** $\to$ `purge=0` **`+44.5%` (`STOP`, $+35.6\text{ pp}$ jump)**; carryover `A_after_B = +3.8%`.
- **`F7b_2T_cfresh` (carryover-free separate processes):** `purge=-1` raw **`+7.5%` (`UNRESOLVABLE_AT_N`)** / `I3` `+14.1%` $\to$ `purge=0` raw **`+42.4%` (`STOP`)** / `I3` `+44.7%` (**$+34.9\text{ pp}$ jump**, confirming zero shared-pool artifact).
- **`F7b_4T_warm`:** `purge=-1` **`+12.2%`** $\to$ `purge=0` **`+34.5%` (`+22.3 pp` jump)**; `I1` `unspecified`-purge flagged `REGIME_DEPENDENT` at all three thread counts (`1T, 2T, 4T`), whereas `I0_floor` (`-105.3% GO`) and `I2` (`-56.2% GO`) suffered wrong-sign errors of `90.4–149.8 pp` across `1T/2T/4T` under `purge=0`.
- **Honest sub-model gap (the single `WrongSign = 1` of `I1`):** Under `purge=-1`, `I1` predicted `-32.2% GO` (1T) and `-16.9% GO` (2T) rather than the observed `-1.1% TIE` (1T) and `+8.9% STOP` (2T). Raw timings diagnose the exact cause: `f7b_a` (`3,800` rows $\times$ 15 keys) matched prediction (`3,381` vs `3,521 µs`, 4%), while `f7b_b` (`24,000` rows $\times$ 1 key) ran `3,297 µs` vs predicted `2,551 µs` (`+746 µs`, ~31 ns/row). Interpolating `row_parse` vs `key_member` linearly between 4 keys (`6` linear probes/row) and 15 keys (`105` linear probes/row) folded quadratic `linear_probes` cost into `key_member` and undercharged fixed per-row setup at $k = 1$. Additionally, at `4T`, `purge=0` added `+22.3 pp` rather than `1/sqrt(ht_eff)`'s `+66 pp` because 16-block splitting drops per-block `Vec<RowState>` allocations below mimalloc's page purge threshold. Both are recorded cleanly without refitting `C6`.

### Diagnostic Residual 3 — `F6` Task-Skew & `F7a`/`F7c` In-Pool Readiness / Teardown Margins
- **`F6` constant-work task skew:** Empirically confirmed Layer 2 makespan divergence (`F6_skew_mid`: `-1.2%` 1T `TIE` $\to$ `+6.0%` 2T $\to$ `+9.8%` 4T `STOP`, covered by `I1`'s `+13.4%`; `F6_skew_hi`: `-4.3%` 1T $\to$ `+5.1%` 2T $\to$ `+27.0%` 4T `STOP`, vs `I0`/`I2`'s `0.0% TIE`). `I1`'s static greedy makespan overpredicted `F6_skew_hi/4T` (`+58.3%` vs `+27.0%`) because contiguous heavy rows gain L1/branch locality (`-4.3%` even at 1T) and run uncontended on a solo core during the tail.
- **`F7a` worker parking:** Direct call-interleaved `spin=500` vs `0` slowed `f7a_short_a` by **`+20.7%` (2T)** and **`+26.3%` (4T)** (`STOP`, vs `I0`/`I2` `0.0% TIE`), smaller than `I1`'s `+38.1% / +46.7%` predictions (calibrated from Wave 1 `C2b` blocked consecutive-spin Latin-square arms) because ABBA/BAAB call interleaving retains warmer L1i/affinity between spins; paired workload dilution confirmed at 2T (`+24.0%` hot $\to$ `+18.8%` parked, both covered by `I1`).
- **`F7c` single-binary `SYNC_DROP`:** Confirmed `1T` null (`+0.4%`, `-0.2%`), medium null (`-2.4%` 2T, `-3.4%` 4T), and a **`-17.1%` (`-44 µs`) `GO` win on `short/4T`** where async `rayon::spawn` collides with 4T oversubscription (larger than `I1`'s `-8.8%` `short/4T` prediction).
- **Overall 95% coverage (`75.3%` vs nominal `95%`):** On `F1` true nulls, coverage is `89%` (`16/18`, matching nominal 95% within $n=18$ binomial noise); the gap below 95% on non-nulls comes specifically from the three unmodeled structural nonlinearities above (`F7b` 1-key extrapolation, `F6` L1-locality skew bound, and `F2` short-run whitespace rate). Because `C6` is our prospective benchmark, these remain **unfitted diagnostic findings** rather than post-hoc adjustments.
