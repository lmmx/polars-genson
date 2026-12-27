# Direct Finalization & Conversion Compiler Alternatives (`F0..F7`)

- **Date:** 2026-12-27
- **Branch:** `research/finalization-direct-compile` (resumed from `af898e2`)
- **Baseline (`master`):** `43621a2fa0c7e0b51bb7ded814b5a585ff2416c5`
- **Lean reference:** `research/genson-lean-distillation@bb1e73ff94d2167e7a775127c5092fa1895000bc` (`Layer2.lean`, `Avro.lean`, `CostVocab.lean`)
- **Pricing basis:** Directly measured deterministic Callgrind `Ir / op` from [`data/primitive_costs.json`](data/primitive_costs.json) and exact structural counts from [`data/baseline_census.json`](data/baseline_census.json) / [`data/baseline_ladder_cg.json`](data/baseline_ladder_cg.json). No unqualified CFAR wall-time multipliers.
- **Frozen predictions:** [`frozen_predictions.json`](frozen_predictions.json) (frozen in CP1 `475403e`, unmodified).

Only **GO** survivors are built. All **STOP** alternatives are preserved here with exact refutation grounds.

---

## 1. Wall 2 — DAG Construction (`F1`) & `OnDag::rewrite_objects` / Unification (`F2`) on Claims

Measured dominance on `real_pp_claims_30` (`F1 = 410.5M Ir`, `F2 = 1,116.3M Ir`, `99.4%` of finalization, `931k allocs / 153.7 MB`):
- Exclusive hotspots: `Dag::term` (`12.75%`), `memcmp` (`4.7%`), `Dag::get` (`4.1%`), `sort_string_items` (`3.4%`), `hashbrown`, `nullable_type`.
- Call counts: `Dag::term` `9.50M`, `Dag::get` `3.61M`, `nullable_type` `982k`, `sym` `765k`, `canonical` `776k`, `is_array` `568k`, `is_record` `552k`, `string` `543k`, `intern_scratch` `431k`, `is_scalar` `372k`, `join` `366k`, `make_nullable` `305k`, `sort_string_items` `2.33M` (`F1`), `unify_record_schemas` `551k`.
- Census: `f1_terms = 15,738` → `f2_terms = 50,082`, `canonical = 45,465`, `indexes = 7,539`, `pairs = 5,362`, `paths = 10,714`.

| ID | Alternative | Mechanism | Measured Price / Deletion Budget | Lean Refinement / Exactness Obligation | Verdict |
|---|---|---|---|---|---|
| **A2.1** | Flat-arena `Dag` + zero unused `properties` indexes + intern-time `TermMeta` | Contiguous `Vec<u32>` term pool & `String` sym arena with open-addressed power-of-2 `FxHasher` tables; zero `FxHashMap` indexes built (O(1) `TermMeta` slots for core schema keywords `0..=5`, exact linear scan otherwise); packed `TermMeta` flags (`base_type_sym`, `nullable_inner`, `F_CONTAINS_ANYOF`, `F_IS_CANONICAL`, `F_IS_RECORD`, `F_IS_MAP`, `F_IS_EMPTY_RECORD`, `F_IS_SCALAR`, `F_IS_ARRAY`, `F_IS_NULL_SCHEMA`, `F_ARR_NEEDS_REORDER`, `F_NEEDS_REORDER`, `F_SUBTREE_EXOTIC`, `F_EXCEEDS_AVROTIZE_DEPTH`). | Deletes `7,539` unused `FxHashMap`s and `~100k` per-term/per-sym heap allocs (`drop_dag`: `120.6 Ir/term`), removes `Box<[u32]>` hashing/memcmp overhead, replaces `9.50M` `Dag::term` + `3.61M` `Dag::get` + `982k` `nullable_type` + `568k` `is_array` + `552k` `is_record` + `372k` `is_scalar` walks with O(1) array loads. | PO-1.1 / PO-1.2: exact slice equality in open-addressed buckets (`id1 == id2 ↔ slice1 == slice2`); `TermMeta` computed bottom-up after children are interned; `Dag::get` exact for all keys `0..=u32::MAX`. | **GO (C1)** |
| **A2.2** | Dense `Vec<Id>` caches (`non_null`, `make_nullable`) + `with_key_direct` + lazy `join` + bitmask `kinds_clash` + guarded `Instant::now()` | Replace `FxHashMap<Id, Id>` with `Vec<Id>` indexed by `Id` (`UNSET` sentinel); mutate `type` / remove `required` directly in `Dag::scratch` (zero `ObjBuf` heap alloc); defer `join(path, field)` in `unify_field_schemas_sequential` until `!dag.same(unified, new)`; replace `BTreeSet<Sym>` in `kinds_clash` with `u8` bitmask + inline fallback; guard `Instant::now()` behind `config.profile && len > 50`. | Deletes `305k` uncached `make_nullable` rebuilds, `364k` eager `join` calls (`36.7M Ir` inclusive on `real_pp_claims_30`), `551k` `Instant::now()` calls, and `ObjBuf` churn in `with_type` (`55.5M Ir`). | `non_null` and `make_nullable` are pure functions of `Id`; shipped `make_nullable` multi-type bug preserved identically; lazy `join` only omits unobservable `paths` cache entries; `kinds_clash` bitmask preserves `coerce_strings` and `{integer, number}` non-clash. | **GO (C1)** |
| **A2.3** | Specialized `unify_two_records` + scratch reuse + `required_to_dag_fast` + inert-node bypass + fused `to_value_reordered` | In `unify_record_schemas` when `schemas.len() == 2` and no field contains `anyOf`: reuse `pair_scratch` stack frame instead of allocating `fields`/`at`/`counts`/`required_in`/`unified`/`in_all`/`in_some`/`required`/`properties`; in `F1`, reuse `properties` syms and sort `&str` directly when `req.len() * 4 >= props.len()`; skip `ObjBuf` in `rewrite_objects_anew` for leaves/plain scalar objects; fuse `reorder_unions` into `to_value_reordered` using exact `type_rank` / `type_string_rank`. | Attacks `551k` calls to `unify_record_schemas` (`~15–40` allocs/call → `0` scratch allocs), `sort_string_items` (`52.6M Ir` exclusive on `real_pp_claims_30`), and separate `F4` pass (`88.5 Ir/jval_node`). Together with A2.1+A2.2 targets `-46%..-57%` `Ir` on `F1+F2+drop_dag`. | PO-1.3 (`Layer2.lean`): preserves first-seen field order, `unified_anyofs` deferral (falls back to general loop if any field has `anyOf`), `in_all` before `in_some`, `required_by_all` count==2 semantics, `len >= 50` halves split, no `a == b -> a` shortcut. Exact `type_rank` order (`null=0, map=1, array=2, object/record=3, boolean=10, int=11, number=12, enum=13, string=14, fixed=15, bytes=16, other_str=99, non_str=100`). | **GO (C1)** |
| **A2.4** | Canonical-id pair memo (`pairs` keyed by `(canonical(a), canonical(b), path)`) | Key `OnDag::pairs` by canonicalized `Id`s instead of insertion-order `Id`s to increase cache hits. | Would save at most a subset of the `5,362` unique pairs; unpriced beyond that because unsound. | **UNSOUND (`Layer2.lean` order-dependence):** `unify_record_schemas` emits fields in first-seen order across `schemas`. Two records `{"a": T, "b": U}` and `{"b": U, "a": T}` share the same `canonical` `Id` yet produce *different* output key orders and bytes. | **STOP** |
| **A2.5** | Rayon-parallel `unify_record_schemas` / `unify_field_schemas_halves` | Parallelize recursive halves split across worker threads. | `F2b` bottleneck is single-threaded representation churn + mutable `Dag` interning contention. | **UNSOUND (`Layer2.lean:ce_unify_record_pair_not_assoc_order`):** record-pair unification is not associative/order-independent; parallel re-ordering alters shipped semantics. | **STOP** |
| **A2.6** | Whole-tree `Dag` bypass (`SchemaBuilder → Value`) | Skip `Dag` construction when rewriting looks inert. | `0%` hit on `real_x1818_l26_def` and `syn_sc_entities` (both rewrite sub-objects to maps); `<= 3.8%` ceiling elsewhere; destroys hash-consing sharing required by C2/C3. | Exactness would require proving full-tree rewrite inertness before building the `Dag`. | **STOP** |

---

## 2. Wall 1 — Redundant JSON → Avro → Arrow Materialisation (`F3..F7b`) on Wide Schemas

Measured dominance:
- `syn_sc_entities`: `F6 = 1,173.6M Ir`, `F7a+F7b = 622.2M Ir`, `F3..F7b = 94.7%` of finalization (`4.98M allocs / 345.3 MB`, `8,885` DAG terms → `344,906` `Value` nodes).
- `syn_wide_norewrite_2000`: `F6 = 216.8M Ir`, `F7a+F7b = 86.8M Ir` (`94.1%` of finalization).
- `syn_wide_collision_500`: `F6 = 53.3M Ir` (disambiguation `40.8%` of `F6`), `F7a+F7b = 16.5M Ir`.
- `real_x1818_l26_def`: `F1 = 90.7M Ir`, `F3..F7b = 155.7M Ir` (`61%` of finalization).

Primitive costs (`Ir / op`): `F3 = 526.1`, `F4 = 88.5`, `F5a clone = 339.4`, `drop_json_val = 207.0`, `F5bc = 275.9`, `F6 = 4,352.8` (no collision) / `7,614.8` (collision), `F7a = 3,535.4`, `F7b = 2,742.5`, `F7c serialize = 18.1 / byte`.

| ID | Alternative | Mechanism | Measured Price / Deletion Budget | Lean Refinement / Exactness Obligation | Verdict |
|---|---|---|---|---|---|
| **A1.1** | Direct `Dag → AvroIr → Value` (plus direct `AvroIr → JSON` byte emitter in probe) | O(1) admission via `TermMeta` (`tag == OBJECT`, `!F_SUBTREE_EXOTIC`, `!F_EXCEEDS_AVROTIZE_DEPTH`, `!split_top_level`); single-pass `prepareForAvro` (`f2 ∘ f1`); exact `avrotize 0.2.0` lowering into hash-consed `AvroIr` arena (`AvroTypeId` gives exact `ShapeIds` equality for free); fast path when `!has_collision`; collision path does O(records) `_1`/`_2` renaming + single-pass pre-order ref replacement with `arr.dedup()`. | Deletes `F3` (`526`), `F4` (`88.5`), `F5a` (`339`), `drop_json_val` (`207`), `F5bc` (`276`), `drop_avro_clone` (`207`), and all 6 `avrotize 0.2.0` passes (`4,353–7,615`). Frozen target: `-80%..-88%` `Ir` on `F3..F6`. | PO-2.1..PO-2.3 (`Avro.lean`): preserves `ce_prepareForAvro_passes_non_commutative`, `core.rs:289` nullable empty array bug, `avro_name` / `compose_namespace`, root empty record wrapping (`document_1`), root map key order (`type, values, name`), field map key order (`name, type, values`), optional null-only field `["null"]`, `union_members` flattening/merging, `recursion_depth >= 40` conservative fallback (`>= 35`). | **GO (C2)** |
| **A1.2** | Direct `Dag → AvroIr → (ArrowFields, ArrowPlan)` | Compiles `AvroIr` (post-collision/ref resolution) directly to `arrow::datatypes::Fields` (memoizing `AvroTypeId → DataType` on ref-free subtrees) and directly to `NormalisePlan` / `ArrowPlan` with zero JSON Schema or Avro `serde_json::Value` intermediates. | Deletes `F3..F7b` (`~7,900–11,200 Ir/node` JSON+Avro+Arrow churn) on Arrow/Parquet consumers. Frozen target: `-91%..-95%` `Ir` on `F3..F7b`. | PO-3.1 (`Avro.lean:avroToArrowType_none_of_ref`, `avroToArrowType_eq_of_sameShape`): exact `prune` semantics, exact `Err("Unsupported Avro type: {ns}.{final_name}")` parity on duplicate identical subrecords, exact `StructArray` decode parity. | **GO (C3)** |
| **A1.3** | Standalone `F5a` clone deletion + `F4`/`F5bc` fusion only | Eliminate `self.schema.clone()` in `to_avro_schema` and fuse `F4 + F5b + F5c`. | Deletes `546 Ir/node` (`F5a + drop`) + `< 100 Ir/node` fusion = `<= 15%` of `F3..F6` because `F6` (`avrotize`) dominates (`70–80%`). Subsumed at zero extra cost by C2/C3. | Exact local fusion, insufficient payoff alone. | **STOP** |
| **A1.4** | Serializer-only (`F7c`) optimization | Speed up `serde_json::to_string(&Value)`. | `F7c = 18.1 Ir/byte` (`<= 2.7%` ceiling on finalization). Subsumed by C2 direct `AvroIr → JSON` byte emission. | Byte-identical JSON serialization. | **STOP** |

---

## 3. Segregated Semantic-Correction Track

- **`compile-semantic-corrections`** (strictly opt-in, mutually exclusive with `compile-typed-dag`, `compile-direct-avro`, and `compile-direct-arrow` via `compile_error!`):
  1. `core.rs:289` (`ce_prepareForAvro_misses_nullable_empty_array`): match `["null", "array"]` in `is_untyped_array`.
  2. `on_dag/unification.rs:564` (`ce_makeNullable_shipped_drops_null_on_multitype`): prepend `null` to multi-type `"type": ["integer", "string"]` arrays when absent.
  - Never counted as semantics-preserving speedups.
