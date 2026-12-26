# Perf Swarm 5 Charter: Independently Calibrated Cost Model for `genson-core`

Date: 2026-12-26
Branch: `research/perf-swarm-5-cost-model`

## Pinned References (Read-Only Anchors)

| Reference | Exact Commit SHA | Role |
|---|---|---|
| `lmmx/polars-genson` `master` | `7b97888a734f96d6ccd568a9b6c2d59821e59be3` | Exact executable baseline (`v1.6.1`, `genson-core 1.4.1`) |
| `lmmx/polars-genson` `research/perf-archaeology` | `5d32c9ab970462992be551eefe953068c4bda643` | Historical phase accounting, callgrind traces, pre-interning ablations, `required` audit |
| `lmmx/wikidata-pq` `master` | `c757354af3335f385431c64e7ef586d222eb90b6` | Actual production ingestion calls (`src/wikidata/process.py`, `claims_schema.py`, `schemas/*.avsc`) |
| `lmmx/wikidata-pq` `bench-data` | `e8c97e1d2b5f66c296e1b880deb66d31b4aeb006` | Real Wikidata release chunks (`c0`, `s30`, `r50`, `r90`), SHA-256 verified outside git |

No Lean campaign branch existed on `origin` at campaign start (`git ls-remote --heads origin` checked 2026-12-26). This cost model pins current executable semantics as the comparison boundary and exposes reusable primitive prices keyed by abstract operation IDs (`ops_interface.json`) plus a standalone pricing CLI (`scripts/price_lean_ops.py`) so Lean operation specifications can be priced immediately when published without duplicating proofs or assuming current algorithmic performance.

## VM Environment

- Host: Linux 6.18.65 x86_64 KVM virtual machine (`devbox`)
- CPU: 4 vCPUs, `Intel(R) Xeon(R) CPU @ 2.30GHz` (Haswell, family 6 model 63, AVX2, 1 thread/core)
- Caches: L1d 64 KiB (2 instances reported), L1i 64 KiB (2 instances reported), L2 512 KiB (2 instances reported), L3 45 MiB (1 instance)
- Memory: 15 GiB RAM, 8 GiB swap
- Toolchain: `rustc 1.100.0`, `cargo 1.100.0`, `valgrind 3.22.0` (`callgrind_annotate`), Python 3.12.16 (`uv 0.13.9`, `polars 2.2.0`, `pyarrow 27.0.0`, `numpy 2.5.5`, `scipy 1.18.1`, `maturin 1.17.1`)
- Profiling constraint: `kernel.perf_event_paranoid=2` (hardware perf unavailable), so deterministic instruction/cache/branch attribution uses `callgrind --cache-sim=yes --branch-sim=yes` on 1 thread, exact allocations use `genson-core`'s `alloc-stats` feature, deterministic op counts use the feature-gated `cost-counters` feature, and wall/user/sys CPU, `ru_minflt`, and `ru_maxrss` come from clean unmodified `7b97888` release binaries in isolated `CARGO_TARGET_DIR`s.

## Hard Campaign Rules

- No PRs, merges, pushes to `master`, releases, tags, shared heavy CI runs, i9 usage, or edits to existing datasets (`bench/data/*`, `genson-cli/tests/data/*`).
- Zero `.github/workflows/*.yml` triggers fire on `push` to `research/*`.
- No redesign implementation of `genson-core` until semantics are justified. Production default-feature code stays semantically identical to `7b97888`.
- No per-corpus fudge factors in the cost model.
- Model prices, actual VM measurements, and unknown physical effects are reported separately.
- Freeze `frozen_model.json`, `frozen_forecasts.json`, and `stop_rules.md` and push Checkpoint 3 to `origin` BEFORE running any blind held-out measurements or mechanism ablations.

## Actual `wikidata-pq` Ingestion Calls (`c757354`)

Source: `src/wikidata/process.py` and `src/wikidata/claims_schema.py`.

1. **`normalise_claims_direct`** (86–92% of `process` CPU on Wikidata bench):
   - Fast path (`evolve_in_schema`): `normalise_from_parquet(input_path, column="claims", schema=rs.schema(version), avro_schema=CLAIMS_AVRO, output_path=None, output_format="arrow", output_column="claims", wrap_root="claims", ndjson=True, map_threshold=0, unify_maps=True, force_field_types={"mainsnak": "record"}, force_scalar_promotion={"mainsnak", "datavalue", "precision", "latitude", "longitude"}, no_unify={"qualifiers"}, max_builders=100, typed=True, keep_columns=["id"], extract_invariants={"labels": "id", "property-labels": "property", "unit-labels": "unit"}, lookup_output_path=tmp_lookup, prune={"mainsnak__string", "value__string", "value", "error"}, prune_output_path=tmp_pruned, map_encoding="kv", unnest=True)`.
   - Cold/evolution path: same options with `schema=None, avro_schema=None` when a chunk does not fit the stored schema, triggering `Scan::All` re-scan + full interned inference + DAG rewrite + Avro conversion + typed decode + `conform`.
   - Philippesaade path: embedded label maps cause heavy `extract_invariants` stripping before inference/decode.
2. **`normalise_map_direct`** (`labels`, `descriptions`, `aliases`):
   - `normalise_from_parquet(input_path, column=key, output_path=tmp_path, output_column=key, ndjson=True, wrap_root=key, map_threshold=0, map_encoding="kv", typed=True, keep_columns=["id"], schema=expected_schema, unnest=True, avro_schema=SCHEMAS_DIR/f"{key}.avsc")` (`labels`/`descriptions`: `map<string>`; `aliases`: `map<list<string>>`).
3. **`normalise_sitelinks`**:
   - `df.genson.normalise_json("sitelinks", ndjson=True, wrap_root="sitelinks", avro_schema=SITELINKS_AVRO, map_encoding="kv", decode=raw)` (historical cold variant used `force_field_types={"sitelinks": "map"}` + `decode=raw`).
4. **`lookup_to_long`** (when extracted label lookup table is non-empty):
   - `lookup.genson.normalise_json("value", ndjson=True, wrap_root="labels", map_threshold=0, map_encoding="kv", decode=pl.Struct({"labels": KV_SCHEMA}))`.

## Prior STOPs / Known Losing Mechanisms Catalog

| ID | Mechanism | Source Journal / PR | Archived Measured Outcome | Reason Stopped / Rejected |
|---|---|---|---|---|
| STOP-1 | PGM learned index & `p1-predicted-slot.diff` | `docs/journal/2026-10-18-schema-hash-and-learned-indexes.md` (`5d32c9a`) | Node build 1.017 → 0.995 s (1 run); `bench_claims` W 2.23 → 2.11 s / 6.86 → 6.76 CPU-s (ranges overlap) | No sorted array searched; lookups are not the dominant cost |
| STOP-2 | External `lasso` key interning (#133) & per-batch decode key interning (#319) | `portfolio.md` (`5d32c9a`), `2026-10-25-claims-call-profile.md` | #133 reverted; decode key matching sits inside `slots_of` 7% + `memcmp` 4% (next-field cache already hits) | Key strings are not where per-node allocations go; decode ceiling too small |
| STOP-3 | Allocation-free `normalise_inner` typecheck & sequential `ListStrategy` fold | `2026-10-18-performance-archaeology.md` (`5d32c9a`) | `proto_norm_typecheck.py`: 4.490G → 4.486G Ir (−0.1%); `proto_list_seq.py`: within spread on rows200 W (1.80–2.33 vs 2.09–2.31 s) | Too small / noise; only 120 arrays ≥ 10 items in rows200 |
| STOP-4 | Per-worker fold (`proto_fold.py`) on map-heavy workloads | `2026-10-18-performance-archaeology.md` (`5d32c9a`) | narrow200k 8.6×, labels 4.5×, **rows200 W 2.03 → 2.08 s**, **rows200 D 1.55 → 1.70 s**; keyword order changes on labels | Breaks even / loses on map-heavy record unions + changes keyword order |
| STOP-5 | Polymorphic & successor key caches (`key_successors_rejected.diff`) | `2026-10-20-performance-round-4.md` (`7b97888`) | Claims −4.4% row / −1.9% whole, events −3.8% / −2.3%, entities −4.1% / −0.75%, **narrow +0.7% / +0.35%**, **labels +2.4% / +1.0%** | Saves ~53 of ~132 Ir/miss lookup; regresses narrow & labels |
| STOP-6 | `FxHashSet` for `seen_hashes` (`row_hash_set_not_kept.diff`) | `2026-10-20-performance-round-4.md` (`7b97888`) | narrow −1.79%, events −0.66%, usual −0.59%, labels −0.08%, **claims −0.06%**, **entities 0.00%** | ≤0.1% on Wikidata-shaped corpora; no memory saved |
| STOP-7 | Lexer fraction kind (`number_class_not_kept.diff`) | `2026-10-20-performance-round-4.md` (`7b97888`) | narrow −1.09%, events −0.15%, labels −0.10%, **claims −0.27%**, entities −0.14% | Adds `Sink` arg & numeric bound proof burden for ≤0.3% gain |
| STOP-8 | Direct 64-bit offsets in typed decoder (`perf/large-offsets`, #314) | `2026-10-25-large-offsets.md` (`7b97888`) | `process.normalise_in_schema` **+1.3% ±1.3%**, worker peak RSS **+0.293 GB (+17.0% ±3.1%)** | Doubled spare buffer capacity persists past `conform`; doubling copies twice as many bytes |
| STOP-9 | Pre-sized typed decoder builders (`perf/presize-builders`, #317) | `2026-10-25-presized-builders.md` (`7b97888`) | Oracle exact sizes: only −2–4% user CPU (within noise); #317 RSS −1.7% / within noise | Buffer growth copies are not where decode user CPU goes |
| STOP-10 | SIMD structural lexing (`simd-json::to_tape` vs `tape::lex`), skipping prune checks, plus literature rejections (L8 shredding, L9 sampling speculation, L10 left-regular band, L12 perfect hash) | `2026-10-25-claims-call-profile.md`, `2026-10-20-performance-round-3/literature.md` | `tape::lex` 708–891 MB/s vs `simd-json::to_tape` 571–680 MB/s on claims (94 tok/KB, 9.8B avg str); prune checks within noise; L8 +1× memory; L9 chunk `required` drift; L10 breaks 28 snapshots; L12 online keys | Per-token cost dominates SIMD byte scan on short-token claims; L8–L12 violate memory, exactness, or snapshot rules |

## Compiled Paths Covered

1. **Interned parallel inference (default ≥10 rows)**: `tape::read` → `States` (`RowStates`) → `add_interned_row_chunks` → `to_dag` → `OnDag::rewrite_objects` → `Dag::to_value` → `reorder_unions` → `to_avro_schema`.
2. **Interned forced-map inference**: `tape::read` → `States` → `merge_forced_rows` (`unintern` + `apply_force_field_types_to_node` + `add_builders`) → `to_dag` → `OnDag` → `Dag::to_value` → `reorder_unions` → `to_avro_schema`.
3. **Fallback parallel inference** (`delimiter=None` with braces in strings, invalid JSON, non-object without `wrap_root`, `LONG_LIST` mixed items, unsupported delimiter): `prepare_json_bytes` (`from_utf8` + `serde_json::IgnoredAny` + `wrap_documents`) → `simd_json::to_tape` → `SchemaBuilder::add_object` → `schema_hash` → `add_builders` → `to_dag` → `OnDag`.
4. **Sequential inference** (<10 rows or `GENSON_PARALLEL=0`): `prepare_json_bytes` → `simd_json::to_tape` → `SchemaBuilder::add_object` (single builder, no `schema_hash`).
5. **Extraction**: `extract_invariants_rows` (`Scan::Keyed` `memmem` filter, `Scan::All`, known-text skip, `Value` fallback).
6. **Strict typed decode (`avro_schema`)**: `tape::lex` → `ArrowPlan::normalise` (`strict=true`, `fits` + `object_slots` + `put` + lazy null pad) → `conform`.
7. **Inferred typed decode**: `tape::lex` → `ArrowPlan::normalise` (`strict=false`) → `conform`.
8. **Value normalisation & JSON emission**: `serde_json::from_str` → `NormalisePlan::normalise` → `values_to_struct_array` or `serde_json::to_string`; and `normalise_to_json` (Arrow→JSON via `arrow-json` + `SerdeFloats`).
9. **Parquet I/O**: `read_string_column_arrays` (parallel page-index ranges), `struct_batches`, `write_struct_columns` / `write_arrow_batches`.
