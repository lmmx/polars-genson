# DirectSlot L1-only regression closure and full-lifetime guard audit vs PR #336

28 December 2026. Continuation from `research/exact-ir-discovery@4b10c67f2cc163ac427b34798831bfe7e9d5c023` ([`2026-12-27-directslot-pr336-qualification.md`](2026-12-27-directslot-pr336-qualification.md)) closing the five remaining Layer-1 regressions of `DirectSlot_L1_only` against frozen PR #336 (`9a0a8cbad05e988830b93863c5721ac46cc26af3`), pricing every fix separately, enforcing full-lifetime drop accounting (`return_wall_ms`, `full_wall_ms`, `drop_work_ms`, `drop_drain_ms`, `total_alloc_mb`, `peak_live_mb`, `peak_rss_mb`) and per-cell worst-case guards across 16 brand-new blind corpora and 13 Callgrind slices, and separately checking PR #336's current remote head (`43610e9329c902dcc310bcc578c5e960a3cf8623`, commit `5a2aacb`) on all affected churn cells.

No shipped crate (`genson-core/`, `genson-cli/`, `polars-genson-py/`, `polars-jsonschema-bridge/`), root `Cargo.toml`, root `Cargo.lock`, CI workflow, or default runtime behavior is modified on `master`. All experimental code on `research/exact-ir-discovery` stays strictly behind `--features exact-ir` (`default = []`), with Layer-2 `L2Q` untouched and separate, zero `unsafe` blocks, and zero new Cargo dependencies.

## 1. Pins, checkpoints, and receipts

- **Shared base (`master` before exact-IR journal):** `43621a2fa0c7e0b51bb7ded814b5a585ff2416c5`
- **Frozen PR #336 comparator (`Summary::of_rows_timed`, untouched):** `9a0a8cbad05e988830b93863c5721ac46cc26af3`
- **Separate current PR #336 head comparator (`Summary::of_rows_timed_head_43610e9`):** `43610e9329c902dcc310bcc578c5e960a3cf8623` (adds commit `5a2aacb`'s cross-block `if merged.repeats() { return None; }` check)
- **Research branch checkpoints (`research/exact-ir-discovery`):**
  - Prior qualification checkpoint: `4b10c67f2cc163ac427b34798831bfe7e9d5c023`
  - Immutable L1 closure freeze (root-cause diagnosis, separate pricing plan, per-cell guards `G1`–`G5`, locked 16 new blind corpora; untouched since push): `66f33b7ebdf9ab3e058194cd7eff5d9cf9c859fe`
  - Verified L1 closure integration candidate, per-fix ablation, 98-cell full-lifetime verification, 13 Callgrind slices, parity tests, and updated handoff (`research/exact_ir/INTEGRATION-HANDOFF.md`): `c033a83072bc3988013b69c4d5ecc243172501ac`
- **Receipt SHA-256 digests (`2026-12-28-directslot-l1-regression-closure/`):**
  - [`PR336-L1-CLOSURE-FREEZE.md`](2026-12-28-directslot-l1-regression-closure/PR336-L1-CLOSURE-FREEZE.md): `11df7169d4b151b80e0cf8460ffa7d54f0a6dda16d263793e6b7eaa3731923a7` (verbatim from `66f33b7`)
  - [`l1_ablation_wall.tsv`](2026-12-28-directslot-l1-regression-closure/l1_ablation_wall.tsv): `1eb3e2fbc007d4ab5629f3a747fb1c8a18db6397d692f79fb1a42ec99cf4eb14`
  - [`l1_ablation_callgrind.tsv`](2026-12-28-directslot-l1-regression-closure/l1_ablation_callgrind.tsv): `e7b652b787012a7d611ce51cec7f30dbeba7b944cd286e85f35e8c831bf57eb9`
  - [`l1_closure_panel.tsv`](2026-12-28-directslot-l1-regression-closure/l1_closure_panel.tsv): `ed299d32b3ef70a0a6aeb9db555718329044926fa1712ad8a7d9ae8403bf9bc6`
  - [`l1_new_blind.tsv`](2026-12-28-directslot-l1-regression-closure/l1_new_blind.tsv): `3396348e33073efd6bfeca29160c472fb4eaf7dcf9923b7b3583059314c83536`
  - [`l1_pr336_head_churn.tsv`](2026-12-28-directslot-l1-regression-closure/l1_pr336_head_churn.tsv): `350079f037b32c38e632a373f2a6243da853301c73c6cff8c80bbd34e0223335`
  - [`l1_callgrind_13.tsv`](2026-12-28-directslot-l1-regression-closure/l1_callgrind_13.tsv): `3637bcc28390d889dbea70ae4dff251ba57f16e9d7dbf8785cdfaa026c90de7c`

## 2. Separate per-fix pricing (`F1a`/`F3`/`F4` kept; `F1b`/`F2`/`F2b` rejected)

Each step in [`PR336-L1-CLOSURE-FREEZE.md`](2026-12-28-directslot-l1-regression-closure/PR336-L1-CLOSURE-FREEZE.md) was priced individually before running any new blind corpus ([`l1_ablation_wall.tsv`](2026-12-28-directslot-l1-regression-closure/l1_ablation_wall.tsv), [`l1_ablation_callgrind.tsv`](2026-12-28-directslot-l1-regression-closure/l1_ablation_callgrind.tsv)):

1. **`F1a` — Streaming per-block drop + deferred single-`acc` drop + `DropTracker` (KEPT):** Dropping each consumed worker block inside `merge` (deferring only the final merged `acc` via `rayon::spawn`) eliminated the `+62.1 MB` `churn_leaves` 4T (`215.8 → 138.7 MB` vs PR #336 `153.7 MB`) and `+9.1 MB` `text_few` 4T (`94.8 → 63.4 MB` vs `86.2 MB`) peak-live regressions while closing 2T drop-thread starvation (`wd_r90_claims` 2T `5.87` vs `6.82ms`). Synchronous `F1b` (`drop(acc)` inline) matched peak-live memory but regressed heavy-arena full wall (`churn_leaves` 4T `313.5` vs `281.5ms`, `text_few` 4T `85.1` vs `79.4ms`) and was **REJECTED**.
2. **`F2` & `F2b` — Wide optional-key `key_miss` de-colding & `slot_hits` gate (BOTH REJECTED & REVERTED):** Removing `#[cold]` from `DirectSlotSink::key_miss` (either `#[inline]` in `F2` or `#[inline(never)]` in `F2b`) regressed deterministic `Ir` (`+1.3%` to `+7.6%`) and `Bm` across **all 6 Callgrind slices** (`pr336_mixed_500`, `adv_shuffled_500`, `php_empties_500`, `churn_giant_16`, `wd_r90_claims_full`, `wd_c0_claims_20`) due to lost LLVM shrink-wrapping and register spills in the hot `key()` fast path. Meanwhile clean interleaved runs of `F1a` already beat PR #336 on both `pr336_mixed` and `adv_shuffled_order`.
3. **`F3` — Empty-object & container inline fast/cold splits (KEPT):** Adding `req_need: u8` + `OF_CLOSE_FAST_SKIP` in `DirectOpenObj` (zero struct growth) and splitting `close_object`, `target_dynamic_node`, and `ensure_obj` into `#[inline(always)]` fast paths + `#[cold]` helpers won unanimously on **6/6 Callgrind slices** vs `F1a`, slashing `php_empties_500` by **`-9.9% Ir`** (`6.279M → 5.657M`, flipping from `+9.1%` to **`-1.7% Ir`** vs PR #336) and improving `wd_r90_claims_full` (`-8.4%`) and `wd_c0_claims_20` (`-12.3%`).
4. **`F4` — Intra-row giant-churn bailout with zero `tape.rs` edits (KEPT):** Adding `bailed: bool` to `DirectSlotSink`, checking `has_copy_explosion()` inside `#[cold]` `insert_new_scalar`/`insert_new_container`, returning `Err(Invalid)` immediately in `number()`/`close_list()`, and skipping all allocations in cold paths for all-string giant rows cut `churn_giant_16` from `1,275.3M → 1,181.1M Ir` (**`-8.1%` vs PR #336**, within `+0.4%` of `baseline_master`), reduced `churn_giant` 1T/4T allocations from `76.7/113.6 → 70.1/87.3 MB` (vs PR #336 `84.2/143.5 MB`), and preserved `0` false bails on `wd_pp_claims_30`.

## 3. Full-lifetime verification & guard audit (`0/0` guard failures)

All 98 `(suite, workload, T)` verification cells passed 100% byte-exact JSON Schema (`--no-avro`), Avro, and Arrow (`native_map = false & true`) parity, 7/7 `exact_ir_parity` tests (including new intra-row numeric/all-string giant churn and `OF_CLOSE_FAST_SKIP` boundary checks + 2,600+ fuzz/Lean cases), and 99/99 default `genson-core` unit tests. **Every frozen guard (`G1`–`G5`, every individual cell of all 16 brand-new blind corpora, and all 13 Callgrind slices) passed (`guards_passed = true`, `guard_failures = []`):**

| Suite | Comparator | `N` | Full-Lifetime Wall Geomean (incl. drops) | Return Wall Geomean | Speedup vs `master` | Alloc MB Geomean | Win / Tie / Slower (`±2%`) | False Bails | Guard Result |
|---|---|---:|---:|---:|---:|---:|---|---:|---|
| **Closure panel (`R1`–`R5` + 2T + churn)** | Frozen PR #336 (`9a0a8cb`) | 43 | **`-11.51%`** | `-11.16%` | `1.37×` | **`-16.42%`** | **37 / 3 / 3** | 0 | **PASS (`G1`–`G5`)** |
| **16 Brand-new blind corpora (all)** | Frozen PR #336 (`9a0a8cb`) | 34 | **`-7.53%`** | `-7.25%` | **`2.22×`** | **`-3.14%`** | **25 / 3 / 6** | 0 | **PASS (0 fails)** |
| └ *9 untouched Wikidata Parquet cols* | Frozen PR #336 (`9a0a8cb`) | 18 | **`-11.19%`** | `-10.72%` | `2.34×` | `-12.9%` | 15 / 1 / 2 | 0 | PASS |
| └ *7 brand-new adversarial synthetics* | Frozen PR #336 (`9a0a8cb`) | 16 | **`-3.23%`** | `-3.22%` | `2.09×` | `+8.9%`\* | 10 / 2 / 4 | 0 (`fb=Y` 4/4 giant churn) | PASS |
| **Separate churn check vs PR #336 head** | PR #336 head (`43610e9`) | 21 | **`-11.51%`** | `-11.03%` | `0.94×` | **`-23.21%`** | **14 / 4 / 3** | 0 | **Wins 14/21** |
| **Deterministic 1T Callgrind (`Ir` / `Bm`)** | Frozen PR #336 (`9a0a8cb`) | 13 | **13/13 lower `Ir`** (`-1.3%` to `-17.4%`) | — | `-18.5%` to `-64.0%` (non-churn) | **13/13 lower `Bm`** (`-2.6%` to `-22.2%`) | **13 / 0 / 0** | — | **PASS (13/13)** |

*\*Small-footprint synthetics (`0.06–0.20 MB` vs `0.03–0.14 MB`) reflect `KeySlab` initial capacity; on every corpus with `alloc_mb >= 0.5 MB`, `DirectSlot_L1_only <= PR #336 + 0.01 MB` (all `G5` memory guards pass).*

### Highlights across all five closed regressions
- **`G1` (`pr336_mixed`, `adv_shuffled_order`):** Beats PR #336 at 1T & 4T (`-13.0% / -9.8%` on `mixed`, `-6.9% / -13.0%` on `adv_shuffled_order`), with Callgrind `-9.2% / -13.9% Ir` and `-7.3% / -2.6% Bm`.
- **`G2` (`pr336_php_empties`):** Beats PR #336 at 1T & 4T (`-2.2% / -2.3%`) and flips Callgrind from `+9.1%` to **`-1.3% Ir / -9.3% Bm`** (`nb_nested_empties_mix`: `-7.9% / -8.6%` wall, `-2.3% Ir / -7.6% Bm`).
- **`G3` (`churn_giant`, `nb_giant_churn_strings`, `nb_giant_churn_mixed_late`):** Beats frozen `9a0a8cb` AND current PR #336 head `43610e9` across every giant-churn workload (`churn_giant` `-5.3% / -14.9%` vs `9a0a8cb` and `-28.2% / -28.3%` vs `43610e9`; `nb_giant_churn_strings` `-2.6% / -21.5%` vs `9a0a8cb` and `-10.7% / -19.8%` vs `43610e9`; `churn_giant_16` `-8.1% Ir`, `nb_giant_churn_strings_12` `-5.8% Ir`).
- **`G4` (2T scaling):** Beats PR #336 on `wd_r90_claims` 2T (`-3.0%`), `wd_c0_claims` 2T (`-7.0%`), and `blind_s90_claims` 2T (`-14.5%`); `+2.3%` on `blind_r70_claims` 2T (`16.58` vs `16.21ms`, inside `+5% + 0.3ms`).
- **`G5` (Full-lifetime drops & peak memory):** Peak live memory is strictly `<= PR #336 + 0.08 MB` across all 98 cells, saving `15–26 MB` on `churn_leaves`, `text_few`, `wd_c0`, and `wd_pp_claims_30`, with lower `drop_work_ms` (`churn_leaves` `4.5–9.7ms` vs `7.1–15.2ms`; `text_few` `1.3–2.1ms` vs `2.5–5.1ms`).
- **Separate check vs current PR #336 head `43610e9` (`5a2aacb`):** Commit `5a2aacb` closes PR #336's missed bailout on 4T–32T `small_block_churn_500` (`fb = Y/Y`), where `DirectSlot_L1_only` is `-1.3%` (1T), `-5.4%` (4T), `+4.3%` (8T), `+2.5%` (16T), and **`-17.2%` (32T, RSS `80.7` vs `120.6 MB`)**, while still beating `43610e9` by `-11.5%` geomean full wall and `-23.2%` alloc MB across all 21 churn cells.

## 4. Remaining slower cells (`>+2%`, zero regressions hidden by averages)

All 12 slower cells out of 98 (all within frozen guards) are reported explicitly here and in `research/exact_ir/INTEGRATION-HANDOFF.md` at `c033a83072bc3988013b69c4d5ecc243172501ac`:

- **Closure panel vs frozen `9a0a8cb` (3/43):** `blind_r70_claims` 2T (`16.58` vs `16.21ms`, `+2.3%`; wins 1T `-11.6%`, 4T `-5.2%`), `churn_records` 4T (`36.64` vs `34.17ms`, `+7.2%`; beat `43610e9` `-5.0%`), `late_churn` 1T (`116.01` vs `104.84ms`, `+10.7%`; wins 4T `-6.0%` and beat `43610e9` 1T `-18.1%`).
- **16 new blind corpora vs frozen `9a0a8cb` (6/34, all pass `<= 1.08*PR + 0.3ms`):** `nb_wide_shuffled_40` 1T (`6.22` vs `5.66ms`, `+10.1%`, `3.54×` vs `master`) & 2T (`3.67` vs `3.24ms`, `+13.2%`, `4.47×` vs `master`; wins 4T `-3.4%` and Callgrind `-14.3% Ir / -6.2% Bm`), `nb_wide_req_80_drift` 1T (`4.96` vs `4.64ms`, `+6.8%`, `3.29×` vs `master`; wins 4T `-7.6%` and Callgrind `-17.4% Ir / -22.2% Bm`), plus sub-millisecond `nb_s70_sitelinks` 1T (`0.19` vs `0.18ms`, `+5.1%`) & 4T (`0.24` vs `0.19ms`, `+25.8%`, `+0.05ms`) and `nb_deep_escape_unions` 4T (`0.70` vs `0.60ms`, `+15.4%`, `+0.10ms`; wins 1T `-9.0%`).
- **Separate churn check vs `43610e9` (3/21):** `small_block_churn_500` 8T (`8.19` vs `7.85ms`, `+4.3%`) & 16T (`9.25` vs `9.02ms`, `+2.5%`, RSS `-25.7 MB`), `churn_records` 1T (`77.66` vs `74.95ms`, `+3.6%`).
- **Memory note:** `peak_live_mb` is `<= PR #336 + 0.08 MB` on all 98 cells; `peak_rss_mb` stays within `1.05*PR + 3.0 MB` on all 98 cells (occasional `+2 to +6 MB` glibc page retention on medium runs, offset by `-25 to -56 MB` RSS savings on `churn_leaves`, `text_few`, `wd_pp_claims_30`, and 16T/32T `small_block_churn_500`).
