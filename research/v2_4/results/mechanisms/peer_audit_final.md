# Independent Final Reproducibility, Provenance & Statistical Audit

A fresh independent auditor (disjoint from the Wave 0–2 pre-freeze peer) audited the entire `0da98b4..5ea1129` commit chain, raw `.json.gz` archives (`c1..c5.json.gz`, `c6.json.gz`), prospective predictions (`c6_predictions.json`), standalone calibration (`m2_calibration.json`), unit tests, and final reports via standalone recomputation scripts (importing zero repository modules).

## 1. Independent Verification Summary

- **Original `0da98b4` evidence preserved:** PASS — `git diff --name-only 0da98b4..HEAD` touches zero files outside `research/v2_4/results/mechanisms/`.
- **Strict prospective git chronology & post-seal immutability:** PASS — Wave 1 (`b925dc4` freeze `<` `e7ce69c` raw `<` `cd2d7c3` summary) and Wave 2 (`57a5e4e` calibration+freeze+predictions `<` `713f745` raw `c6.json.gz` `<` `5ea1129` `c6_scores.json`); zero subsequent diffs to any sealed freeze, prediction, or raw data archive.
- **Cryptographic SHA-256 chain & deterministic replay:** PASS — all 10 cross-artifact SHA-256 links verified; regenerating all 34 `C6` datasets and all 386 `(cell, interface)` predictions from `work_inventory.py` + `m2_interfaces.py` + `m2_calibration.json` matched `c6_predictions.json` with `max diff = 0.00e+00`.
- **Raw `c6.json.gz` standalone recomputation:** PASS — all 97 cells parsed with zero schema-hash or canary-checksum drift; every headline Winkler score, MAE, RMSE, coverage, exact verdict rate, recall, wrong-sign count, per-family breakdown, `canary_fresh` contract & common-warm score, 5/5 solo-canary invariance audits, `F7b` regime-flip/carryover metrics, and `F8b` OOS audit matched `records/c6_scores.json` to `< 1e-9`.
- **Wave 1 raw archive spot-check:** PASS — all 5 SHA-256 digests and 2,520 raw processes verified; direct recomputation matched `m1_summary.json` to 4 decimal places.
- **Non-leakage & attribution hygiene:** PASS — AST scan verified zero runtime references to `confirmation.json.gz`, `co2-concentration`, `verse`, or `ledgerlines` (outside the defensive `FORBIDDEN_SOURCES` constant in `m1_design.py:22`); `check_attribution.py` reported `0 problem(s)` across all commits and untracked files.
- **Unit tests (`test_m1.py`, `test_m2.py`):** PASS (`17/17 OK`).

## 2. Discrepancies Found by Independent Audit & Resolved Before Final Commit

| Severity | Finding | Resolution Applied |
| :--- | :--- | :--- |
| **Blocker 1** | Initial `audit.py` AST non-leakage check flagged the defensive `FORBIDDEN_SOURCES` constant in `m1_design.py:22` (`EXIT=1`). | Exempted only the `FORBIDDEN_SOURCES` assignment node in `audit.py` and added explicit `git diff <seal>..HEAD` post-seal immutability assertions inside `check_chronology()`. Re-verified `audit.py` exits `0`. |
| **Blocker 2** | `wave2_findings.md` §1 listed stale RMSE values (`58.95 / 58.95 / 25.12 / 9.99`). | Corrected to exact recomputed values from `records/c6_scores.json`: **`62.94 / 62.94 / 26.83 / 10.07`**. |
| **Blocker 3** | `README.md` and `wave1_findings.md` understated `C3c` warm `k=16` `pool0_sd` as `0.020–0.055 (1T/2T)` and `0.037–0.090 (4T)`. | Corrected to full unfiltered ranges: **`0.020–0.087` at `1T/2T`** (`0.025–0.055` at `1T`; `0.027–0.074` `dual_buf_fixed`) and **`0.037–0.100` at `4T`** (`0.037–0.090` `dual_buf_fixed`). |
| **Minor 4** | `README.md` and `wave1_findings.md` stated `r_proc` upper bound as `+0.979`. | Corrected to exact `C1a` maximum **`+0.983`** (`disasters/2T = +0.9833`). |
| **Minor 5** | `wave2_findings.md` §3 misattributed `+38%/+47%` on `F7a` to "Wave 1 cross-pool `C2b`" rather than `I1`'s predictions calibrated from `C2b` within-pool blocked consecutive-spin arms. | Clarified exact attribution (`I1` predictions `+38.1% / +46.7%` calibrated from `C2b` blocked consecutive-spin arms vs `F7a_park_direct` call-interleaved ABBA/BAAB). |
| **Minor 6** | Minor range/detail precision in `wave2_findings.md` & `README.md` (`F7b` wrong-sign range across `1T/2T/4T`, `F7c` `-8.8%` attribution to `short/4T`, `F7b` `4T` `+22.3 pp` jump, and `I3` `F1_short_4T_cfresh` `+20.25% STOP` false-positive blow-up). | All four precision updates incorporated into `wave2_findings.md` and `README.md`. |
