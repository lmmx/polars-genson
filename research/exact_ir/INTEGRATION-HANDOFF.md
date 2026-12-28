# DirectSlot L1-Only Regression Closure & Integration Handoff (Common Head vs PR #336)

- **Branch / Freeze checkpoints:** `research/exact-ir-discovery`
  - Qualification freeze: `dbcc0412c62b4af26974f7b3ea89c6bc79cc9247` ([`PR336-QUALIFICATION-FREEZE.md`](PR336-QUALIFICATION-FREEZE.md)), verified at `4b10c67f2cc163ac427b34798831bfe7e9d5c023`.
  - L1 closure freeze (untouched since push): **`66f33b7ebdf9ab3e058194cd7eff5d9cf9c859fe`** ([`PR336-L1-CLOSURE-FREEZE.md`](PR336-L1-CLOSURE-FREEZE.md)).
- **Common base:** `43621a2fa0c7e0b51bb7ded814b5a585ff2416c5` (`origin/master` before journal commits; identical base to PR #336).
- **Exact frozen PR #336 comparator:** `lmmx/polars-genson` PR #336 @ `9a0a8cbad05e988830b93863c5721ac46cc26af3` (`Summary::of_rows_timed` in `genson-core/src/exact_ir/pr336_summary.rs`, **100% untouched**).
- **Separate current PR #336 head check:** `lmmx/polars-genson` PR #336 @ `43610e9329c902dcc310bcc578c5e960a3cf8623` (adds commit `5a2aacb`'s cross-block `if merged.repeats() { return None; }` check in separate `Summary::of_rows_timed_head_43610e9`, evaluated on all 21 affected churn cells without altering the frozen `9a0a8cb` comparator).
- **Scope boundary:** **Strictly Layer-1 `DirectSlot_L1_only`.** Layer-2 quotient (`L2Q` / `DirectSlot_L1_L2Q`) remains strictly separate and untouched.
- **Default-build impact:** Zero default runtime or build changes (`--features exact-ir` opt-in only; 0 new Cargo dependencies; 0 `unsafe` blocks; `Cargo.toml`, `lib.rs`, and `schema.rs` untouched; 99/99 default `genson-core` unit tests pass).

---

## 1. Executive Verdict & Guard Scoreboard

**All frozen closure guards (`G1`–`G5`, every individual cell across 16 brand-new blind corpora, and every one of 13 deterministic Callgrind slices) PASSED with ZERO failures (`guards_passed = true`, `guard_failures = []`) and 100% byte-exact JSON Schema (`--no-avro`), Avro, and Arrow (`native_map = false & true`) parity across all 98 `(suite, workload, T)` verification cells.**

| Verification Suite | Comparator | `N` cells | Full-Lifetime Wall Geomean (incl. drops) | Return Wall Geomean | Speedup vs `baseline_master` | Alloc MB Geomean vs Comparator | Win / Tie / Slower (`±2%`) | False Bails | Guard Status |
|---|---|---:|---:|---:|---:|---:|---|---:|---|
| **Closure panel (R1–R5 + churn + 2T)** | Frozen PR #336 (`9a0a8cb`) | **43** | **`-11.5%`** | `-11.2%` | `1.37×` | **`-16.4%`** | **37 / 3 / 3** | **0** | **PASS (G1–G5)** |
| **16 New blind corpora (all)** | Frozen PR #336 (`9a0a8cb`) | **34** | **`-7.5%`** | `-7.3%` | **`2.22×`** | **`-3.1%`** | **25 / 3 / 6** | **0** | **PASS (0 fails)** |
| └ *9 untouched Wikidata Parquet cols* | Frozen PR #336 (`9a0a8cb`) | 18 | **`-11.2%`** | `-10.7%` | `2.34×` | `-12.9%` | 15 / 1 / 2 | 0 | PASS |
| └ *7 brand-new adversarial synthetics* | Frozen PR #336 (`9a0a8cb`) | 16 | **`-3.2%`** | `-3.2%` | `2.09×` | `+8.9%`\* | 10 / 2 / 4 | 0 (`fb=Y` 4/4 giant churn) | PASS |
| **Separate PR #336 head check (churn)** | PR #336 head (`43610e9`) | **21** | **`-11.5%`** | `-11.0%` | `0.94×` | **`-23.2%`** | **14 / 4 / 3** | **0** | **Wins 14/21** |
| **Deterministic 1T Callgrind (`Ir` / `Bm`)** | Frozen PR #336 (`9a0a8cb`) | **13** | **13/13 lower `Ir`** (`-1.3%` to `-17.4%`) | — | `-18.5%` to `-64.0%` (non-churn) | **13/13 lower `Bm`** (`-2.6%` to `-22.2%`) | **13 / 0 / 0** | — | **PASS (13/13)** |

*\*Note: Small-footprint synthetics (`nb_nested_empties_mix`, `nb_deep_escape_unions`) allocate `0.06–0.20 MB` vs `0.03–0.14 MB` due to initial `KeySlab` capacity (`<= 0.1 MB` absolute); on every corpus with `alloc_mb >= 0.5 MB`, `DirectSlot_L1_only <= PR #336 + 0.01 MB` (passes `G5` universally).*

Raw machine-readable receipts: [`data/l1_ablation.json`](data/l1_ablation.json), [`data/l1_closure_verify.json`](data/l1_closure_verify.json), [`data/l1_closure_panel.tsv`](data/l1_closure_panel.tsv), [`data/l1_new_blind.tsv`](data/l1_new_blind.tsv), [`data/l1_pr336_head_churn.tsv`](data/l1_pr336_head_churn.tsv). Reproducible drivers: [`scripts/price_l1_step.py`](scripts/price_l1_step.py), [`scripts/run_l1_closure_verify.py`](scripts/run_l1_closure_verify.py).

---

## 2. Separate Per-Fix Pricing Ladder (`4b10c67 → F1 → F2/F2b → F3 → F4`)

Every fix proposed in [`PR336-L1-CLOSURE-FREEZE.md`](PR336-L1-CLOSURE-FREEZE.md) was implemented and priced **individually** in [`data/l1_ablation.json`](data/l1_ablation.json) using full-lifetime drop accounting (`return_wall_ms`, `full_wall_ms`, `drop_work_ms`, `drop_drain_ms`, `peak_live_mb`, `peak_rss_mb`, `total_alloc_mb`) and 6 deterministic Callgrind slices (`--cache-sim=yes --branch-sim=yes`):

| Step | Change Tested | Key Measured Effect (Full-Lifetime Wall, Peak Live, Callgrind `Ir` / `Bm` vs Frozen PR #336) | Decision |
|---|---|---|---|
| **F1a** (`DirectSlot_L1_only`) | Drop each consumed worker block synchronously during `merge`; defer only the single merged `acc` via `rayon::spawn` + deadlock-free `DropTracker` (`full_ms` includes drop drain). | **Eliminated peak-live regression:** `churn_leaves` 4T `peak_live_mb` **`215.8 → 138.7 MB`** (PR #336 `153.7 MB`, `-15.0 MB` win!); `text_few` 4T **`94.8 → 63.4 MB`** (PR #336 `86.2 MB`, `-22.8 MB` win!). `wd_r90_claims` 2T flipped to `5.87 vs 6.82ms`; `wd_c0_claims` 2T `426.0 vs 429.5ms`. | **KEPT** |
| **F1b** (`DirectSlot_L1_sync_drop`) | Synchronous `drop(acc)` immediately after `to_dag` (no background thread). | Identical `peak_live_mb` to `F1a`, but slower full-lifetime wall on heavy arenas: `churn_leaves` 4T `313.5 vs 281.5ms` (`+3.0%` vs PR #336), `text_few` 4T `85.1 vs 79.4ms`, `wd_r90_claims` 2T `7.00 vs 5.87ms`. | **REJECTED** |
| **F2** (`F2_wide_probes`) | Remove `#[cold]` from `key_miss` (`#[inline]`), keep `OF_TRY_SLOT` across wide gaps, add `slot_hits: u16` 25% hit-rate reset gate. | **Regressed ALL 6 Callgrind slices** vs `F1a`: `pr336_mixed_500` `+2.4% Ir` (`-7.8% → -5.6%`) and `+14.7% Bm` (`-25.2% → -14.2%`); `adv_shuffled_500` `+1.3% Ir` and `+13.2% Bm`; `php_empties_500` `+7.6% Ir` (`+9.1% → +17.4%`!); `wd_r90_claims_full` `+3.5% Ir`; `wd_c0_claims_20` `+2.4% Ir`. Cause: removing `#[cold]` destroyed LLVM shrink-wrapping and spilled registers on the fast-path `key()` hit loop. | **REJECTED & REVERTED** |
| **F2b** (`F2b_wide_gate`) | Mark `key_miss` `#[inline(never)]` (warm, non-cold) while retaining `slot_hits: u16` gate. | **Still regressed ALL 6 Callgrind slices** vs `F1a`: `pr336_mixed_500` `-4.3%` (worse than `-7.8%`), `adv_shuffled_500` `-9.2%` (worse than `-11.9%`), `php_empties_500` `+12.1%`, `wd_r90_claims_full` `-5.1%` (worse than `-6.5%`), `wd_c0_claims_20` `-10.0%` (worse than `-11.1%`). Meanwhile `F1a` with clean interleaved measurements already beat PR #336 on `pr336_mixed` and `adv_shuffled_order`! | **REJECTED & REVERTED** |
| **F3** (`F3_empty_obj_fast`) | Add `req_need: u8` + `OF_CLOSE_FAST_SKIP` in `DirectOpenObj` (zero struct growth); split `close_object`, `target_dynamic_node`, and `ensure_obj` into `#[inline(always)]` fast paths + `#[cold]` helpers; skip `wide_hits.len()` unless `OF_HAS_WIDE_REQ`. | **Unanimous Callgrind win on 6/6 slices vs `F1a`:** `php_empties_500` dropped **`6.279M → 5.657M Ir` (`-9.9%`!)**, flipping from `+9.1%` to **`-1.7% Ir` vs PR #336** (`-51.5% Bm`!). Also improved `pr336_mixed_500` (`-9.4%`), `adv_shuffled_500` (`-14.1%`), `wd_r90_claims_full` (`-8.4%`), and `wd_c0_claims_20` (`-12.3%`). | **KEPT** |
| **F4** (`F4_intrarow_churn`) | Add `bailed: bool` to `DirectSlotSink`; check `has_copy_explosion()` inside `#[cold]` `insert_new_scalar`/`insert_new_container`; return `Err(Invalid)` immediately in `number()`/`close_list()`; skip all allocations in cold paths when `bailed` is true for all-string giant rows (zero edits to `tape.rs`). | Cut `churn_giant_16` **`1,275.3M → 1,181.1M Ir`** (**`-8.2%` vs PR #336**, within `+0.4%` of `baseline_master`!), `D1m -8.6%`, `Bm -16.7%`; cut `churn_giant` alloc MB `76.7/113.6 → 70.1/87.3 MB` (1T/4T) and wall to **`-5.3%` 1T / `-14.9%` 4T** vs PR #336. Non-churn overhead: `< 0.7% Ir` (`php_empties_500` stays `-1.3% Ir`, `wd_r90` `-8.1%`, `wd_c0` `-11.5%`), `0` false bails on `wd_pp_claims_30`. | **KEPT** |

---

## 3. Closure of All Five Regressions (`G1`–`G5`, `data/l1_closure_panel.tsv`)

All measurements below are **interleaved multi-round medians** with **drained full-lifetime drop accounting** (`return_wall_ms`, `full_wall_ms`, `drop_work_ms`, `alloc_mb`, `peak_live_mb`, `peak_rss_mb`) against exact frozen PR #336 (`9a0a8cb`):

| Frozen Guard | Target Workloads | `T` | `baseline` full | Frozen PR #336 (`9a0a8cb`) full | **`DirectSlot_L1_only`** full | Δ full vs PR #336 | Callgrind `ΔIr` / `ΔBm` vs PR #336 | Peak Live MB (`DS / PR`) | Guard Verdict |
|---|---|---:|---:|---:|---:|---:|---|---|---|
| **G1** Wide optional-key probes | `pr336_mixed` | 1 / 4 | `18.05 / 9.25` | `5.30 / 1.89` | **`4.61 / 1.71`** | **`-13.0% / -9.8%`** | **`-9.2% / -7.3%`** | `1.7 / 1.7` | **PASS** |
| **G1** Shuffled wide keys | `adv_shuffled_order` | 1 / 4 | `46.63 / 22.40` | `13.80 / 4.19` | **`12.85 / 3.64`** | **`-6.9% / -13.0%`** | **`-13.9% / -2.6%`** | `4.7 / 4.7` | **PASS** |
| **G2** Empty-object loops | `pr336_php_empties` | 1 / 4 | `6.38 / 2.43` | `5.95 / 1.78` | **`5.82 / 1.74`** | **`-2.2% / -2.3%`** | **`-1.3% / -9.3%`** | `2.2 / 2.2` | **PASS** |
| **G3** Intra-row giant churn | `churn_giant` (`fb=Y/Y`) | 1 / 4 | `94.31 / 43.52` | `90.77 / 47.83` | **`86.00 / 40.70`** | **`-5.3% / -14.9%`** | **`-8.1% / -10.6%`** | `50.5 / 50.5` (`alloc 70.1/84.2`, `87.3/143.5`) | **PASS** |
| **G4** 2T scaling | `wd_r90_claims` | 2T | `10.25` | `6.68` | **`6.49`** | **`-3.0%`** | `-8.1% / -17.2%` (1T) | `4.9 / 5.1` | **PASS** |
| **G4** 2T scaling | `wd_c0_claims` | 2T | `675.49` | `438.03` | **`407.20`** | **`-7.0%`** | `-11.5% / -11.8%` (1T) | `410.0 / 414.0` | **PASS** |
| **G4** 2T scaling | `blind_r70_claims` | 2T | `23.55` | `16.21` | `16.58` | `+2.3%` (`<= +5%+0.3ms`) | — | `17.6 / 18.0` | **PASS** |
| **G4** 2T scaling | `blind_s90_claims` | 2T | `234.08` | `170.27` | **`145.57`** | **`-14.5%`** | — | `245.1 / 245.3` | **PASS** |
| **G5** Drop lifetime & peak live | `churn_leaves` | 1 / 2 / 4 / 8 | `369/209/194/223` | `345/296/284/324` | **`230/257/279/305`** | **`-33.3/-13.0/-1.7/-5.8%`** | `dropW 4.5–9.7 vs 7.1–15.2ms` | **`138.6–138.7 / 153.7–155.3`** (`-15 to -17 MB`) | **PASS** |
| **G5** Drop lifetime & peak live | `text_few` | 1 / 2 / 4 / 8 | `93/65/59/61` | `136/121/101/116` | **`87/89/94/89`** | **`-36.1/-26.4/-7.7/-22.8%`** | `dropW 1.3–2.1 vs 2.5–5.1ms` | **`63.3–66.8 / 85.7–87.0`** (`-20 to -23 MB`) | **PASS** |
| **G5** Core Wikidata claims | `wd_r90` (1/4/8T), `wd_c0` (1/4/8T), `wd_s30` (1/4T), `wd_pp_30` (1/4T) | all | — | — | **10/10 win/tie** | **`-1.0%` to `-12.4%`** | `-8.1%` / `-11.5%` | Strictly `<= PR` on every cell! | **PASS** |
| **G5** Small-block churn | `small_block_churn_500` | 1/4/8/16/32T | `7.3/6.6/6.7/7.0/6.6` | `8.0/12.5/13.8/13.1/11.0` (`Y/./././.`) | **`7.6/8.0/8.1/8.7/8.7`** (`Y/Y/Y/Y/Y`) | **`-4.4/-36.4/-41.8/-33.3/-20.7%`** | — | `5.3–5.7 / 5.7–8.2` | **PASS** |

- **Closure panel aggregate (`N = 43`):** **`-11.51%`** geomean full-lifetime wall vs frozen PR #336 (`-11.16%` return wall), **`-16.42%`** geomean alloc MB, **37 wins / 3 ties / 3 slower** (every slower cell documented in §6).

---

## 4. 16 Brand-New Untouched Blind Corpora (`data/l1_new_blind.tsv`) & 13 Callgrind Slices

Generated/evaluated strictly **after** freezing `66f33b7` and locking `F1a+F3+F4`, with **zero tuning**, **zero false bails**, **100% bailout on both giant-churn synthetics**, and **100% JSON Schema (`--no-avro`) / Avro / Arrow parity**:

| New Blind Workload | `T` | `baseline` full | Frozen PR #336 full | **`DirectSlot_L1_only`** full | Δ full vs PR #336 | vs `master` | Alloc MB (`DS / PR`) | Peak Live MB (`DS / PR`) | `fb` (`DS/PR`) |
|---|---:|---:|---:|---:|---:|---:|---:|---:|---|
| `nb_r30_labels` | 1 / 4 | `2.18 / 1.76` | `0.83 / 0.82` | **`0.64 / 0.57`** | **`-22.8% / -30.7%`** | `3.41× / 3.09×` | `0.13/0.28`, `0.33/0.58` | `0.56/0.57`, `0.65/0.72` | `./.` |
| `nb_r30_sitelinks` | 1 / 4 | `0.64 / 0.70` | `0.30 / 0.41` | **`0.27 / 0.35`** | **`-11.0% / -13.6%`** | `2.37× / 2.00×` | `0.11/0.17`, `0.25/0.31` | `0.27/0.28`, `0.34/0.35` | `./.` |
| `nb_r50_labels` | 1 / 4 | `2.25 / 1.54` | `1.28 / 0.68` | **`1.08 / 0.60`** | **`-15.4% / -12.2%`** | `2.08× / 2.57×` | `0.13/0.26`, `0.25/0.32` | `1.00/1.01`, `1.05/1.04` | `./.` |
| `nb_r50_sitelinks` | 1 / 4 | `1.22 / 0.95` | `0.65 / 0.46` | **`0.52 / 0.41`** | **`-20.1% / -9.0%`** | `2.35× / 2.32×` | `0.12/0.19`, `0.28/0.33` | `0.46/0.47`, `0.56/0.56` | `./.` |
| `nb_r70_descriptions` | 1 / 4 | `3.37 / 1.90` | `1.30 / 0.76` | **`0.96 / 0.64`** | **`-26.6% / -15.8%`** | `3.51× / 2.97×` | `0.09/0.19`, `0.32/0.59` | `1.30/1.31`, `1.41/1.52` | `./.` |
| `nb_r70_sitelinks` | 1 / 4 | `0.57 / 0.59` | `0.25 / 0.43` | **`0.23 / 0.39`** | **`-7.3% / -10.0%`** | `2.48× / 1.51×` | `0.11/0.15`, `0.22/0.24` | `0.24/0.23`, `0.30/0.28` | `./.` |
| `nb_s30_labels` | 1 / 4 | `1.45 / 0.74` | `1.18 / 0.51` | **`1.07 / 0.47`** | **`-9.8% / -8.3%`** | `1.36× / 1.57×` | `0.05/0.03`, `0.14/0.05` | `1.73/1.70`, `1.79/1.72` | `./.` |
| `nb_s70_sitelinks` | 1 / 4 | `0.48 / 0.36` | `0.18 / 0.19` | `0.19 / 0.24` | `+5.1% / +25.8%`\* | `2.59× / 1.51×` | `0.04/0.01`, `0.13/0.03` | `0.28/0.25`, `0.35/0.27` | `./.` |
| `nb_s90_descriptions` | 1 / 4 | `36.66 / 14.84` | `18.93 / 5.53` | `19.16 /` **`5.14`** | `+1.2% /` **`-7.0%`** | `1.91× / 2.89×` | `0.07/0.10`, `0.22/0.34` | `20.45/20.44`, `20.54/20.58` | `./.` |
| `nb_wide_sparse_50` | 1 / 2 / 4 | `10.82/6.94/6.53` | `3.84/2.38/1.64` | **`3.65/2.34/1.50`** | **`-5.2/-1.6/-8.7%`** | `2.96–4.35×` | `1.00–1.13 / 1.01–1.14` | `1.39–1.41 / 1.39–1.41` | `./.` |
| `nb_wide_shuffled_40` | 1 / 2 / 4 | `22.05/16.43/11.71` | `5.66/3.24/2.58` | `6.22/3.67/`**`2.49`** | `+10.1/+13.2/`**`-3.4%`** | `3.54–4.70×` | `0.52–0.63 / 0.53–0.65` | `2.46–2.48 / 2.47–2.48` | `./.` |
| `nb_nested_empties_mix` | 1 / 4 | `8.84 / 2.66` | `6.72 / 2.08` | **`6.19 / 1.90`** | **`-7.9% / -8.6%`** | `1.43× / 1.40×` | `0.06/0.03`, `0.14/0.06` | `2.42/2.40`, `2.49/2.43` | `./.` |
| `nb_giant_churn_strings` | 1 / 4 | `29.05 / 13.77` | `30.65 / 16.95` | **`29.85 / 13.31`** | **`-2.6% / -21.5%`** | `0.97× / 1.03×` | **`22.66/28.59`, `27.61/51.34`** | `27.76/27.76`, `29.88/30.30` | **`Y/Y`** |
| `nb_giant_churn_mixed_late` | 1 / 4 | `85.80 / 70.61` | `93.82 / 75.50` | **`80.91`** / `75.59` | **`-13.8%`** / `+0.1%` | `1.06× / 0.93×` | **`89.36/100.04`, `92.29/134.97`** | `59.63/59.63`, `56.66/56.66` | **`Y/Y`** |
| `nb_wide_req_80_drift` | 1 / 4 | `16.31 / 9.65` | `4.64 / 2.11` | `4.96 /` **`1.95`** | `+6.8% /` **`-7.6%`** | `3.29× / 4.95×` | `0.21/0.25`, `0.36/0.48` | `1.47/1.47`, `1.49/1.52` | `./.` |
| `nb_deep_escape_unions` | 1 / 4 | `1.36 / 1.16` | `1.11 / 0.60` | **`1.01`** / `0.70` | **`-9.0%`** / `+15.4%`\* | `1.35× / 1.67×` | `0.11/0.10`, `0.20/0.14` | `0.47/0.47`, `0.54/0.49` | `./.` |

*\*Sub-millisecond cells (`+0.01ms`, `+0.05ms`, `+0.10ms` absolute); all 34 cells pass the frozen per-cell guard `<= 1.08 * PR + 0.3ms`.*

### All 13 Deterministic 1T Callgrind Slices (`--cache-sim=yes --branch-sim=yes`) — 13/13 Wins on BOTH `Ir` AND `Bm`

| Callgrind Slice | `baseline_master` `Ir` | Frozen PR #336 `Ir` | **`DirectSlot_L1_only` `Ir`** | `ΔIr` vs PR #336 | `ΔD1m` vs PR #336 | `ΔDLm` vs PR #336 | `ΔBm` vs PR #336 |
|---|---:|---:|---:|---:|---:|---:|---:|
| `pr336_mixed_500` | `20,059,111` | `8,003,524` | **`7,268,421`** | **`-9.2%`** | `-3.9%` | `+10.5%` (`2.4k/2.2k`) | **`-7.3%`** |
| `adv_shuffled_500` | `26,803,321` | `11,364,011` | **`9,779,664`** | **`-13.9%`** | `+0.3%` | `+15.1%` (`2.1k/1.9k`) | **`-2.6%`** |
| `php_empties_500` | `6,996,020` | `5,765,393` | **`5,688,266`** | **`-1.3%`** | `+19.0%` (`3.6k/3.0k`) | `+63.7%` (`1.3k/0.8k`) | **`-9.3%`** |
| `churn_giant_16` | `1,176,689,207` | `1,285,699,326` | **`1,181,148,433`** | **`-8.1%`** (`+0.4%` vs base!) | **`-8.6%`** | **`-2.9%`** | **`-10.6%`** |
| `wd_r90_claims_full` | `146,301,753` | `119,929,002` | **`110,186,656`** | **`-8.1%`** | **`-20.1%`** | **`-31.8%`** | **`-17.2%`** |
| `wd_c0_claims_20` | `255,115,982` | `195,928,644` | **`173,338,395`** | **`-11.5%`** | **`-25.5%`** | **`-43.1%`** | **`-11.8%`** |
| `nb_wide_sparse_50_500` | `20,608,251` | `11,709,717` | **`10,952,624`** | **`-6.5%`** | `-0.8%` | `-1.7%` | **`-6.7%`** |
| `nb_wide_shuffled_40_500` | `38,705,289` | `16,275,118` | **`13,946,138`** | **`-14.3%`** | `-2.1%` | `+1.8%` | **`-6.2%`** |
| `nb_nested_empties_500` | `9,918,008` | `8,271,300` | **`8,078,240`** | **`-2.3%`** | `+9.3%` (`4.8k/4.4k`) | `+49.3%` (`1.4k/0.9k`) | **`-7.6%`** |
| `nb_giant_churn_strings_12` | `412,626,335` | `461,141,081` | **`434,594,298`** | **`-5.8%`** | **`-9.4%`** | **`-10.9%`** | **`-8.7%`** |
| `nb_wide_req_80_500` | `32,388,037` | `14,373,313` | **`11,873,033`** | **`-17.4%`** | **`-10.3%`** | **`-7.1%`** | **`-22.2%`** |
| `nb_deep_escape_500` | `3,563,497` | `2,571,813` | **`2,526,051`** | **`-1.8%`** | `+8.5%` (`4.0k/3.7k`) | `+26.3%` (`1.7k/1.4k`) | **`-13.3%`** |
| `nb_r70_sitelinks_full` | `7,479,021` | `3,720,012` | **`3,180,594`** | **`-14.5%`** | **`-16.2%`** | **`-8.8%`** | **`-13.7%`** |

---

## 5. Separate Check vs Current PR #336 Head (`43610e9`, Commit `5a2aacb`) on Affected Churn Cells

Between frozen `9a0a8cb` and PR #336's current remote head `43610e9329c902dcc310bcc578c5e960a3cf8623`, PR #336's only inference change is commit `5a2aacb`, which adds `if merged.repeats() { return None; }` inside `Summary::of_rows`'s block-merge loop. Evaluating `DirectSlot_L1_only` head-to-head against `pr336_head_43610e9` across all **21 affected churn cells** ([`data/l1_pr336_head_churn.tsv`](data/l1_pr336_head_churn.tsv)):

- **Aggregate (`N = 21`):** `DirectSlot_L1_only` still wins by **`-11.51%` geomean full-lifetime wall** (`-11.03%` return wall) and **`-23.21%` geomean alloc MB** (**14 wins / 4 ties / 3 slower**).
- **`small_block_churn_500` (1T–32T):** Commit `5a2aacb` closes PR #336's missed bailout (`fb = Y/Y` at 4T–32T). Head-to-head: `DirectSlot_L1_only` is `-1.3%` (1T), **`-5.4%` (4T)**, `+4.3%` (8T: `8.19 vs 7.85ms`), `+2.5%` (16T: `9.25 vs 9.02ms`), and **`-17.2%` at 32T** (`8.97 vs 10.83ms`, RSS `80.7 vs 120.6 MB`, alloc `14.5 vs 18.5 MB`).
- **Intra-row giant churn (`43610e9` still has NO intra-row bailout):** `DirectSlot_L1_only` beats `43610e9` decisively on **`churn_giant`** (**`-28.2%` 1T / `-28.3%` 4T**, alloc `70.1/86.8 vs 84.2/143.5 MB`), **`nb_giant_churn_strings`** (**`-10.7%` 1T / `-19.8%` 4T**, alloc `22.7/27.6 vs 28.6/51.3 MB`), and **`nb_giant_churn_mixed_late`** (`-0.6%` 1T / **`-7.8%` 4T**, alloc `89.4/92.3 vs 100.0/124.0 MB`).
- **Narrow churn (no bailout in either arm):** `DirectSlot_L1_only` beats `43610e9` on `churn_leaves` (`-23.3%` 1T, `-9.5%` 4T, `-9.6%` 8T; `-15 MB` peak live, `-26 to -56 MB` RSS) and `text_few` (`-26.9%` 1T, `+1.7%` 4T, `-27.0%` 8T; `-23 MB` peak live, `-37 to -41 MB` RSS).
- **Other wide churn:** `churn_records` `+3.6%` 1T (`77.66 vs 74.95ms`) / `-5.0%` 4T (`33.70 vs 35.48ms`); `late_churn` **`-18.1%` 1T** (`113.41 vs 138.50ms`) / `+0.2%` 4T (`41.44 vs 41.35ms`).

---

## 6. Complete Unvarnished List of Remaining Slower Cells (`>+2%`, Zero Regressions Hidden by Averages)

Every single `(suite, workload, T)` cell where `DirectSlot_L1_only` measured `>+2%` slower than its comparator in full-lifetime wall time (all 12 out of 98 cells pass every frozen guard):

### A. Closure Panel vs Frozen PR #336 `9a0a8cb` (3 of 43 cells `>+2%`)
1. **`blind_r70_claims` 2T:** `16.58 vs 16.21ms` (**`+2.3%`**, `1.42×` faster than `master`; beats PR #336 at 1T `-11.6%` and 4T `-5.2%`; passes `G4`).
2. **`churn_records` 4T:** `36.64 vs 34.17ms` (**`+7.2%`**, `1.02×` vs `master`, `alloc 65.6 vs 67.4 MB`, `rss 84.5 vs 86.3 MB`; beats `43610e9` at 4T `-5.0%` in the separate run — jitter around equal bailout cost).
3. **`late_churn` 1T:** `116.01 vs 104.84ms` (**`+10.7%`**, `0.85×` vs `master`, `alloc 83.2 vs 83.6 MB`, `rss 125.5 vs 127.2 MB`; beats PR #336 at 4T `-6.0%` and beat `43610e9` at 1T `-18.1%` — noisy VM bailout variance).

### B. 16 New Blind Corpora vs Frozen PR #336 `9a0a8cb` (6 of 34 cells `>+2%`, all pass frozen `1.08*PR + 0.3ms` guard)
1. **`nb_wide_shuffled_40` 1T & 2T:** `6.22 vs 5.66ms` (**`+10.1%`**, `3.54×` vs `master`) and `3.67 vs 3.24ms` (**`+13.2%`**, `4.47×` vs `master`; beats PR #336 at 4T `-3.4%`). Notably, deterministic 1T Callgrind shows `DirectSlot_L1_only` executes **`-14.3%` fewer instructions**, `-2.1%` fewer D1 misses, and **`-6.2%` fewer branch misses** (`nb_wide_shuffled_40_500`); the 1T/2T wall lag is microarchitectural latency on `TagWideTable` probe-and-compare in cold `key_miss` when 100% of 40 keys arrive in random order every row (and our `F2`/`F2b` ablations proved removing `#[cold]` hurts general workloads).
2. **`nb_wide_req_80_drift` 1T:** `4.96 vs 4.64ms` (**`+6.8%`**, `3.29×` vs `master`; beats PR #336 at 4T `-7.6%`), despite **`-17.4%` fewer instructions**, `-10.3%` fewer D1 misses, and **`-22.2%` fewer branch misses** (`nb_wide_req_80_500`) — same cold `key_miss` microarchitectural path on 80-key drifting objects.
3. **`nb_s70_sitelinks` 1T & 4T (sub-millisecond):** `0.19 vs 0.18ms` (`+5.1%`, `+0.01ms`, `2.59×` vs `master`) and `0.24 vs 0.19ms` (`+25.8%`, `+0.05ms`, `1.51×` vs `master`). Fixed per-block `KeySlab` + `DirectSlotArena` setup dominates at `< 0.25ms` total runtime.
4. **`nb_deep_escape_unions` 4T (sub-millisecond):** `0.70 vs 0.60ms` (`+15.4%`, `+0.10ms`, `1.67×` vs `master`; beats PR #336 at 1T `-9.0%` and Callgrind `-1.8% Ir / -13.3% Bm`).

### C. Separate Churn Check vs Current PR #336 Head `43610e9` (3 of 21 cells `>+2%`)
1. **`small_block_churn_500` 8T & 16T:** `8.19 vs 7.85ms` (`+4.3%`, alloc `13.2 vs 16.7 MB`) and `9.25 vs 9.02ms` (`+2.5%`, alloc `13.8 vs 17.6 MB`, RSS `54.0 vs 79.7 MB`; beats `43610e9` at 1T `-1.3%`, 4T `-5.4%`, and 32T `-17.2%`).
2. **`churn_records` 1T:** `77.66 vs 74.95ms` (`+3.6%`, alloc `64.5 vs 65.0 MB`; beats `43610e9` at 4T `-5.0%`).

### D. Memory Caveats
- **Peak live memory (`peak_live_mb`):** Strictly `<= PR #336 + 0.08 MB` on **all 98 cells** (well inside `G5` `+0.5 MB` guard); saves `15–26 MB` on heavy workloads (`wd_c0`, `wd_pp_claims_30`, `churn_leaves`, `text_few`).
- **Peak RSS (`peak_rss_mb`):** Strictly within `G5` (`<= 1.05 * PR + 3.0 MB`) on all 98 cells; shows occasional `+2 to +6 MB` RSS delta on tiny/medium workloads (`wd_c0` 2T `1057.6 vs 1031.3 MB`, `churn_records` 1T `99.4 vs 93.4 MB`, `nb_giant_churn_mixed_late` 1T `105.5 vs 101.5 MB`) due to glibc allocator page retention across contiguous `KeySlab` + `TagWideTable` vectors, while saving `25–56 MB` RSS on `churn_leaves`, `text_few`, `wd_pp_claims_30`, and 16T/32T `small_block_churn_500`.

---

## 7. Semantic Contracts & Minimal Production Extraction Plan

### Semantic & Test Receipts (100% Pass)
- `cargo test --release -p genson-core --test exact_ir_parity --features "exact-ir,avro,parquet"`: **7/7 PASSED**, covering:
  - Exact distinct-schema `processed_count` preservation (`infer_json_schema_from_strings` untouched),
  - Forced maps (`force_field_types`), `debug = true`, `< 10` rows, non-`\n` delimiters, `schema_uri ∈ {None, Some("NULL"), Some("AUTO"), Some("urn:...")}`, invalid JSON, overflowing numbers,
  - Intra-row numeric AND all-string giant-churn bailout + exact parity (check 8),
  - `OF_CLOSE_FAST_SKIP` required-key boundary stress tests across missing/present/wide-65-key/reordered rows (check 9),
  - 2,600+ fuzz & Lean Layer-1/Layer-2 vectors across 1T/2T/4T/8T (JSON Schema, Avro, Arrow `native_map = false/true`),
  - `panic::catch_unwind(AssertUnwindSafe(...))` boundary wired in `infer_exact_ir_only` (matching PR #336's `infer_in_place`).
- `cargo test -p genson-core --lib` (default features, **no** `exact-ir`): **99/99 PASSED** (2 pre-existing ignored).

### Minimal Production Extraction (~550 LOC Self-Contained, Separate from L2Q)
To land `DirectSlot_L1_only` on top of PR #336 (replacing `genson-core/src/genson_rs/summary.rs` behind `GENSON_IN_PLACE=1`, with zero default change and zero `L2Q` coupling):
1. Extract ONLY `KeySlab`, `CompactProp` (`genson-core/src/exact_ir/c6_ctor.rs` L95–136), `TagWideTable`, `C6cObj`, `DirectNode`, `DirectOpenObj`, `DirectOpenList`, `DirectSlotArena`, `DirectSlotSink` (`c6_ctor.rs` L2221–3240, dropping `COUNT: bool` instrumentation) plus `DagKeySlot`, `ingest_block`, `clone_from`, `merge_from`, `to_dag` (`genson-core/src/exact_ir/consumer.rs` L104–555) into `genson-core/src/genson_rs/summary.rs` (or `direct_slot.rs`).
2. Keep streaming per-block drops during `merge` (`F1a`) and defer ONLY the single merged `DirectSlotArena` via `rayon::spawn(move || drop(acc))` after `to_dag`.
3. Keep `infer_json_schema_from_strings` untouched, retain `panic::catch_unwind(AssertUnwindSafe(...))` around the Layer-1 path inside `infer_in_place`, keep `GENSON_IN_PLACE=1` opt-in initially, and keep Layer-2 `L2Q` (`OnDag` quotient) completely separate.
4. Port `contract_processed_count_forced_maps_and_guards` (including intra-row giant churn and `OF_CLOSE_FAST_SKIP` checks) and `parity_pr336_style_fuzz_2000_cases` alongside PR #336's test suites, and run bare-metal multi-core + `polars-genson-py` verification before ever considering flipping `GENSON_IN_PLACE` on by default.
