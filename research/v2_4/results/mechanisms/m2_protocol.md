# Wave 2 (M2) Pre-Registered Protocol: Two-Layer Performance Interface & C6 Dose-Response

This protocol locks all five competing performance interfaces (`I0_naive`, `I0_floor`, `I2`, `I1`, `I3`), their standalone calibration parameters (`records/m2_calibration.json`), the synthetic adversarial `C6` battery (`F1`–`F8`), and the prospective scoring rules **before** any `C6` timing runs.

## 1. Discipline & Non-Leakage Commitments

- **Frozen verdicts preserved:** All splits A–D and AA1 confirmation verdicts from `0da98b4` stand unchanged. Zero parameters are fitted to splits A/B/C/D, AA1 confirmation (`co2-concentration`, `verse`, `ledgerlines`), or `C6`.
- **Standalone orthogonal calibration (`m2_calibrate.py`):** Layer 1 structural work-class partial slopes (`ns/unit`) are derived strictly by orthogonal partial derivatives ($\partial T / \partial x_k$ holding $x_{-k}$ fixed) on standalone synthetic micro-probes (`P1`–`P6`) completely disjoint from `disasters`/`parcel`/`sequence`/`channel`, reserves, and `C6`.
- **Wave 1 host contract import:** Layer 2 host effective parallelism (`ht_eff`), additive runtime overheads (`pool_install_save_ns`, `async_spawn_ns`, `park_penalty_ns`, `fork_overhead_ns`), contract noise floors (`sigma_warm_k16`, `sigma_fresh_k16`, `sigma_i3_k16`), and the admissible nuisance box $\Theta_{\text{host}}$ are imported strictly from Wave 1 `records/m1_summary.json` and `records/freeze_m1.json`.
- **Zero-copy mimalloc heap-cliff discovery:** Code audit of pinned `7b97888` (`genson-core/src/genson_rs/interned.rs` and `schema.rs`) plus standalone micro-verification proved that `interned.rs` parses `&str` zero-copy; per-call mimalloc heap churn is driven by `est_call_heap_bytes = est_block_alloc_bytes + 1600 * ceil(rows / 100)` (`blocks: Vec<Vec<RowState>>` + `RowStates` tables + `100`-row `chunks`), NOT raw JSON input bytes. Fitting the 5 standalone `P6` points gives a cliff at `335 KB` (`5.135 ns/excess_heap_byte`, RMSE `68.6 µs`), which zero-shot predicts Wave 1 `sequence/1T` `PURGE_DELAY=0` slowdown (`+1,394.7 µs` vs observed `+1,402.8 µs`, 0.6% error) and `parcel/1T` (`0 µs` vs observed null).
- **Cryptographic commit order:**
  1. Commit Wave 2 code, calibration (`records/m2_calibration.json`), unit tests, and this protocol.
  2. Run `m2_c6.py freeze` to seal `records/freeze_m2.json` and `records/c6_predictions.json` (all prospective predictions across all 5 interfaces), commit, and push **before** capturing a single `C6` timing.
  3. Capture `C6` serially under flock `/tmp/cfar-m1.lock` into `records/c6.json.gz`, commit, and push **before** scoring.
  4. Run locked `m2_c6.py score` to produce `records/c6_scores.json` with zero post-hoc parameter tuning.

## 2. Five Competing Interfaces (`m2_interfaces.py`)

All interfaces operate on log-percent paired ratios $y = 100 \ln(T_B / T_A)$ against CFAR's symmetric $\pm 5\%$ threshold $\tau = 100 \ln(1.05) = 4.879\text{ log-pp}$.

| Interface | Layer 1 Work Model | Layer 2 Runtime / Parallelism | Uncertainty & Verdict Mechanism |
| :--- | :--- | :--- | :--- |
| **`I0_naive`** | Flat `channel_flat_ns_per_byte` | Ideal $1/P$ | Naive fixed $\pm 2.5\%$ band (pre-Wave-1 baseline). |
| **`I0_floor`** | Flat `channel_flat_ns_per_byte` | Ideal $1/P$ | Wave 1 contract noise floor (`sigma_warm`/`sigma_fresh`); strong honesty baseline isolating pure mechanistic value. |
| **`I2`** | Sum of calibrated work-class rates | Ideal $1/P$; no serial stages, no skew, no runtime state, no OOS | Wave 1 noise floor + slope epistemic uncertainty (ablated Layer 1 only). |
| **`I1`** | Exact per-block work inventory + `gap_r_m` + `merge`/DAG + `xthread_drop` + `OUT_OF_SUPPORT` guard | HT-aware greedy makespan (`_ht_makespan_ns`) + `parked`, `sync_drop`, `direct_1t`, heap-cliff `purge_policy` | Admissible host box $\Theta_{\text{host}}$ + slope uncertainty + Wave 1 noise floor $\to$ 95% CI, `mre_pct`, 6-way verdict (`OUT_OF_SUPPORT`, `REGIME_DEPENDENT`, `GO`, `STOP`, `TIE`, `UNRESOLVABLE_AT_N`). |
| **`I3`** | Identical to `I1` | Identical to `I1` | Paired with canary-normalized fresh estimand $(B/C_B)/(A/C_A)$ using fixed identical `canary_iters` and Wave 1 `sigma_i3_k16`, audited by solo-canary invariance controls. |

## 3. Adversarial `C6` Dose-Response Battery (`F1`–`F8`)

All synthetic datasets are generated deterministically into `/tmp/cfar-c6-data/` and verified hash-disjoint from `disasters`, `parcel`, `sequence`, and `channel`. Warm cells run $n = 16$ paired processes (`ABBA`/`BAAB`, $k = 16$ retained + 4 warmup calls/arm); `canary_fresh` cells run $n = 16$ fresh processes per arm in balanced `ABBA`/`BAAB` process order with interleaved fixed-work canary quartets (providing both unpaired `fresh` observations for `I0`/`I2`/`I1` and canary-normalized observations for `I3`).

- **F1 (True Null A/A):** 3 scales (~250 µs, ~1.2 ms, ~3.5 ms) $\times P \in \{1,2,4\}$ warm + `canary_fresh`. Tests 0% false-call rate, `TIE` resolution warm vs honest `UNRESOLVABLE_AT_N` fresh at 2T/4T, and `I3` fresh tightening.
- **F2 (Whitespace vs Plain String Values):** `+15%, +40%, +80%` ASCII spaces vs `+80%` plain string values (`val80` vs `ws80` at identical bytes!) + short `+40%` warm/`canary_fresh` + solo-canary short invariance audit. Falsifies flat byte-rate models (`I0_naive`, `I0_floor`).
- **F3 (Escaped Keys vs Escaped Values):** Matched bytes and identical escape count (18 `\u00xx`/row) placed in object keys (allocating `unescape()`) vs string values (scanner-only).
- **F4 (Interner Micro-Architecture):** `F4a` 2 schemas grouped vs alternating `A,B,A,B` (positional-cache miss); `F4b` 15 keys vs 18 keys at matched total keys & bytes (`WIDE=16` `position_maps` step).
- **F5 (Schema Diversity & Serial Dedup):** `F5a` constant bytes/rows with $D \in \{1, 32, 512\}$ (warm + `canary_fresh` + solo-canary churn invariance audit), testing `distinct_merged` & `xthread_obj_4t` (`I1` vs `I2`); `F5b` constant 2.4 MB bytes with 4k vs 16k rows (serial `gap_r_m`).
- **F6 (Constant-Work Task-Weight Skew):** Identical schema, bytes, rows, and every work-class count across `even`, `skew_mid`, `skew_hi` — varying only block distribution of heavy whitespace/escaped-value rows (`1T TIE -> 2T/4T STOP`, directly discriminating Layer 2 makespan `I1` vs `I2`).
- **F7 (Direct Empirical Regime-Flip Controls):**
  - `F7a`: Direct `parked (500 µs)` vs `hot (0 µs)` toggle + paired workload dilution in both regimes (`2T, 4T`).
  - `F7b`: **Empirical sign-flip purge control** (`f7b_a`: 3,800 rows $\times$ 15 keys, `0.69 MB` bytes, `123 KB` heap $< 335\text{ KB}$ cliff vs `f7b_b`: 24,000 rows $\times$ 1 key, `0.24 MB` bytes, `769 KB` heap $\gg 335\text{ KB}$ cliff) measured in BOTH `MIMALLOC_PURGE_DELAY=-1` (`GO`) and `0` (`STOP`) at `1T, 2T, 4T` (warm with predecessor-stratified `A after B` carryover audit), PLUS carryover-free separate-process `2T` `canary_fresh` pairs under both `neg1` and `zero`, `I1` `unspecified`-policy `REGIME_DEPENDENT` verification, and `purge=0` solo-canary invariance audit.
  - `F7c`: Single-binary runtime `SYNC_DROP=1` vs `0` (`m1_traced`, `CAPTURE=0`, zero cross-binary layout shift) on short (`220` rows) vs medium (`6,000` rows) workloads at `1T, 2T, 4T`.
- **F8 (Boundary Resolvability & Out-of-Support Guard):**
  - `F8a`: Subtle ~+11% shift at 2T separating `warm STOP`, `fresh UNRESOLVABLE_AT_N`, and `I3 STOP`.
  - `F8b`: Matched-byte nested array-of-objects (`2` vs `8` elements, `list_join` active) testing `I1`/`I3` `OUT_OF_SUPPORT` abstention vs unguarded error in `I0`/`I2`.

## 4. Prospective Scoring Rules (`m2_c6.py score`)

All nominal 95% intervals (`I0_floor`, `I2`, `I1`, `I3`) use exact Student-$t$ quantiles ($t_{0.975, n-1}$ for warm paired pools; $t_{0.975, 2n-2}$ for fresh unpaired processes). Note that unpaired `fresh` observations in `canary_fresh` cells come from canary-interleaved processes (Wave 1 showed `G after C` can perturb short workloads by $\sim\pm 4$–$6\%$); therefore `score()` reports BOTH the contract-estimand table AND a common-target table scoring all five interfaces on `canary_fresh` cells against the matched high-precision `warm` ground truth $y_{\text{warm}}$ of the identical `(A, B, P)` cell.

1. **Primary interval metric:** 95% Winkler Interval Score on $y = 100 \ln(T_B / T_A)$:
   $$S_{0.05}([l, u], y) = (u - l) + 40(l - y)\mathbf{1}_{y < l} + 40(y - u)\mathbf{1}_{y > u}$$
   Lower is strictly better; jointly evaluates sharpness and nominal 95% calibration.
2. **Point & calibration metrics:** Paired MAE, RMSE, and empirical 95% coverage across all in-support cells (and separately on `canary_fresh` against both contract estimands and matched `warm` truth).
3. **Decision & safety audits:** Exact verdict match rate, true-effect (`GO`/`STOP`) recall, wrong-sign count, true-null (`F1`) false-call rate, `false_action_on_tie` (calling `GO`/`STOP` on any empirical `TIE`), `overconfident_on_unresolved` (calling `GO`/`STOP` on any empirical `UNRESOLVABLE_AT_N`), `F7b` empirical sign-flip & carryover verification, `F8b` `OUT_OF_SUPPORT` safety audit, and `F2`/`F5a`/`F7b` solo-canary invariance audits.
