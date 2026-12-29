# DirectSlot L1-Only Regression Closure: Root-Cause Diagnosis & Frozen Guard Plan

> **Status:** FROZEN at continuation from `4b10c67f2cc163ac427b34798831bfe7e9d5c023` **before** implementing any of the 5 fixes and **before** running or generating any new blind corpus.
> **Exact PR #336 reference:** `lmmx/polars-genson` PR #336 @ `9a0a8cbad05e988830b93863c5721ac46cc26af3` (`genson-core/src/exact_ir/pr336_summary.rs`, verbatim untouched).
> **Scope discipline:** Strictly Layer-1 `DirectSlot_L1_only`. Layer-2 `L2Q` (`DirectSlot_L1_L2Q`) stays strictly separate and untouched. No default build/runtime changes; no heavy CI.

---

## 1. Root-Cause Diagnosis of All Five Layer-1 Regressions at `4b10c67`

Deterministic Callgrind (`--cache-sim=yes --branch-sim=yes`, self-cost), allocation/peak-live tracking, and single-shot vs loop timing on `4b10c67` pinpointed all five regressions:

| # | Regression at `4b10c67` | Hard Diagnostic Evidence (`4b10c67` vs PR #336 `9a0a8cb`) | Root Cause |
|---|---|---|---|
| **R1** | **Wide optional-key probes** (`pr336_mixed`, `adv_shuffled_order`) | `pr336_mixed_500`: `dIr = -8.1%`, yet **`Bm = +10.6%`** (`48,059` vs `43,439`); `key_miss` alone took `1.35M Ir` (`18.4%` of total!). Earlier wall: `+19.9%` 1T / `+100.8%` 4T (`adv_shuffled_order` 4T `+24.7%`). | (1) `key_miss` was marked `#[cold]` (out-of-line `.text.unlikely` calls + inverted branch prediction on 93% of wide optional keys). (2) A single gap (`opt_0 -> opt_3`) cleared `OF_TRY_SLOT` for the rest of the object, preventing advancing cursor `o.member_pos = idx + 1` from hitting adjacent runs (`opt_7->opt_8`, `opt_11->opt_12->opt_13`). (3) Key 0 (`"id"`) set `OF_HAD_SLOT_HIT`, resetting `wide_miss_streak = 0` every row. |
| **R2** | **Empty-object & container entry/exit overhead** (`pr336_php_empties`) | `php_empties_500`: **`+9.1% Ir`** (`6,277,489` vs `5,753,082`, `+524,407 Ir`). Two non-inlined calls account for **107% of the gap**: `DirectSlotSink::close_object` = **`338,460 Ir`** (vs `0` in PR #336!) + `DirectSlotSink::target_dynamic_node` = **`221,008 Ir`** (`559,468 Ir` combined!). | `close_object` (45 lines) and `target_dynamic_node` were not inlined by LLVM, paying full function calls + flag/mask work on every `{}` and small `{"q":..., "n":...}` object. |
| **R3** | **Intra-row giant-churn bailout** (`churn_giant`) | `churn_giant_16` (16 × 1.05 MB rows, ~3,200 unique keys × 30 fields = ~96k equiv nodes in row 0): both PR #336 (`1,286.3M Ir`, `+109.6M` waste) and `4b10c67` (`1,274.1M Ir`, `+97.3M` waste) wait until row 0 ends to bail. `4b10c67` loop7 1T = `98.8ms` vs PR #336 `80.8ms` (`baseline_master` `78.1ms`). | `has_copy_explosion()` only ran at row boundaries (`ingest_block`), letting a single 1.05 MB row allocate ~96,000 equiv nodes (`23×` past the `4096` guard threshold) before bailing. |
| **R4** | **Full deferred-drop lifetime & peak live memory** | `churn_leaves` 2T/4T/8T `peak_live_mb`: **`210.7 / 215.8 / 218.3 MB`** vs PR #336 **`155.2 / 153.7 / 153.8 MB`** (**`+55 to +64 MB` regression!**); `text_few` 4T: `95.3 vs 86.2 MB` (`+9.1 MB`); `r90_claims` 2T/4T/8T: `+0.4–0.5 MB`. | `4b10c67` kept ALL `K` worker blocks alive in `blocks: Vec<DirectSlotArena>` through `to_dag`, `rewrite`, `materialise`, and `avro`, then passed the entire `Vec` to `rayon::spawn(move || drop(blocks))` (vs PR #336 which drops each worker block synchronously during `merge` and defers only the single merged `Summary`). Also `ir_e2e_bench` did not measure full lifetime including drop completion. |
| **R5** | **2T scaling & cross-run drop contention** | `4b10c67` 2T dips on `r90_claims` (`8.49 vs 7.09ms`, `rows 4.25ms ≈ 1T 4.68ms`) and `c0_claims` (`485 vs 406ms`), while isolated recheck gave `6.25 vs 6.98ms` (`r90` 2T) and `426 vs 455ms` (`c0` 2T). | Deferred `rayon::spawn(move || drop(blocks))` occupied 1 of 2 Rayon worker threads during back-to-back runs, starving 2T `par_chunks`, compounded by un-interleaved batch runs in `run_pr336_qualify.py`. |

---

## 2. Frozen Five-Step Incremental Fix Plan (Priced Separately Before New Blind Corpora)

Each fix is implemented and priced **individually** on an ablation ladder (`V0=4b10c67 → V1 → V2 → V3 → V4 → V5`) measuring **both** caller wall (`return_ms`) **and** full-lifetime wall including drop drain (`full_ms`, `drop_ms`), `total_allocs`, `total_alloc_mb`, `peak_live_mb`, `peak_rss_mb`, and deterministic Callgrind (`Ir`, `D1m`, `DLm`, `Bm`):

### Step F1 — Streaming Per-Block Drop + Full-Lifetime Drop Accounting (`consumer.rs`, `ir_e2e_bench.rs`)
1. Drop each consumed worker block immediately inside `merge` (`for other in iter { acc.merge_from(&other); ... }`, dropping `other` at end of each loop iteration — identical peak-memory lifetime to PR #336!).
2. Instrument **both** `pr336_summary` and `DirectSlot_L1_only` with an explicit drop-completion latch (`DropLatch`: `Arc<(Mutex<bool>, Condvar)>` + `Instant`) inside `infer_exact_ir_timed` so `ir_e2e_bench` records:
   - `return_wall_ms` (time until schema returns),
   - `drop_drain_ms` (remaining wait until background drop finishes),
   - `full_wall_ms` (end-to-end wall **including complete drop**!),
   - `allocs`, `alloc_mb`, `peak_live_mb`, `peak_rss_mb` measured **after** drop drain completes!
3. Price **F1a (deferred single-`acc` `rayon::spawn(drop(acc))`, matching PR #336)** vs **F1b (synchronous `drop(acc)` right after `to_dag`, zero background thread contention at 2T)** directly on `return_ms`, `full_ms`, `peak_live_mb`, and `peak_rss_mb`, and freeze whichever strictly dominates!

### Step F2 — Wide Optional-Key Probes (`c6_ctor.rs`)
1. Remove `#[cold]` from `DirectSlotSink::key_miss` (keep only brand-new-key insertion `#[cold]`).
2. Keep `OF_TRY_SLOT` enabled across gaps within an object so advancing cursor `o.member_pos = (idx + 1) as u32` hits adjacent ordered runs (`opt_7->opt_8`, `opt_11->opt_12->opt_13`).
3. Replace 1-hit `OF_HAD_SLOT_HIT` with `slot_hits: u16` on `DirectOpenObj`: reset `wide_miss_streak = 0` ONLY when `(o.slot_hits as u32) * 4 >= o.member_pos` (≥ 25% direct-slot hit rate). Truly shuffled wide objects (`adv_shuffled_order`, ~4% hit rate) cleanly gate `OF_TRY_SLOT` off after 4 rows; ordered-with-gaps wide objects (`mixed`, ~45% hit rate) keep direct-slot hits active.

### Step F3 — Empty-Object & Container Fast Paths (`c6_ctor.rs`)
1. Add `req_need: u8` (`(64 - obj.req_mask.leading_zeros()) as u8`, zero struct growth in `DirectOpenObj`) + `OF_CLOSE_FAST_SKIP` flag (set in `open_object` iff `obj.initialized && obj.wide_table.is_none() && obj.req_wide.is_empty()`; cleared if `OF_IN_ORDER` clears).
2. Split `close_object` into a 3-line `#[inline(always)]` fast path (`if (o.flags & OF_CLOSE_FAST_SKIP) != 0 && o.member_pos >= o.req_need as u32 { return; }`) + `#[cold] close_object_cold(o)`.
3. Split `target_dynamic_node` (`#[inline(always)]` fast check + `#[cold] target_dynamic_node_slow`) and `ensure_obj` (`#[inline(always)]` fast check + `#[cold] alloc_obj_at`).
4. Skip reading `self.arena.wide_hits.len()` in `open_object` unless `OF_HAS_WIDE_REQ` is set.

### Step F4 — Intra-Row Giant-Churn Bailout (`c6_ctor.rs`, zero changes to `tape.rs`)
1. Add `bailed: bool` to `DirectSlotSink`.
2. Inside `#[cold] insert_new_container()` and `#[cold] insert_new_scalar()` (zero cost on hits!): check `if self.arena.has_copy_explosion()`; if true, set `self.bailed = true` and `self.target_child = 31` (`0b11111`).
3. In `number()` and `close_list()` (the two `Sink` methods returning `Result<(), Invalid>`): abort immediately with `Err(Invalid)` when `self.bailed` is true (cutting `churn_giant` row-0 work by ~`23×`, from ~`96k` equiv nodes down to `4096`!).
4. For all-string giant churn (zero numbers, zero lists): inside cold paths `key_miss`, `target_dynamic_node_slow`, `insert_new_container`, `insert_new_scalar`, if `self.bailed` is true, skip ALL allocations/slab pushes (returning `self.arena.root` / setting `target_child = 31`), and return `Err(Invalid)` from `ingest_row_text` if `sink.bailed` — zero hot-path instructions added to `open_object`, `key` hit, `record_scalar`, or `close_object`!

### Step F5 — 2T Scaling & Interleaved Full-Lifetime Harness Check (`consumer.rs`, `ir_e2e_bench.rs`)
1. Verify `2T` scaling (`r90_claims`, `c0_claims`, `r70_claims`, `s90_claims`, `mixed`) after F1–F4 with drained drops and interleaved rounds (`base / pr336 / ds` alternating per round!).
2. If any genuine `2T` bottleneck remains (separate from deferred-drop contention), diagnose and price it cleanly before locking the final candidate; otherwise keep the code minimal with zero unnecessary complexity.

---

## 3. Frozen Pass / Fail Guards (Zero Regressions Hidden by Averages)

**The integration candidate may be pushed ONLY IF EVERY SINGLE GUARD BELOW PASSES:**

1. **Hard Parity & Contract Guard (100% pass, zero exceptions):**
   - 100% byte-exact JSON Schema (`--no-avro`), Avro (`schema_hash`), and Arrow (`native_map = false & true`) parity across EVERY diagnostic, previous blind, and new blind corpus at EVERY tested thread count (`1T, 2T, 4T, 8T, 16T, 32T`).
   - All `exact_ir_parity` tests (incl. 2,600+ fuzz cases, Lean vectors, `processed_count`, forced maps, `debug`, `< 10` rows, `schema_uri = Some("NULL")`, intra-row numeric AND all-string giant churn, 32T small-block churn, `php_empties`) + 99/99 default `genson-core` unit tests pass.
   - `L2Q` untouched and separate; zero `unsafe`; zero new deps; zero default changes.

2. **Targeted 5-Regression Closure Guards (vs exact PR #336 `9a0a8cb`):**
   - **G1 (Wide optional-key probes):** `pr336_mixed` & `adv_shuffled_order`: `DirectSlot` `Ir <= PR #336 Ir`, `Bm <= PR #336 Bm * 1.02`, and `full_wall_ms <= PR #336 * 1.05 + 0.2ms` at 1T & 4T.
   - **G2 (Empty-object overhead):** `pr336_php_empties`: `DirectSlot` `Ir <= PR #336 Ir` (eliminating `+9.1% Ir`) and `full_wall_ms <= PR #336 * 1.05 + 0.2ms` at 1T & 4T.
   - **G3 (Intra-row giant-churn bailout):** `churn_giant`: `DirectSlot` `Ir <= PR #336 Ir * 0.95` (≥ 5% fewer instructions!), `full_wall_ms <= PR #336 * 1.00` at 1T & 4T, and `total_alloc_mb <= PR #336`.
   - **G4 (2T scaling):** On `wd_r90_claims`, `wd_c0_claims`, `blind_r70_claims`, `blind_s90_claims`: `2T` `full_wall_ms <= PR #336 * 1.05 + 0.3ms`.
   - **G5 (Full deferred-drop lifetime & peak memory):** Across **EVERY** workload × thread count in BOTH diagnostic AND new blind suites:
     - `DirectSlot` `peak_live_mb <= PR #336 peak_live_mb + 0.5 MB` (eliminating the `+62.1 MB` `churn_leaves` and `+9.1 MB` `text_few` regressions).
     - `DirectSlot` `peak_rss_mb <= PR #336 peak_rss_mb * 1.05 + 3.0 MB`.
     - `DirectSlot` `total_alloc_mb <= PR #336 total_alloc_mb + 0.2 MB` (on all corpora with `alloc_mb >= 0.5 MB`).

3. **Worst-Case Per-Cell Guard on ALL New Blind Corpora (No Regressions Hidden by Averages):**
   - **Zero false bails (`fb = .`)** on all non-churn new blind corpora; **100% bailout (`fb = Y`)** on `nb_giant_churn_strings`, `nb_giant_churn_mixed_late`, and 4T–32T `small_block_churn_500`.
   - **Deterministic `Ir` guard:** On **EVERY** new blind Callgrind slice, `DirectSlot Ir <= PR #336 Ir` (zero `Ir` regressions!).
   - **Per-cell full-lifetime wall guard:** On **EVERY INDIVIDUAL `(new_blind_workload, T)` cell** (interleaved multi-round medians, full lifetime including drops!), `DirectSlot full_wall_ms <= PR #336 full_wall_ms * 1.08 + 0.3ms` (zero >8% wall regressions hidden behind an average!), AND overall new-blind geomean strictly `< 1.00` vs PR #336.

---

## 4. Locked New Blind Corpora Matrix (Untouched Until Fixes Are Frozen)

### A. Untouched Wikidata Parquet Columns (`bench-data/`, never benchmarked before)
1. `nb_r30_labels` (`r30.parquet`, `labels`, `map_labels`, 1T/4T)
2. `nb_r30_sitelinks` (`r30.parquet`, `sitelinks`, `sitelinks_unforced`, 1T/4T)
3. `nb_r50_labels` (`r50.parquet`, `labels`, `map_labels`, 1T/4T)
4. `nb_r50_sitelinks` (`r50.parquet`, `sitelinks`, `sitelinks_unforced`, 1T/4T)
5. `nb_r70_descriptions` (`r70.parquet`, `descriptions`, `map_descriptions`, 1T/4T)
6. `nb_r70_sitelinks` (`r70.parquet`, `sitelinks`, `sitelinks_unforced`, 1T/4T)
7. `nb_s30_labels` (`s30.parquet`, `labels`, `map_labels`, 1T/4T)
8. `nb_s70_sitelinks` (`s70.parquet`, `sitelinks`, `sitelinks_unforced`, 1T/4T)
9. `nb_s90_descriptions` (`s90.parquet`, `descriptions`, `map_descriptions`, 1T/4T)

### B. Brand-New Adversarial & Structural Blind Synthetics (Generated Only After Fixes Lock)
10. `nb_wide_sparse_50` (4,000 rows, 50 ascending optional keys with 30% presence + gaps; 1T/2T/4T)
11. `nb_wide_shuffled_40` (4,000 rows, 40 uniformly shuffled keys per row; 1T/2T/4T)
12. `nb_nested_empties_mix` (8,000 rows, nested arrays of `{}`/`[]`/2-field objects with cross-row `{}` vs `[]`; 1T/4T)
13. `nb_giant_churn_strings` (12 rows × ~1.2 MB all-string 30-field unique-key churn — zero numbers, zero lists!; 1T/4T)
14. `nb_giant_churn_mixed_late` (20 clean rows + 8 × 1 MB giant numeric/mixed unique-key churn rows; 1T/4T)
15. `nb_wide_req_80_drift` (3,000 rows, 80 keys with `req_wide` > 64, 10 required + 70 drifting optional keys; 1T/4T)
16. `nb_deep_escape_unions` (4,000 rows, depth-5 escaped Unicode keys, numeric promotion, null/absent & mixed unions; 1T/4T)
