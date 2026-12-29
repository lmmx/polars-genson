# Wave 2 (M2) Independent Pre-Freeze Peer Review & Resolutions

An independent peer audited all Wave 2 code, standalone calibration (`m2_calibration.json`), five competing interfaces (`m2_interfaces.py`), adversarial `C6` battery (`m2_c6.py`, `test_m2.py`), paired binaries (`m2_pair_driver.rs`, `build_m2.py`), and protocol (`m2_protocol.md`) **before** freezing `freeze_m2.json` / `c6_predictions.json` and before any `C6` timing ran.

## Clearance Summary
- **Leakage & hygiene:** PASS (zero refitting to splits A/B/C/D, AA1 confirmation, or `C6`; Layer 1 strictly from standalone `P1`–`P6` micro-probes; Layer 2 host parameters strictly from Wave 1 `m1_summary.json`).
- **Baseline fairness:** PASS (`I0_floor` and `I2` receive identical Wave 1 noise floors and `I2` receives identical Layer 1 work-class pricing).

## Blockers Found & Resolved Pre-Freeze

| ID | Blocker Identified by Peer | Resolution Applied Pre-Freeze |
| :--- | :--- | :--- |
| **B1a** | `m2_calibrate.py` omitted the negative `delta(bytes_val_plain) * vp` correction in `val_esc_byte` when `\u0061` escapes reclassified `"a"*16` plain bytes into `bytes_val_esc`, understating `val_esc_byte` by ~6%. | Fixed `(dt_ve - dvp * vp) / dx_ve` in `m2_calibrate.py` and recomputed `records/m2_calibration.json` via `--recompute` (`0.879 -> 0.932 ns/B` L2, `0.866 -> 0.901 ns/B` LLC). |
| **B1b** | `distinct_merged` included 1T `gap_m_ws` while `xthread_obj_4t` charged full 4T `gap_m_ws`, double-counting local `drop(blocks)`. | Separated `distinct_merged` (excluding `gap_m_ws`), `local_obj_drop` (1T `gap_m_ws / dx_obj_new`), and `xthread_obj_4t` (excess 4T `gap_m_ws` above `4 * local_obj_drop`), updated `base_fixed_out_ns`, and updated `_predict_arm_i1_ns` in `m2_interfaces.py`. |
| **B2** | `eval_subset()` lacked explicit counters for false `GO`/`STOP` calls on non-`F1` empirical `TIE` or `UNRESOLVABLE_AT_N` cells, and omitted canary checksum assertions. | Added `false_action_on_tie` and `overconfident_on_unresolved` to `eval_subset()`, and added strict single-checksum assertions on both `solo_canary_audit` and `canary_fresh` canary calls. |
| **B3** | Shared-pool interleaving in `F7b_purge_zero_*_warm` could induce mimalloc purge carryover from `f7b_b` onto `f7b_a`; `F7b` lacked a carryover-free `neg1` separate-process arm. | Added `F7b_purge_neg1_2T_cfresh` alongside `F7b_purge_zero_2T_cfresh` for carryover-free separate-process sign-flip verification, and added predecessor-stratified `a_after_b_vs_a_pct` / `b_after_a_vs_b_pct` diagnostics in `score()`. |
| **B4** | `scoreboard_cfresh` evaluated `I3` on `i3_y_obs_pct` vs `I1` on `y_obs_pct` (different targets, with `G after C` caveat), and `1.96 * se` understated nominal 95% $t$-quantiles at $n = 16$. | Added `scoreboard_canary_fresh_vs_warm_truth` scoring all 5 interfaces on `canary_fresh` cells against the common matched `warm` truth, documented the `G after C` caveat in `m2_protocol.md`, and replaced `1.96` with exact `stats.t.ppf(0.975, df)` across `I0_floor`, `I2`, `I1`, and `I3`. |

## Minor Observations Addressed Pre-Freeze
- **M1 (`F6_skew_mid` at `P=2`):** Moved the second 128 heavy rows from `256..511` to `512..767` so `f6_skew_mid` spans 2 of 8 blocks at `P=2` and 2 of 16 blocks at `P=4`, avoiding collapse onto `f6_skew_hi` at `P=2`.
- **M2 (`F3` `bytes_key_plain`):** Documented as a known minor residual (~5% on `f3_val_esc`, within epistemic uncertainty); left unmodeled rather than inventing an uncalibrated rate.
- **M3 (Housekeeping):** Removed unused `_run_pair_warm` stub (`m2_calibrate.py`), unused `rng` (`m2_c6.py`), and corrected `f7a_short_b` row-ratio comment (`+55.6%`).
