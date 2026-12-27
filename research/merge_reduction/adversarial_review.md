# Independent Adversarial Review & Held-Out Evaluation — Checkpoint M-C2 (`9feb4328`)

**Reviewer:** Peer 3 (Independent Adversarial Reviewer & Held-Out Evaluator)  
**Target commit:** `9feb432866ccf3574c4369d9d9d2efd5cf88ff2e` (`research/perf-swarm-5-cost-model`)  
**Selected mechanism:** `S1_in_place_summary` (opt-in `--features in-place-summary`)  
**Scope:** Strictly read-only on `genson-core/`, `Cargo.lock`, `research/interface/`, `research/distillate/results/`, `research/lean_interface/`, and `docs/journal/2026-12-26-cost-model*`.

## Verdict: **`APPROVE_WITH_NOTES`**

`S1_in_place_summary` is safe, sound, zero-`unsafe`, strictly opt-in, and preserves bit-for-bit JSON Schema and Avro Schema parity across **611/611** adversarial differential fuzz cases and **12/12 + 3/3 `S4a`** held-out workloads (0 mismatches). On the 11 blind held-out workloads it wins **11/11** on 4T wall clock (`1.05x–3.37x`), total allocations (`-25.7%` to `-98.4%`), and allocation bytes (`-17.3%` to `-96.1%`), while declining cleanly on the M1 non-interference control (`cal_c0_sitelinks_infer`).

Approval carries explicit notes (not blockers) covering:
1. A real `write_schema` Callgrind regression (`3.13x`) and `+10.0%` `peak_live_bytes` regression on `ho_adversarial_map_churn`.
2. A **harness methodology flaw** affecting Callgrind `Ir`/`D1m`/`DLm` across both training and held-out runs (`phase::rows` and `baseline`'s `absorb_deferred` execute on Rayon worker thread #2, excluded by per-thread `--toggle-collect=*infer_window*`).
3. Slight 1T wall regressions (`0.96x`) on `val_b1_nested_infer` and `ho_b1_heavy_skew`, and minor `+1.2%` peak / `+5.8%` HWM increases on `ho_b1_heavy_skew`.
4. Intentional `processed_count` semantic difference (`non_empty_rows` vs distinct-schema-hash count) on non-forced workloads.

---

## 1. Freeze & Invariant Hash Audit

### `research/merge_reduction/candidate_freeze.json` — **9/9 PASS**

| Artifact | Expected prefix | Actual prefix | Status |
|---|---|---|---|
| `genson-core/src/genson_rs/summary.rs` | `e9a4284ec9ba` | `e9a4284ec9ba` | PASS |
| `genson-core/src/schema.rs` | `495be8430999` | `495be8430999` | PASS |
| `genson-core/Cargo.toml` | `55afe74d7a12` | `55afe74d7a12` | PASS |
| `genson-core/src/genson_rs/merge_research.rs` | `2ec4eb4ae031` | `2ec4eb4ae031` | PASS |
| `genson-core/tests/in_place_summary_parity.rs` | `082257aa2190` | `082257aa2190` | PASS |
| `research/merge_reduction/lean/InPlaceMerge.lean` | `4cd90280778e` | `4cd90280778e` | PASS |
| `/tmp/merge-bench-rel` | `ad5fd81415fb` | `ad5fd81415fb` | PASS |
| `/tmp/merge-bench-alloc` | `673f76e7adc0` | `673f76e7adc0` | PASS |
| `/tmp/merge-bench-cg` | `9500010bf9b8` | `9500010bf9b8` | PASS |

### `research/interface/freeze_receipt.json` (`v2.1.0-cfar`) — **5/5 PASS**

| Receipt key | Matched file | SHA-256 prefix | Status |
|---|---|---|---|
| `manifest_sha256` | `research/interface/manifest.json` | `e0a3c1fa1cc7` | PASS |
| `frozen_physics_sha256` | `research/interface/frozen_physics.json` | `6f5fdbb7fcb0` | PASS |
| `core_audit_sha256` | `research/interface/results/core_audit.json` | `29add7fcb884` | PASS |
| `probe_vm_sha256` | `research/distillate/results/probe-vm.tsv` | `976ba7b4e89c` | PASS |
| `probe_smt_alloc_sha256` | `research/distillate/results/probe-smt-alloc.json` | `39a2a6be90a3` | PASS |

---

## 2. Independent Code Audit

- **`unsafe` count:** **0** non-comment occurrences of `unsafe` in `summary.rs`, `schema.rs`, and `merge_research.rs`.
- **Feature isolation:** `summary` module and fast path in `infer_json_schema_from_strings_by` are strictly gated behind `#[cfg(feature = "in-place-summary")]`; research arms (`S1P`/`S2`/`S3`/`S4a`) and `infer_baseline_bypass` are gated behind `#[cfg(feature = "merge-research")]`. Default `genson-core` behavior is completely untouched.
- **External dependencies:** **0** new crates added to `genson-core/Cargo.toml`.
- **Lean proof hygiene:** Zero code-level `sorry`, `admit`, `native_decide`, or `axiom` in `research/merge_reduction/lean/InPlaceMerge.lean` (only line 10 doc-comment mention).
- **Correctness invariant checks:**
  - `req_wide` + `epoch` / `epoch_stamps`: `next_epoch` resizes `epoch_stamps` when `max_wide_idx` grows and zeroes on `u32::MAX -> 0 -> 1` wrap-around. `req_wide` is populated only while `!was_initialized` in strictly increasing `idx` order, so `binary_search` in `merge_obj` remains valid after every `retain`. Shared `wide_hits` stack is properly scoped via `wide_start` + `truncate` across nested wide objects and `merge_obj` calls.
  - `FlatKeys`: Hash collisions are resolved by exact byte slice equality plus linear probing. Positional `last_keys` cache checks full byte equality.
  - `compound_order` (`ORD_OBJ_ARR` / `ORD_ARR_OBJ`) & `row_new_empty_obj`: Single-row bare `{}` + `[...]` falls back via `Err(Invalid)` in `close_list`. Cross-row ordering matches `SchemaNode::schema_order` (non-bare strategies in first-seen order, bare types sorted alphabetically).
  - `to_dag` & `schema_uri`: Exact keyword order (`$schema` first when present, then `properties`, optional sorted `required`, `type`). `schema_uri` mapping (`Some("AUTO")` -> `http://json-schema.org/schema#`, `Some("NULL") | None` -> `None`, `Some(u)` -> `Some(u)`) matches `SchemaBuilder::new` + `emitted_schema_uri`.
  - `wrap_root`: Non-NDJSON `wrap_root` containing `{` or `}` declines cleanly (`return None`), matching `interned.rs`.
  - `force_field_types = "map"`: Explicitly declined in both `schema.rs` (`!config.force_field_types.values().any(|t| t == "map")`) and `merge_research.rs`.
  - `processed_count`: Reports `non_empty_rows` (matching sequential `genson-core`) instead of `process_json_strings_interned`'s distinct-schema-hash count (e.g., 20 identical rows report `baseline=1` vs `S1=20`). Declining workloads (`force_field_types = "map"`) match `baseline`'s `processed_count` exactly.

### Non-Blocking Hardening / Optimization Notes

1. **Redundant UTF-8 re-validation in `FlatKeys::key_str`:** `summary.rs:93` calls `std::str::from_utf8(...)` on every key during `to_dag` (`263,179 Ir` on `ho_adversarial_map_churn` head-200). Validated slices are guaranteed UTF-8 at insertion time (could be eliminated without `unsafe` or hoisted/cached if needed).
2. **Unmemoized `node_to_dag` on high-cardinality dynamic maps:** On `ho_adversarial_map_churn` (head-200), `node_to_dag` emits `3,144` dynamic `d_*` objects (`9,429` calls, `6,288` `Dag::object_from` calls = `1.54M Ir` vs `baseline`'s `0.38M Ir`, total `write_schema = 6.28M Ir` vs `2.01M Ir`).
3. **Unmemoized `node_is_mixed` traversal in `close_list`:** `summary.rs:376-392` recursively traverses `l.items_node` on every `LONG_LIST >= 10` close. Because block accumulation is monotone, it is strictly conservative (never misses a fallback), but a large non-mixed subtree with many `LONG_LIST`s would re-traverse repeatedly. Caching a `has_mixed` bit on `SumNode` would prevent worst-case quadratic behavior.
4. **Error-path scratch hygiene:** If `add_row` fails mid-row inside `number()` or `close_list()`, `wide_hits` is not truncated. Safe in `infer_summary_to_dag` (which drops the entire block on `Err`), though worth clearing in `add_row` for reuse safety (e.g., `bench_ctor_in_place_summary`).
5. **Theoretical `u32` capacity limits:** `FlatKeys::offs`, `KeyId`, `NodeId`, and `ObjId` use `u32` (4 GiB total distinct key bytes / ~4B nodes).
6. **Pre-existing baseline panics (not introduced by M-C2):** Bare JSON scalars with `ignore_outer_array = true` panic at `genson_rs/mod.rs:201` (`data[0]` on empty slice), and invalid JSON (e.g. lone surrogates, raw control chars) panics at `genson_rs/mod.rs:54:49` (`simd_json::to_tape(...).unwrap()`). Both are caught identically by `catch_unwind` in baseline and candidate.

---

## 3. Adversarial Differential Fuzzing Results

Executed in an isolated temporary crate (`/tmp/adv_peer3`, deleted after run; zero edits to `genson-core/`), comparing BOTH `run_infer_arm("S1_in_place_summary", ...)` AND public `infer_json_schema_from_strings` (`GENSON_PARALLEL=1`) against `run_infer_arm("baseline", ...)` at 1T and 4T:

- **Total cases:** **611** (111 targeted edge cases + 500 randomized deep/wide/escaped/multi-config corpora)
- **Parity / error mismatches:** **0**
- **Panics in `summary.rs` / `schema.rs` / `merge_research.rs`:** **0** (verified via panic-location scan: 1,435 hits at `mod.rs:201:5`, 67 hits at `mod.rs:54:49`, both pre-existing and caught by `catch_unwind`).
- **Categories covered:**
  - Wide objects (150–300 keys) across 16–20 rows with `req_wide` evictions, reversed keys across blocks, duplicate keys at `>= 64`, strictly growing `max_wide_idx`, `64->65` & `65->64` boundaries, and nested 150-in-150 wide objects (shared `wide_hits` stack).
  - Deep nesting (depth 9) alternating objects/arrays/scalars/`{}`/`[]`, `LONG_LIST >= 10` with nested mixed `{}` + `[1]`, two-row `long_empty_then_short_arr` / reverse, duplicate-key `{}` + `[1]` + `{"z": 1}`, distinct-row `{}` / `[1]` / `{"z": 1}` in all permutations.
  - Duplicate keys with numeric edge cases (`1`/`1.5`, `1.5`/`1`, `1`/`1.0`, `1`/`1e5`, `±99999999999999999999999`, `i64::MAX`/`+1`, `u64::MAX`/`+1`, `0`/`-0`, `0.0`/`-0.0`, `1e-400`, `1e400`).
  - Special keys/strings: `\u0000`, `\u0001..\u001f`, valid surrogate pairs (`\uD83D\uDE00`), lone high/low/reversed surrogates, raw tab/NUL, quotes, backslashes, multibyte UTF-8 (`🚀`, `日本語`, `مرحبا`, `e\u0301`), colliding escaped vs plain keys (`"a"` vs `"\u0061"`), `"{}"`/`"[]"`, empty/space keys (JSON & Avro).
  - `force_field_types`: `"map"` alone (exact `processed_count` match verified), `"map"` + `"record"` (exact `processed_count` match verified), `"record"` + `force_parent_field_types` + `no_unify` + `force_scalar_promotion` (JSON & Avro), `map_max_required_keys = Some(0/1/2)/None`.
  - `wrap_root` (`Some("w")`, `Some("")`, `Some("a{b}")`, `Some("x}y")`, `Some("q\"z")`, `Some("a\\b")`, `None`) × `delimiter` (`None`, `Some(b'\n')`) over empty strings, whitespace, multi-line strings, scalars, arrays, and objects.
  - `max_builders = Some(1/2/5/100)/None` × `ignore_outer_array = false/true` × `schema_uri = None/Some("NULL")/Some("AUTO")/Some("https://example.com/s#")`.
  - Explicit `processed_count` check on 20 identical rows: `baseline = 1`, `S1_in_place_summary = 20`.

---

## 4. Blind 11-Workload Held-Out Evaluation + M1 Control + 3 `S4a` Negative Controls

Executed via [run_heldout_eval.py](file:///home/antigravity/lmmx/polars-genson/research/merge_reduction/run_heldout_eval.py) using **only** the frozen binaries (`/tmp/merge-bench-rel`, `/tmp/merge-bench-alloc`, `/tmp/merge-bench-cg`).  
Saved outputs: [heldout_evaluation.json](file:///home/antigravity/lmmx/polars-genson/research/merge_reduction/results/heldout_evaluation.json) and [heldout_evaluation.tsv](file:///home/antigravity/lmmx/polars-genson/research/merge_reduction/results/heldout_evaluation.tsv).

- **Parity hash note:** The frozen `/tmp/merge-bench-rel --hash` binary computes **64-bit `xxh64`** (16 hex chars) over the exact serialized JSON / Avro schema string (key order included). All 12 workloads × {1T, 4T} × {JSON, Avro} + 3 `S4a` controls passed (**0 mismatches**).
- **Timing protocol:** ABBA-interleaved fresh-process runs (`--runs 1` per process; 3 pairs = 6 runs/thread-count on `val_s30_claims_infer`, `val_pp_claims_infer`, `cal_c0_sitelinks_infer`; 5 pairs = 10 runs/thread-count on the remaining 9 workloads). `VmHWM` is taken from uncontaminated single-run fresh 4T processes.
- **Callgrind note:** `RAYON_NUM_THREADS=1` was set on every Callgrind run, and `infer_window` presence was verified in every trace. On `ho_s30_labels_infer` (`S1`) and `ho_r50_labels_infer` (`S1`), real non-stub instruction counts legitimately dropped below 100k (`98,385 Ir` and `97,417 Ir`, respectively; verified full `infer_window → infer_summary_to_dag → merge_from → node_to_dag → to_avro_schema` traces). All `baseline` traces exceeded `100,000 Ir`.

### Main Comparison (`S1_in_place_summary` vs `baseline`)

| Workload | Kind | Rows | Parity | `pc` (`A→B`) | `Ir` Δ* | `D1m` Δ* | `DLm` Δ* | Allocs `A→B` (Δ) | Alloc MB `A→B` (Δ) | Peak MB `A→B` (Δ) | 1T med ms `A→B` (x) | 4T med ms `A→B` (x) | `VmHWM` 4T MB `A→B` (Δ) |
|---|---|---:|:---:|:---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| `val_s30_claims_infer` | heldout | 7,301 | PASS | 4133→7301 | -1.5% | -9.5% | +2.8% | 365,996→18,701 (-94.9%) | 36.51→4.32 (-88.2%) | 223.28→214.63 (-3.9%) | 861.43→799.36 (1.08x) | 242.24→231.26 (1.05x) | 598.5→597.5 (-0.2%) |
| `val_pp_claims_infer` | heldout | 30 | PASS | 30→30 | -3.4% | -19.2% | -66.3% | 3,159,329→1,055,113 (-66.6%) | 566.20→280.59 (-50.4%) | 340.59→154.05 (-54.8%) | 1128.25→659.45 (1.71x) | 560.81→423.34 (1.32x) | 426.4→325.8 (-23.6%) |
| `val_r50_desc_infer` | heldout | 7,000 | PASS | 396→7000 | -34.7% | -35.1% | -28.0% | 53,511→1,295 (-97.6%) | 5.20→0.54 (-89.6%) | 3.96→2.54 (-36.0%) | 10.47→5.80 (1.80x) | 4.85→2.31 (2.10x) | 34.9→26.8 (-23.0%) |
| `val_b1_nested_infer` | heldout | 8,000 | PASS | 4→8000 | -26.9% | -19.6% | -7.4% | 5,279→851 (-83.9%) | 0.70→0.16 (-77.2%) | 5.93→5.62 (-5.1%) | 30.36→31.79 (**0.96x**) | 13.51→9.68 (1.40x) | 22.3→20.7 (-6.9%) |
| `ho_s30_labels_infer` | heldout | 7,301 | PASS | 20→7301 | -21.2% | -18.3% | -11.3% | 18,545→448 (-97.6%) | 0.70→0.13 (-81.8%) | 2.14→1.87 (-12.6%) | 3.60→2.45 (1.47x) | 1.81→1.32 (1.37x) | 22.9→22.9 (+0.2%) |
| `ho_s30_desc_infer` | heldout | 7,301 | PASS | 137→7301 | -39.0% | -50.3% | -47.1% | 33,463→916 (-97.3%) | 5.48→0.28 (-94.9%) | 18.07→16.72 (-7.5%) | 41.65→36.23 (1.15x) | 13.79→10.71 (1.29x) | 64.9→56.8 (-12.4%) |
| `ho_r50_labels_infer` | heldout | 7,000 | PASS | 403→7000 | -30.9% | -33.1% | -28.3% | 48,243→1,121 (-97.7%) | 2.60→0.29 (-89.0%) | 1.90→1.10 (-42.1%) | 6.49→2.80 (2.31x) | 3.69→1.49 (2.47x) | 28.8→20.7 (-28.1%) |
| `ho_adversarial_map_churn` | heldout | 1,500 | PASS | 1500→1500 | **+147.3%** | **+126.8%** | **+111.3%** | 161,352→45,008 (-72.1%) | 21.65→17.90 (-17.3%) | 9.67→10.64 (**+10.0%**) | 29.82→22.36 (1.33x) | 16.92→13.62 (1.24x) | 49.2→46.7 (-5.2%) |
| `ho_github_events` | heldout | 20,000 | PASS | 147→20000 | -31.0% | -30.4% | -11.3% | 60,876→3,377 (-94.5%) | 6.22→0.32 (-94.9%) | 11.02→8.72 (-20.8%) | 42.78→39.42 (1.09x) | 14.50→11.49 (1.26x) | 33.2→24.7 (-25.5%) |
| `ho_b1_mixed_records` | heldout | 3,000 | PASS | 2977→3000 | -59.4% | -63.7% | -45.6% | 127,174→1,989 (-98.4%) | 9.69→0.38 (-96.1%) | 4.54→1.78 (-60.7%) | 21.08→9.24 (2.28x) | 9.71→2.88 (3.37x) | 31.2→16.7 (-46.4%) |
| `ho_b1_heavy_skew` | heldout | 4,000 | PASS | 96→4000 | -0.3% | -2.5% | +0.3% | 42,391→31,517 (-25.7%) | 4.95→2.96 (-40.2%) | 2.57→2.60 (**+1.2%**) | 11.65→12.10 (**0.96x**) | 8.56→7.40 (1.16x) | 27.1→28.7 (**+5.8%**) |
| **`cal_c0_sitelinks_infer`** | **M1 ctrl** | 10,000 | PASS | **5→5** | -0.0% | -0.6% | +0.7% | 30,072,292→30,072,292 (**+0.0%**) | 4129.98→4129.98 (**+0.0%**) | 58.01→57.13 (-1.5%) | 2536.99→2579.26 (0.98x) | 755.86→751.61 (1.01x) | 107.0→105.2 (-1.7%) |

*\*See Callgrind methodology caveat below: `Ir`/`D1m`/`DLm` capture main-thread phases only (`merge`/`write_schema`/`rewrite`/`materialise`/`reorder`/`avro`), excluding Rayon worker-thread `phase::rows` (and `baseline`'s `absorb_deferred`).*

### Out-of-Sample Negative Controls (`S4a_per_row_tree_merge`)

| Workload | Parity | `Ir`* | Allocs (vs `S1` / `base`) | Alloc MB (vs `S1` / `base`) | Peak MB | 1T ms (vs `S1`) | 4T ms (vs `S1`) | `VmHWM` 4T MB |
|---|:---:|---:|---:|---:|---:|---:|---:|---:|
| `val_s30_claims_infer` | PASS | 3,465,397 | 1,710,956 (**91.5x** / 4.68x) | 545.78 (**126.3x** / 14.95x) | 515.82 | 1706.69 (**2.14x slower**) | 303.88 (**1.31x slower**) | 668.6 |
| `ho_github_events` | PASS | 1,309,156 | 393,705 (**116.6x** / 6.47x) | 144.28 (**450.9x** / 23.20x) | 138.70 | 1040.54 (**26.40x slower**) | 48.97 (**4.26x slower**) | 159.9 |
| `ho_adversarial_map_churn` | PASS | 9,068,887 | 170,482 (**3.79x** / 1.06x) | 61.75 (**3.45x** / 2.85x) | 19.14 | 38.32 (**1.71x slower**) | 17.64 (**1.30x slower**) | 57.8 |

All three out-of-sample negative controls confirm Lean's `per_row_tree_merge_more_work_than_block_fold`: per-row arena construction + binary tree merge multiplies allocation count by `3.8x–116.6x`, churn by `3.5x–450.9x`, and 4T wall time by `1.30x–4.26x` relative to `S1_in_place_summary`.

---

## 5. Honest Assessment: Pre-Registered Expectations vs Actuals

1. **Confirmed wins:** Non-forced Wikidata `labels`/`descriptions`, `ho_github_events`, and `ho_b1_mixed_records` hit `-94.5%` to `-98.4%` allocs and `1.26x–3.37x` 4T speedups.
2. **Confirmed M1 non-interference:** `cal_c0_sitelinks_infer` matched baseline identically on schema hash, `processed_count` (`5`), total allocs (`30,072,292`), and alloc bytes (`4,129.98 MB`), with wall times within noise (`0.98x` 1T / `1.01x` 4T).
3. **Confirmed crossover risk — `ho_adversarial_map_churn`:**
   - Callgrind `Ir` regressed `+147.3%` (`4.36M → 10.79M`), `D1m +126.8%`, `DLm +111.3%`, and `peak_live_bytes` rose `+10.0%` (`9.67 → 10.64 MB`).
   - `callgrind_annotate` isolates the cause:
     - `write_schema`: `6,278,791 Ir` vs `baseline`'s `2,005,385 Ir` (**`3.13x`**) — `node_to_dag` emits all `3,144` dynamic `d_*` entries (`6,288` `Dag::object_from` calls = `1.54M Ir` vs `0.38M Ir`, plus `263k Ir` in `from_utf8`).
     - `merge`: `3,879,477 Ir` on the main thread vs `baseline`'s `357,513 Ir` (**`10.85x`** in Callgrind, because `S1::merge_from` is sequential on the main thread whereas `baseline::absorb_deferred` runs on a Rayon worker thread excluded by Callgrind).
   - End-to-end at full 1,500 rows (all threads, all phases), `S1` still wins: `allocs -72.1%`, `MB -17.3%`, `1T 1.33x`, `4T 1.24x`, `HWM_4T -5.2%`.
4. **Confirmed lexer-bound crossover — `val_b1_nested_infer`:** `1T wall` dipped slightly to `0.96x` (`30.36 → 31.79 ms`) while `4T wall` improved `1.40x` (`13.51 → 9.68 ms`) and allocs dropped `-83.9%`.
5. **Under-predicted / mixed — `ho_b1_heavy_skew`:** With a 27.2 KB JSON / 41.1 KB Avro output schema across 96 distinct row shapes, output emission dominates: allocs dropped only `-25.7%`, `1T` was `0.96x`, `peak_live` rose `+1.2%`, and `HWM_4T` rose `+5.8%`, though `4T` still won `1.16x` and MB dropped `-40.2%`.
6. **Mixed — `val_s30_claims_infer`:** Allocs fell `-94.9%` (`365,996 → 18,701`) and MB `-88.2%`, yet wall speedups were modest (`1.08x` 1T, `1.05x` 4T) and `DLm` rose `+2.8%`.
7. **Better than expected — `val_pp_claims_infer`:** Despite only 30 rows, `S1` beat baseline substantially: `DLm -66.3%`, `peak_live -54.8%` (`340.6 → 154.1 MB`), `HWM_4T -23.6%` (`426.4 → 325.8 MB`), `1T 1.71x`, `4T 1.32x`. Remaining allocs are dominated by shared `OnDag::rewrite_objects` (`878,302 / 1,055,113 = 83.2%`).
8. **Critical Callgrind harness finding:** In `merge_bench` with `RAYON_NUM_THREADS=1`, Valgrind Callgrind's `--collect-atstart=no --toggle-collect=*infer_window*` toggles collection only on the main thread, so `phase::rows` (only `1,971–3,409 Ir` = `0.02%–0.09%` of total) and `baseline`'s `absorb_deferred` execute uncounted on Rayon's worker thread. Future checkpoints should invoke a direct single-threaded path without Rayon dispatch (or aggregate all thread files) before using Callgrind `Ir` to rank constructor-heavy arms.
