# Independent Read-Only Review Log (`Gate G5` — `CP4`)

**Branch:** `research/storage-organisations` (base `master@ae35c7a083bca502cd70203b94f80daa5fc5581a`)
**Frozen gates SHA-256:** `ee5ea08249c487fd54df96fa2b6146e1242faf9e49fc20c28183ebc8f35d9136` (verified unchanged)

---

## Round 1 Audit (Fresh Read-Only Subagent at `CP3 / 9116467`)

**Verdict:** **BLOCKED** — `5` blocking findings (`B1..B5`), `10` non-blocking/minor findings.

### Blocking Findings & Exact Resolutions

| ID | Location | Finding | Resolution & Verification |
| :--- | :--- | :--- | :--- |
| **`B1a`** | [`dyn_col.rs`](../../genson-core/src/storage_org/dyn_col.rs) | Unforced heuristic map hint (`forced == false`) from the 8-row probe streamed arbitrary nested objects into `DynNode::Map`, losing per-key schemas when a later key introduced heterogeneous nested fields (e.g. `{"a":{"x":1},"b":{"x":2,"y":"hi"}}` under `unify_maps = false`, which `OnDag::same` must keep as a Record). | Restricted `MapHintNode::Map` to (a) plain non-null scalars or (b) flat non-null Records of `<= 64` required plain non-null scalars (e.g. Wikidata `labels: Map<{language, value}>`) when `!unify_maps`, enforcing **exact per-entry schema invariance** inside `ingest_dyn_map` and exact cross-block equality (`exact_unforced_map_val_eq`) in `DynSchema::Map::merge_from`. Verified by `audit_B1a_*` while preserving `blocks_fallback == 0` on `real_labels_pq`. |
| **`B1b`** | [`dyn_col.rs`](../../genson-core/src/storage_org/dyn_col.rs) | Cross-block merge of `DynSchema::Map` unconditionally widened `Int` + `Float` under `unify_maps = false`, violating `OnDag::same(integer, number) == false`. | Guarded `DynSchema::Map::merge_from` with `exact_unforced_map_val_eq`; any cross-block type/field mismatch returns `false` and delegates cleanly to `run_direct_pipe`. Verified by `audit_B1b_cross_block_int_float_unforced_map`. |
| **`B1c`** | [`dyn_col.rs`](../../genson-core/src/storage_org/dyn_col.rs) | Hybrid fast+fallback block schema merge fed `DynSchema::Map` (`additionalProperties`) into `SchemaBuilder::add_schema`, which cannot merge `additionalProperties` with a fallback block's `properties` when a heuristic map reverts to a Record. | Added `DynSchema::has_any_map()` check: whenever any fast block streamed a `DynNode::Map` and any sibling block fell back (or cross-block merge failed), `run_dyn_col_one_pass` delegates cleanly to `run_direct_pipe`. Verified by `audit_B1c_hybrid_heuristic_map_fallback` and forced-map variant. |
| **`B2`** | [`spec_decode.rs`](../../genson-core/src/storage_org/spec_decode.rs) | `SpecInferDecode` (`Org 2`) only checked `map_max_required_keys` at root level and only checked `required` count drops on existing fields; a nested object becoming a map (`SE-4` at depth > 0) or a prefix `required` key disappearing at depth > 0 could miss an `OnDag` map rewrite. | Added `may_be_map` tracking across all nested `SpecRecord`s (`subtree_schema_changed` + nested `map_max_required_keys` check); any nested threshold crossing aborts cleanly to `run_direct_pipe`. Verified by `audit_B2a_spec_absent_equalizes_to_map` and `audit_B2b_spec_null_equalizes_to_map`. |
| **`B3`** | [`dyn_col.rs`](../../genson-core/src/storage_org/dyn_col.rs) | Non-nullable child `DirectNode::Record { optional: false }` inside an optional/all-null parent `Struct` emitted `nulls: None` instead of inheriting the parent's `NullBuffer` (Arrow spec / `Org 0a` parity on all-`None` blocks). | Threaded `parent_nulls: Option<&NullBuffer>` through `reconcile_node` and `new_null_for_target` so non-nullable child Records inherit exact `parent_nulls`. Verified by `audit_B3_all_none_block_non_nullable_record` and `fuzz_seed_24`. |
| **`B4a`** | [`dyn_col.rs`](../../genson-core/src/storage_org/dyn_col.rs), [`shared_tape.rs`](../../genson-core/src/storage_org/shared_tape.rs) | `FastScanner` / `SharedTape` parsed `"-0"` as `i64(0)`, whereas shipped `genson_rs` / `serde_json` (`Org 0a`) classifies `"-0"` as integer during interned inference but `serde_json` parses `"-0"` as `f64(-0.0)` (`is_i64() == false` -> `null` in `Int64`). | Guarded `"-0"` in both `dyn_col.rs` (`ingest_dyn_value`) and `shared_tape.rs` (`ingest_tok_into_schema`) to bail cleanly to exact fallback. Verified by `audit_B4a_neg_zero_int` across all 6 orgs. |
| **`B4b`** | [`dyn_col.rs`](../../genson-core/src/storage_org/dyn_col.rs), [`shared_tape.rs`](../../genson-core/src/storage_org/shared_tape.rs) | All-`None` input (`&[None, None]`) returned an empty `StructArray` instead of matching `Org 0a`'s error / fallback path. | Guarded `!rows.iter().any(|r| r.is_some())` in both `run_dyn_col_one_pass` and `run_shared_tape` to delegate to `run_direct_pipe`. Verified by `audit_B4b_all_none`. |
| **`B4c`** | [`dyn_col.rs`](../../genson-core/src/storage_org/dyn_col.rs), [`spec_decode.rs`](../../genson-core/src/storage_org/spec_decode.rs), [`shared_tape.rs`](../../genson-core/src/storage_org/shared_tape.rs) | Mismatched `infer_cfg.wrap_root != norm_cfg.wrap_root` silently used `infer_cfg.wrap_root` during fast-path ingestion. | Guarded `infer_cfg.wrap_root != norm_cfg.wrap_root` in all three fast paths to delegate cleanly to `run_direct_pipe`. Verified by `audit_B4c_mismatched_wrap_root`. |
| **`B5`** | [`genson-core/Cargo.toml`](../../genson-core/Cargo.toml) | `cargo check -p genson-core --all-targets` failed under default features because `examples/storage_org_bench.rs` lacked `required-features = ["storage-org"]`. | Added `[[example]] name = "storage_org_bench" required-features = ["storage-org"]`. Verified `cargo check -p genson-core --all-targets` passes cleanly under default features. |

### Non-Blocking / Minor Findings Resolved

1. **Aligned `SE-9` in [`check_effects.py`](check_effects.py) with [`STORAGE-EFFECTS.md`](STORAGE-EFFECTS.md):** `SE-9` tests `unify_maps = true` (`N = 60` mixed values) while routed work-distributivity is kept as `WD-1`; added `SE-9_unify_maps_n60` end-to-end Rust parity test in [`storage_org_parity.rs`](../../genson-core/tests/storage_org_parity.rs) and updated [`STORAGE-EFFECTS.md`](STORAGE-EFFECTS.md) §4.2.
2. **Exact receipt ranges corrected:** Fixed held-out `4T VmHWM` range (`-8.4%` to `-39.0%` in [`DECISION-JOURNAL.md`](DECISION-JOURNAL.md)), adverse workload delta ordering (`-8.4%, -34.9%, -21.3%` vs `0a`, `-3.9%, -18.9%, +4.2%` vs `0b`), `Org 4` `1.60×–3.91×` workload count (`11/17` with the other `6/17` explicitly listed), `DECISION-JOURNAL.md` wide alloc overhead (`+58.6%..+141.0%`), `ITERATION-2.md` `Org 1` R1 range (`-16.6%` to `-20.5%`), `Org 2` R4 early-abort `syn_optional_drift_20k` disclosure, `SE-1..SE-9` reference, and `ho_wide_collision_400` `Org 4` heap ratio (`1.09×`).
3. **Honest `G1` accounting:** Reported `G1` `Ir` as **`7/8`** R1/R2/R3 workloads (including `real_x1818_l12_def` in R3 per `PRICING-AND-GATES.md:51`).
4. **Compile-time `record-avro` baseline disclosure:** Explicitly documented in [`ITERATION-1.md`](ITERATION-1.md), [`ITERATION-2.md`](ITERATION-2.md), and [`DECISION-JOURNAL.md`](DECISION-JOURNAL.md) that the single `storage_org_bench` binary built with `--features storage-org,record-avro` runs `Org 0a` as a conservative `Tape + record-avro` comparator.
5. **Gate labels & `G3` wall rounds nuance:** Fixed `Gate G2` -> `Gate G3`/`G4` label in [`ITERATION-1.md`](ITERATION-1.md) and explicitly noted `9` samples/cell (`3` outer interleaved processes × `3` inner rounds) vs `FROZEN-GATES.json`'s `7` single-round interleaved processes in [`DECISION-JOURNAL.md`](DECISION-JOURNAL.md).

---

## Round 2 Audit (Fresh Read-Only Subagent at `1dccf5b`)

**Verdict:** **BLOCKED** — `B3`, `B4a/B4b/B4c`, `B5`, safety/feature hygiene, `FROZEN-GATES.json` SHA-256, and all Round 1 receipt fixes **PASSED**; `4` subtler semantic-soundness findings uncovered in `dyn_col.rs` and `spec_decode.rs` (`R2-B1a`, `R2-B1b`, `R2-B1c`, `R2-B2`).

### Round 2 Blocking Findings & Exact Resolutions

| ID | Location | Finding | Resolution & Verification |
| :--- | :--- | :--- | :--- |
| **`R2-B1a`** | [`dyn_col.rs`](../../genson-core/src/storage_org/dyn_col.rs), [`spec_decode.rs`](../../genson-core/src/storage_org/spec_decode.rs) | Unforced maps silently coerced `Float` -> `Int` in reverse order (both plain scalar maps and `allow_fixed_record` maps), and skipped `Int`+`Float` guards under `unify_maps = true` even though `OnDag::unify_scalar_schemas` rejects `integer != number`. | Threaded `strict_numeric: bool` (`true` inside `ingest_dyn_map`, `in_map: bool` inside `spec_map`) rejecting both `Int -> Float` and `Float -> Int` inside any map, and enforced `exact_unforced_map_val_eq` unconditionally in `DynSchema::Map::merge_from` regardless of `unify_maps` or `forced`. Verified by `audit_R2_B1a_*` (4 test cases). |
| **`R2-B1b`** | [`dyn_col.rs`](../../genson-core/src/storage_org/dyn_col.rs), [`spec_decode.rs`](../../genson-core/src/storage_org/spec_decode.rs) | Unforced heuristic map ignored `force_field_types` on map keys (which `OnDag::preprocess_force_field_types` rewrites before map inference). | Checked `force_field_types`, `force_parent_field_types`, and `no_unify` on EVERY map key in `ingest_dyn_map` and `spec_map`, plus on fixed-record sub-field keys in `is_fixed_flat_scalar_record` and `ingest_dyn_map`. Verified by `audit_R2_B1b_unforced_map_force_field_key`. |
| **`R2-B1c`** | [`dyn_col.rs`](../../genson-core/src/storage_org/dyn_col.rs), [`spec_decode.rs`](../../genson-core/src/storage_org/spec_decode.rs) | Forced maps (`force_field_types = {"m": "map"}`) diverged from `Org 0a` on `Int`+`Float` values (`Map<string>` under default `wrap_scalars = false`), nullable Record/Array values (`["null", Container]` vs `[Container, "null"]`), and optional-field ordering inside Record values (`in_all` before `in_some`). | Unified strict map admissibility for BOTH forced and unforced maps in `MapHintArena` (dropping `FORCED_ANY_MAP_HINT` and admitting only plain non-null scalars or fixed flat non-null scalar Records), applied identical `strict_numeric = true` + non-null + fixed-record invariance checks to forced maps in `ingest_dyn_map`, and aborted `Org 2` in `apply_node_tracks` on any schema drift inside a `DirectNode::Map` value Record. Verified by `audit_R2_B1c_*` (5 test cases) while preserving `blocks_fallback == 0` on both `real_labels_pq` and `ho_forced_map_nested_10k`. |
| **`R2-B2`** | [`direct_pipe.rs`](../../genson-core/src/storage_org/direct_pipe.rs), [`spec_decode.rs`](../../genson-core/src/storage_org/spec_decode.rs) | `DirectNode::{Boolean,Int,Float,String} { optional }` conflated explicit JSON `null` with `!field_required`, so a non-required scalar field seeing a late explicit `null` did not set `child_schema_changed = true` in `Org 2`, missing a parent `Record -> Map` equalization. | Added `DirectField::explicit_null: bool` populated directly from prefix DAG nullability (separate from `!required`) and checked `!f.explicit_null` in `apply_tracks_and_check_se4_inner`. Verified by `audit_R2_B2_non_required_scalar_late_null_equalizes_map`. |

---

## Round 3 Audit (Fresh Read-Only Subagent at `26b1720`)

**Verdict:** **BLOCKED** — All Round 2 fixes (`R2-B1a`, `R2-B1b`, `R2-B1c` on `DynNode::Map`, `R2-B2`), `shared_tape.rs`'s `has_forced_map_ambiguity`, all 10 Round 2 tests, doc nits, `FROZEN-GATES.json` SHA-256, zero `unsafe`, and `Cargo.lock` **PASSED**; `4` edge cases uncovered (`R3-B1`, `R3-B2a`, `R3-B2b`, `R3-B2c`).

### Round 3 Blocking Findings & Exact Resolutions

| ID | Location | Finding | Resolution & Verification |
| :--- | :--- | :--- | :--- |
| **`R3-B1`** | [`dyn_col.rs`](../../genson-core/src/storage_org/dyn_col.rs) | Forced `"map"` fields ingested as `DynNode::Struct` (when `rows < 24`, probe returned `NO_HINT`, `unify_maps = true`, or late-arriving field) bypassed `Org 0a`'s per-row `merge_forced_rows`. | Added `DynSchema::has_forced_map_ambiguity` (requiring forced `"map"` fields to be strictly-verified non-null `DynSchema::Map` or uniform plain non-null scalar `DynSchema::Struct` with no key overrides) and delegated hybrid fallback to `run_direct_pipe` whenever `force_field_types` has `"map"` (also tightened `shared_tape.rs`'s guard for `child.saw_null` and key overrides). Verified by 4 `audit_R3_B1_*` tests while keeping `ho_forced_map_nested_10k` at `16/16` fast blocks. |
| **`R3-B2a`** | [`spec_decode.rs`](../../genson-core/src/storage_org/spec_decode.rs) | Forced `"map"` field seeing a late explicit `null` set `null_second = true` in `Org 2` (`[Map, "null"]`), whereas `Org 0a`'s `convert_to_map` strips `anyOf` and emits non-nullable `Map`. | Threaded `infer_cfg` into `apply_tracks_and_check_se4_inner` and aborted (`return None`) whenever a forced `"map"` field sees `track.saw_null`. Verified by `audit_R3_B2a_forced_map_late_null`. |
| **`R3-B2b`** | [`spec_decode.rs`](../../genson-core/src/storage_org/spec_decode.rs) | Unforced `DirectNode::Map` with a non-strict prefix value schema (optional/nullable Record field, `Array`, or nullable container) absorbed narrower/heterogeneous late keys without aborting. | Replaced `has_unify_risk` with `has_unsafe_map_values`, mirroring `Org 3`'s strict map-value admissibility (only plain non-null scalars or fixed flat non-null all-required scalar Records under `!unify_maps` are speculated). Verified by 4 `audit_R3_B2b_*` tests while keeping `real_labels_pq` and `ho_forced_map_nested_10k` at `org2_abort = false`. |
| **`R3-B2c`** | [`spec_decode.rs`](../../genson-core/src/storage_org/spec_decode.rs) | Literal `"-0"` inside `Map<Float>` was accepted as `f64(-0.0)` by `Org 2`, whereas `genson_rs::interned` classifies `"-0"` as `INTEGER` (`integer != number` -> Record in `Org 0a`). | Guarded literal `"-0"` before `match node` in `spec_value` (identical to `dyn_col.rs`). Verified by `audit_R3_B2c_neg_zero_in_float_map`. |

---

## Round 4 Audit (Fresh Read-Only Subagent at `a746f58`)

**Verdict:** **BLOCKED** — All Round 3 fixes in `spec_decode.rs` (`R3-B2a`, `R3-B2b`, `R3-B2c`), `shared_tape.rs`, `dyn_col.rs` hybrid fallback + `DynSchema::Map` arm, all 10 Round 3 tests, `INDEPENDENT-REVIEW.md`, `FROZEN-GATES.json` SHA-256, zero `unsafe`, and untouched `Cargo.lock` **PASSED**; `1` remaining edge case found in `dyn_col.rs`'s `DynSchema::Struct` arm of `has_forced_map_ambiguity` (`R4-B1`).

### Round 4 Blocking Finding & Exact Resolution

| ID | Location | Finding | Resolution & Verification |
| :--- | :--- | :--- | :--- |
| **`R4-B1`** | [`dyn_col.rs`](../../genson-core/src/storage_org/dyn_col.rs) | When a forced `"map"` field was ingested as `DynNode::Struct` (`strict_numeric = false`) and every key widened `Int + Float -> DynSchema::Float`, `has_forced_map_ambiguity`'s `DynSchema::Struct` arm could not distinguish widened `Float` from pure `Float`, emitting `Map<float>` instead of `Org 0a`'s per-row `Map<string>`. | Removed the `DynSchema::Struct` allowance from `DynSchema::has_forced_map_ambiguity`: a forced `"map"` field is now accepted ONLY when ingested as a strictly-verified non-null, non-empty `DynSchema::Map` (recursing into `values`). Verified by 4 `audit_R4_B1_*` tests while keeping `ho_forced_map_nested_10k` at `16/16` fast blocks. |

---

## Round 5 Final Verification Audit (Fresh Read-Only Subagent at `cea5076`)

**Verdict: PASS (`0` blocking findings — Gate `G5` SATISFIED)**

- Verified [`DynSchema::has_forced_map_ambiguity`](../../genson-core/src/storage_org/dyn_col.rs#L585-L622) and `run_dyn_col_one_pass` (`lines 2187-2270`) across all forced-map shapes (ingested as `Struct`, ingested as `Map`, mixed `{}` rows, nested forced maps, root-wrapped forced maps): **0 counterexamples** found where `Org 3` can diverge from `Org 0a`.
- Verified all 4 `audit_R4_B1_*` regression tests in [`storage_org_parity.rs`](../../genson-core/tests/storage_org_parity.rs#L908-L940), bringing the targeted audit suite to **28 adversarial counterexample tests** alongside `SE-1..SE-9`, real fixtures, `1,200` differential fuzz seeds, and `17/17` release workload verifications at `1T` and `4T` (`Org 2` abort & `Org 3` fast-block counts unchanged from Iteration 2).
- Confirmed [`FROZEN-GATES.json`](FROZEN-GATES.json) SHA-256 unchanged (`ee5ea08249c487fd54df96fa2b6146e1242faf9e49fc20c28183ebc8f35d9136`), `0` `unsafe` across all added Rust code, `default = []` unchanged (`cargo check --all-targets` & `99/99` lib tests PASS), and `Cargo.lock` untouched.
