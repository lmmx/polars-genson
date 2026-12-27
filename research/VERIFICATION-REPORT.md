# Verification Report & Epistemic Ledger

*Branch:* `research/genson-lean-foundation` (research only; zero edits to shipped crates, root `Cargo.toml`, root `Cargo.lock`, or `.github/`)  
*Baselines:* `master` @ `7b97888a734f96d6ccd568a9b6c2d59821e59be3` · `research/perf-archaeology` (read-only) @ `5d32c9ab970462992be551eefe953068c4bda643`  
*Checkpoint chain:* `fceabec` (Lean core + spec) → `8a88387` (Algebra/CostVocab/LowerBounds/Counterexamples) → `d7e3fc1` (axiom audit + vector export) → `e31a6b3` (Rust `semantics_check` twin + counterexamples + exhaustive suite) → Checkpoint 5 (held-out census + reports).

---

## 1. Epistemic Ledger

### `proved` (Lean 4.37.1 Kernel, Standard Axioms Only)
- **71 major theorems** checked in [`lean/AxiomsCheck.lean`](../lean/AxiomsCheck.lean) and logged verbatim in [`research/AXIOMS.txt`](AXIOMS.txt):
  - **70 theorems** depend only on subsets of `{propext, Classical.choice, Quot.sound}`.
  - **1 theorem** (`Genson.mergeKeys_not_comm`) depends on **no axioms**.
  - **Zero** `sorry`, **zero** `admit`, **zero** `native_decide` / `Lean.ofReduceBool`, **zero** custom axioms.
- Covers: `OrderBand` (11 theorems), `Algebra` (25 theorems: well-formedness, left-regular band with identity, `SemEq` commutative idempotent monoid, arbitrary partition/tree reduction, `dedupFirst`/`dedupFirstBy`, `fold_sound`, `early_map_commit_homogeneous_exact`, exact simulation `toBaseSchema_fold_eq_shippedSeq`, `finalize_treeReduce_eq_shippedSeq`), `LowerBounds` (13 theorems: `summary_minimal`, `sem_minimal`, `canonicalize_wf`, `semEq_canonicalize`, 8 `lb_*` theorems), `Counterexamples` (14 `ce_*` theorems), and `CostVocab` (8 theorems).

### `verified` (Exhaustive, Vector & Differential Rust + Lean)
- **Lean → Rust vector parity** (`research/data/lean_vectors.json`, `model::tests`):
  - `30/30` `schema_vectors` exact string parity across `Summary`, `dedup_first`, live sequential `SchemaBuilder::new(None)`, and finalized configs (`normalize_schema_kw_order` for live `infer_json_schema_from_strings` due to `CE1`).
  - `5/5` Catalan-4 tree shapes exact string parity (`merge_count = 3`).
  - `12/12` twin counterexample payloads byte-for-byte identical to Lean.
  - `39/39` `op_vocabulary` entries exact name & stage parity.
  - Duplicate-key and `simd-json` `big-int-as-float` parser test passed (`test_parser_preserves_duplicate_keys_and_bigint_rule`).
- **Live counterexample suite** (`counterexamples::tests`, `12/12 confirmed`):
  - `11/12` reproduced live against shipped `genson-core` (`CE1`–`CE11`, including live `CE8` `GENSON_PARALLEL=0` vs `1` divergence and live `CE10` Avro `normalise_value`).
  - `1/12` (`CE12`) confirmed in twin + live `anyOf` probe (shipped `infer_json_schema_from_strings` keeps `null` in a separate `anyOf` branch).
- **Exhaustive small-case & Catalan suite** (`exhaustive::tests`):
  - `alphabet_docs = 15`, `law_pairs = 225`, `law_triples = 1,000`: left/right identity, associativity, idempotence, left-regularity, `SemEq` commutativity, `canonicalize` commutativity, `dedup_first` exact equality, `accepts_base` soundness all passed.
  - `catalan_corpora = 5`, **`catalan_shapes_checked = 36`** (`n = 2..5`: `1, 2, 5, 14, 14` shapes): byte-identical `to_base_schema` and exact `merge_count = n - 1` on every shape.
  - **`layer1_live_corpora_exact = 159`**: 100% byte-for-byte parity (including keyword order) vs live `SchemaBuilder::new(None)` + `build_single_json_object_schema`.
  - **`layer2_live_checks = 48`**: 0 semantic/property-order/union-order mismatches vs live `infer_json_schema_from_strings` (`GENSON_PARALLEL=0`); `25` diffs are strictly `CE1` `extra_keywords` keyword-order (`properties`/`required` before `type`).
- **Held-out real datasets (`8/8` Layer-1 OK):**
  - Datasets: `claims_parquet`, `labels_parquet`, `claims_fixture_json`, `claims_fixture_x4_jsonl`, `prune_sensors_jsonl`, `chunk_ddminv2_reduced_jsonl`, `chunk_x750_t30_rewritten_jsonl`, `x1818_L12_jsonl`.
  - All 8 passed `all_6_partitions_byte_identical = true` (`left_fold`, `right_fold`, `balanced_tree`, `chunk_4`, `chunk_7`, `dedup_first`), `summary_eq_shipped_seq_builder_exact = true` (byte-for-byte including keyword order vs `SchemaBuilder::new(None)`), and `all_rows_accepted_by_base_schema = true` (100% of rows accepted; `0` rejected).

### `measured` (Exact Census & Live Parallel Checks)
- Complete per-dataset `WorkMetrics` and per-`Op` counts recorded in [`research/data/heldout_census.json`](data/heldout_census.json) and summarized in [`research/COST-MODEL-INTERFACE.md`](COST-MODEL-INTERFACE.md).
- Notable findings:
  - `labels_parquet` (`1,000` rows, `996` unique = `99.6%`, `6,124,488` bytes): `left_fold` executes `105,265` root lookups / `385` root inserts vs `balanced_tree` `155,051` lookups / `50,171` inserts (**`130.3×`** insert amplification) with equal `tree_merges = 999`; `dedup_first` cuts `tree_merges` to `995`.
  - `claims_parquet` (`4` rows, `1,174,826` bytes): Layer-1 base schema has `19,453` nodes (`584,978` bytes) collapsing to `1,308` default output nodes (`14.9×`).
  - `x1818_L12_jsonl` (`1` row, `1,419,022` bytes): `21,244` base schema nodes (`657,608` bytes) collapsing to `2,289` default output nodes (`9.3×`).
  - Live `GENSON_PARALLEL=0` vs `1` across all 8 held-out datasets (`default`, `wikidata_claims`, `wikidata_labels`): `par_eq_seq_kw_norm = true` on **every** dataset/config tested (only `CE1` `extra_keywords` keyword-order diffs on multi-row claims datasets).
  - Live `infer_json_schema_from_strings` under `GENSON_PARALLEL=0` exhibits `CE1` keyword reordering (`properties`/`required` before `type`) even on sequential multi-row runs because `add_schema_from_object_par_iter` (`genson_rs/mod.rs:144-166`) calls `builder.absorb(combined_builder)`.

### `refuted`
- Shipped `SchemaNode::absorb` as left identity (`CE1`) or associative (`CE2`).
- Shipped `SchemaBuilder::add_builder` under `Some("AUTO")` as associative or sound (`CE3`).
- Property key order commutativity (`CE4`, `lb_cannot_drop_key_order_for_exact_output`).
- Drop-first row deduplication (`CE5`).
- Pairwise `unify_record_pair` associativity (`CE6`).
- Mixed scalar promotion idempotence (`CE7`).
- Unconditional early forced-map commitment (`CE8`: live `GENSON_PARALLEL=0` `"string"` vs `1` `"number"` divergence).
- Pre-fix `5d32c9ab` `count == len` requiredness (`CE9`, fixed on `master`).
- Null-preservation in `unified_values` (`CE11`) and heuristic map rewrite line 476 (`CE12`).
- Compressing keys to cardinality, `required` to count, conflating empty `{}` with no-object, conflating absent with `null`, or collapsing homogeneous records to maps before evidence collection finishes (`lb_*`).

### `open` (Explicitly Out of Scope / Unmodeled)
- **Layer-2 shipped heuristics outside the `Genson.Reference` core model** (observed honestly on held-out differential runs in `semantics_check_run.txt`):
  1. `prune_sensors_jsonl` (`default`): live `genson-core` promotes mixed object + `"offline"` string inside `readings` items `anyOf` using anonymous `__string` promotion.
  2. `wikidata_claims` config on claims datasets: live `genson-core` applies `check_unifiable_item_schemas` for all-array map values (e.g. `P813`, `P31`, `P500`, `P248`) and `map_threshold == 0` empty-object map conversion on `"labels": {}`.
- **Avro target conversion (`avrotize`)** beyond JSON Schema Layer-2 (except live `CE10` `normalise_value` verification).
- **Hardware-specific cost weights:** `OP-VOCABULARY.json` and `TracedSummaryEngine` provide the exact operation counts and typed hooks; fitting empirical CPU/memory weights is left to the separate cost-model investigator.
- **Large repeated stress fixture `claims_fixture_x30.jsonl` (97 MB):** excluded by default to keep verification fast and lightweight.

---

## 2. Reproducible Verification Commands

```bash
# 1. Protected-path integrity (must produce empty output)
git diff master -- genson-core genson-cli polars-genson-py polars-jsonschema-bridge Cargo.toml Cargo.lock .github

# 2. Lean 4 build & axiom audit (must be 0 errors, 0 warnings, empty diff)
export PATH="$HOME/.elan/bin:$PATH"
(cd lean && lake build)
(cd lean && diff -u <(lake env lean AxiomsCheck.lean) ../research/AXIOMS.txt)

# 3. Proof-keyword hygiene check (must match docstring prose only)
rg -n '\b(sorry|admit|axiom|native_decide)\b' lean/

# 4. Standalone Rust semantic twin, live counterexamples & exhaustive suite
(cd research/semantics_check && CARGO_TARGET_DIR=../../target cargo test --release)
(cd research/semantics_check && set -o pipefail && CARGO_TARGET_DIR=../../target cargo run --release | tee ../../research/data/semantics_check_run.txt)

# 5. JSON artifact validation
jq . research/OP-VOCABULARY.json > /dev/null
jq . research/data/heldout_census.json > /dev/null
jq . research/data/lean_vectors.json > /dev/null
```
