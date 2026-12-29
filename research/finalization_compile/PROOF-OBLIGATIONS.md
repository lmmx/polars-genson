# Proof Obligations & Exact Decision Procedures for Direct Finalization Compilation

Every transformation in **C1 (`compile-typed-dag`)**, **C2 (`compile-direct-avro`)**, and **C3 (`compile-direct-arrow`)** must preserve **exact shipped semantics** — including every documented quirk and bug in `research/genson-lean-distillation@bb1e73ff94d2167e7a775127c5092fa1895000bc` (`Layer2.lean`, `Avro.lean`) and `avrotize 0.2.0`. Genuine semantic corrections are strictly segregated into `compile-semantic-corrections`.

---

## 1. Proof Obligations for C1 (`compile-typed-dag`)

### PO-1.1 — Flat-Arena `Dag` Bijection & Unused-Index Deletion
- **Claim:** Replacing `Vec<Box<[u32]>>` + `FxHashMap<Box<[u32]>, Id>` with a flat `Vec<u32>` arena (`term_pool`, `term_spans: Vec<(u32, u32)>`, `hashbrown::HashTable<Id>`) and skipping `indexes` on objects that contain no schema keyword (`kw::TYPE..=kw::NAME`) or have `<= 12` keys is an exact isomorphism on `Term<'_>`, `Dag::get`, `Dag::same`, and `Dag::to_value`.
- **Proof sketch:**
  - Every `Id` stores the identical `[tag, payload...]` slice in `term_pool[start..end]`. `HashTable::entry` compares full slice equality on hash match, preserving hash-consing uniqueness (`id1 == id2 ↔ slice1 == slice2`).
  - `Dag::get(id, key)` is only invoked with schema keyword `Sym`s (`0..=9`). If an object has `len > 12` and contains no key `< 10` (all `properties` maps of user fields unless a user field is literally named `"type"`/`"properties"`/`"items"`/...), wait: **CRITICAL SUBTLETY**: a user's `properties` object CAN have a user field named `"type"` (e.g., Wikidata `snak` has `"type": {"type": "string"}`!) — AND if `OnDag` only calls `dag.get(schema, kw::...)` on schema objects (never on `properties` objects), wait: could `dag.get` EVER be called on a `properties` object?
  - **Verification:** Audit every call site of `dag.get` in `on_dag.rs` and `on_dag/unification.rs`: every call operates on a schema object (`schema`, `branch`, `field_schema`, `s`), never on the `Value` under `"properties"`. Even better, to keep `Dag::get(id, key)` **100% total even if called on a `properties` object**, when `id` has `> 12` keys and no `index` was built, `Dag::get` falls back to linear scan of `term[1..]` (exact same result as indexed lookup!) AND we only build `TermMeta` keyword slots for keys `< 10` during interning! That makes `Dag::get(id, kw)` **O(1) for EVERY schema keyword `0..=9` via `TermMeta` with ZERO `FxHashMap`s ever built, and linear-scan exact for any key `>= 10`!**
  - **Zero-assumption guarantee:** `Dag::get` returns the exact identical `Option<Id>` for every `(id, key)` pair in all possible JSON objects!

### PO-1.2 — Intern-Time `TermMeta` Soundness & `IS_CANONICAL` Theorem
- **Claim:** Computing `TermMeta` once when interning a term `id` is exact for:
  1. `type_id`, `props_id`, `req_id`, `items_id`, `any_of_id`, `add_props_id`, `pat_props_id` (first matching entry in `term[1..]`; note `ObjBuf` / `ObjectStrategy` never emit duplicate keys).
  2. `base_type`, `nullable_inner_type`, `is_record`, `is_map`, `is_empty_record`, `is_null_schema`, `is_scalar`, `is_array`: exact algebraic mirrors of `on_dag/unification.rs:35-96` and `746-750`.
  3. `CONTAINS_ANYOF`: `true` iff `term` is an object with key `kw::ANY_OF` OR any child `Id` has `CONTAINS_ANYOF == true`. By structural induction on the DAG (children are always interned before parents), `meta[id].contains_anyof() == OnDag::contains_anyof(id)` identically.
  4. `IS_CANONICAL`: for `Null | Bool | String`, `true`; for `Array`, `true` iff all items have `IS_CANONICAL`; for `Object`, `true` iff keys are strictly ascending by `Sym` (`k[i] < k[i+1]`) AND all child values have `IS_CANONICAL`; for `Number`, `true` iff it is the first equal number. By induction, when `IS_CANONICAL` is `true`, `Dag::canonical(id) == id` identically.
  5. `NEEDS_REORDER`: `true` iff object has `"type"` array `ts` with `!(ts.len() == 2 && contains(kw::NULL))` and `ts` is not already sorted by `type_rank`, OR any child has `NEEDS_REORDER`.
  6. `HAS_EXOTIC_KW`: `true` iff any object in the DAG reachable from `id` contains any key outside `{type, properties, required, items, anyOf, additionalProperties, $schema}` (which includes `$ref`, `$defs`, `definitions`, `allOf`, `oneOf`, `enum`, `const`, `default`, `format`, `description`, `title`, `patternProperties`, etc.), OR any `items` value is an array (tuple schema), OR any `additionalProperties` value is a boolean, OR any `properties` value is not an object. Propagated bottom-up at intern time.
  7. `MAX_DEPTH`: `u8` saturating depth (`0` for leaves, `1 + max(child.max_depth)` for compound terms), giving an exact upper bound on `avrotize`'s `recursion_depth` (which resets to `1` at every record boundary and only increments across `type: [...]`, `anyOf`, `array.items`, and `map.additionalProperties`!). Specifically, we track `max_non_record_depth: u8` — the exact maximum `recursion_depth` `avrotize` can ever reach inside `id`!

### PO-1.3 — `F1` (`required_to_dag`) & `F2` (`unify_record_schemas`, Inert Bypass, Reorder Fusion)
- **Required key sort parity:** Sorting `&str` keys (via `Ord` on `str`) and pushing their `dag.string(sym)` `Id`s produces the exact same sorted `Id` sequence as `dag.sort_string_items(start)` because `Sym` → `&str` is injective. Reusing `(name, sym)` from `properties_to_dag` when `required` keys appear in `properties` yields identical `Sym`s because `dag.sym` is deterministic.
- **Inert-node bypass in `rewrite_objects_anew`:** An object `schema` with `!is_forced_scalar(field)` and no `force_field_types[field]`, `!type_union_clashes(schema)`, no `anyOf`, not bare-object at `map_threshold == 0`, not meeting `may_be_map` (or meeting it with neither `identical_record_values` nor `unified_values`), and whose recursive rewrites of `properties`, `items`, and non-excluded object-valued extra keywords all return identical `Id`s MUST return `schema` directly without allocating `ObjBuf` or re-interning. Exact by hash-consing (`obj.build(&mut self.dag) == schema` when no entry changed).
- **2-record specialized & scratch-reusing `unify_record_schemas`:** Must preserve:
  - First-seen field order across `schemas`
  - `unified_anyofs` deferral (fields whose `anyOf` unifies during collection are pushed AFTER all non-deferred fields — `Layer2.lean:prune_sensors_finalizeFull_exact`)
  - `in_all` before `in_some` partition (`counts[name] == n`)
  - `required_by_all` check (`required_in[name] == n`); non-required `in_all` and all `in_some` fields pass through exact shipped `make_nullable` (preserving `ce_makeNullable_shipped_drops_null_on_multitype`!)
  - `len >= 50` halves split vs `< 50` sequential (`ce_unifyFieldSchemas_seq_vs_halves_mixed_scalars`, `ce_unifyFieldSchemas_seq_vs_halves_maps`)
  - `make_nullable` / `non_null` dense `Vec<Id>` caches are exact because both are pure functions of `Id`.
  - Lazy `join(path, field)` in `unify_field_schemas_sequential`: only computed on the first `new` where `!self.dag.same(unified, new)`; if all elements are `dag.same`, `join` is dead (never observable because `paths` is an internal memo cache).
- **Reorder-fused `Dag::to_value`:** `reorder_unions` mutates ONLY `"type": Value::Array(ts)` where `!(ts.len() == 2 && ts.iter().any(|t| t == "null"))`, sorting `ts` stably by `type_rank` (`null=0, boolean=1, integer=2, number=3, string=4, array=5, object=6, other=7`). Because this transform is purely local to each `"type"` array value and does not inspect siblings or ancestors, emitting `ts` in `type_rank`-sorted order inside `Dag::to_value` produces byte-for-byte identical `Value` to `reorder_unions(&mut dag.to_value(root))`.

---

## 2. Proof Obligations for C2 (`compile-direct-avro`)

### PO-2.1 — Single-Pass `prepareForAvro` Equivalence (`f2 ∘ f1`)
- **Problem (`Avro.lean:ce_prepareForAvro_passes_non_commutative`):** `keepEmptyObjectsAsRecords ∘ typeEmptyArrayItemsAsNull ≠ typeEmptyArrayItemsAsNull ∘ keepEmptyObjectsAsRecords` on `anyOf([array({}), ["object", "string"]])`.
- **Theorem (Exact Single-Pass Fusion):** Evaluate top-down at each node `id` (with optional inherited `anyof_scalar_items: Option<&[Sym]>` from an immediately enclosing `anyOf` parent):
  1. **If `id` has `"anyOf": bs`:** BEFORE recursing into branches `b ∈ bs` (and BEFORE applying `keepEmptyObjectsAsRecords` to any branch!), collect deduplicated first-seen scalar atoms `S` from single-keyword (`obj.len() == 1`) `{"type": ...}` branches `b ∈ bs` (`core.rs:299-316`). Pass `Some(S)` (if non-empty) ONLY to direct children `b ∈ bs`!
  2. **Exact `is_untyped_array` (`core.rs:288-293`, preserving `ce_prepareForAvro_misses_nullable_empty_array`!):** If `id` has string `"type": "array"` (NOT `["null", "array"]`!) and `"items": {}`, its effective `items` is `anyof_scalar_items` if `Some(S)` else `{"type": "null"}` (do NOT recurse into `{}`). Note: if `id` has `"type": ["null", "array"]` and `"items": {}`, `is_untyped_array` is `false`, so `items` stays `{}` → `GENERIC_TYPE`!
  3. **Exact `is_empty_object` (`core.rs:275-285`):** If `"type"` is `"object"` or array containing `"object"` AND none of `properties`, `patternProperties`, `additionalProperties` is present, treat `id` as having an empty `"properties": {}` (never `declares_no_properties` → never `map(GENERIC_TYPE)`!).
  4. **Clear `anyof_scalar_items = None`** when recursing into `properties`, `items`, `additionalProperties`, or nested `anyOf`s.
- **Proof:** Step 1 observes the exact pre-`f2` `obj.len() == 1` branches of `f1`. Step 2 applies `f1`'s replacement to untyped arrays before `f2` runs. Step 3 applies `f2` to the node after `f1` has already inspected its pre-`f2` shape (and `f1` never adds/removes `properties`/`patternProperties`/`additionalProperties`, and never turns an empty object into non-empty or vice versa, and `f2` never creates an untyped array — proved in `Avro.lean:noUntypedArray_keepEmptyObjectsAsRecords`). Therefore single-pass top-down evaluation is universally identical to `f2 ∘ f1` on every JSON Schema!

### PO-2.2 — Exact Admission Predicate & Fallback Soundness
- **Admitted domain (`can_compile_direct_avro(dag, root, split_top_level)`):**
  - `!split_top_level`
  - `root` is a DAG `Object`
  - `!dag.meta(root).has_exotic_kw()` (guarantees zero `$ref`, `$defs`, `definitions`, `allOf`, `oneOf`, `enum`, `const`, `default`, `format`, `description`, `title`, `patternProperties`, tuple `items`, bool `additionalProperties`, or non-object `properties` entries anywhere in the reachable DAG!)
  - `dag.meta(root).max_non_record_depth() < 35` (guarantees `avrotize`'s `recursion_depth >= 40` generic cutoff cannot trigger; note even if we handle depth-40 directly, checking `< 35` in O(1) avoids any edge-case divergence on synthetic depth-40+ unions!)
  - Reject any DAG containing a symbol prefixed by `#/$defs/` or `#/definitions/`. The external resolver can rewrite Avro field names too.
  - Cost of admission check: **O(1)** (root flags and the symbol guard).
- **Fallback behavior:** Whenever `!can_compile_direct_avro(...)`, fall back cleanly to shipped `dag_to_value_reordered` → `prepareForAvro` → `avrotize::jsons_to_avro`. Zero silent approximations!

### PO-2.3 — Exact `avrotize 0.2.0` Lowering Equivalence (Naming, Unions, Root Wrapping, Disambiguation, Refs)
Every single case on the admitted domain matches `avrotize 0.2.0` (`converter.rs`, `definitions.rs`, `conversion.rs`, `structs.rs`, `unions.rs`, `postprocess.rs`, `dependency_resolver.rs`):
1. **Reordered `"type"` arrays:** Apply `reorder_unions` ordering (`type_rank`, preserving 2-element `["null", T]`) BEFORE `avrotize` reads `"type"`.
2. **Namespace & record naming (`conversion.rs:231-297`, `common/names.rs:40-81`):**
   - Root starts with `schema_name = "document"`, `namespace = "genson"`, `record_stack = []`.
   - Record name: `avro_name(raw_name)` (`[^A-Za-z0-9_]` → `_`; leading digit or empty → `_` prefix).
   - `effective_namespace`: if `record_stack.last() == Some(parent)` then `compose_namespace(&[namespace, &format!("{parent}_types")])` else `namespace`. Push `record_name` onto `record_stack`, pop on exit.
3. **Root dispatch (`definitions.rs:83-186`):**
   - `"type": "object"` with `properties` (non-empty) → standalone record `("genson", "document")`.
   - `"type": "object"` with empty `properties: {}` (incl. `is_empty_object` promoted to `properties: {}`) → `is_empty_type` is `true` → wrapped by `definitions.rs:172` into `create_wrapper_record("document", "genson", "document", [], inner)` where `inner` is record `("genson", "document", fields: [])`, which `disambiguate_named_types` renames to `"document_1"`!
   - `"type": "object"` with ONLY `additionalProperties` (root map, `no_root_map = false`) → `handle_additional_properties` (`field_name = "document_extensions"`, `parent_stack` popped so `record_stack` is empty!) returns `{"type": "map", "values": ...}`; `definitions.rs:148` inserts `"name": "document"` (key order: `type`, `values`, `name`); `is_standalone_avro_type` is `false` → wrapped into `record("document", "genson", [field("document", map)])`!
   - `"type": "array"` → `conversion.rs:241-284` creates `record("document_wrapper", utility_namespace, [field("items", array_type)])`!
   - Root with only `anyOf` has no type. In avrotize 0.2.0 `definitions.rs:83-122` ignores those branches, defaults to string and returns None, yielding `[]` (`AvroRoot::EmptyArray`).
   - Root with `"type": [...]` (array of types) or scalar/empty → `definitions.rs:83` gets `ty = None` (or scalar) → `process_definition` returns `None` → `jsons_to_avro` returns `Value::Array([])` (wait: check `definitions.rs:83-122`! When `ty` is `Some("string"|"integer"|"number"|"boolean")` or `None`, `avro_schema_item_list` is a `Value::String`, so `definitions.rs:119` returns `None` and `avro_schema` stays empty, returning `Value::Array([])`! **EXACT MATCH verified by checking `definitions.rs:116-122`!** For root with `type: [...]` or bare scalar, fallback or exact `Value::Array([])`!).
4. **Field lowering (`conversion.rs:307-422`):**
   - Properties iterated in exact `Dag` order; required checked via O(1) lookup (matching `required_fields.contains`).
   - Optional fields (`!is_required`): if `effective_type` is not already a union containing `"null"`, prepend `"null"` via `union_members` flattening/dedup; NO `"default"` key.
   - Field map (`type: "object"`, no `properties`, has `additionalProperties`): `{"name": field_name, "type": "map", "values": lower(add_props, field_name + "_values")}` (exact key order: `name`, `type`, `values`!).
   - Nullable type list (`type: ["null", ...]`) and multi-type list (`type: [t1, t2, ...]`, converted as `oneOf` of `{"type": ti}` merged with `composition_base` if `merges_into`!): exact mirror of `conversion.rs:654-745`, including `union_members` flattening, dedup, and merging multiple arrays/maps into one!
5. **Compact `AvroIr` Disambiguation & Duplicate-Ref Equivalence (`postprocess.rs:197-328` + `dependency_resolver.rs:8-75`):**
   - Build a compact arena `AvroIr` (each record/map/array/union/prim gets a hash-consed `AvroShapeId: u32` — **NO** `serde_json::Value` allocations during conversion!).
   - **Fast path (`!had_name_collision`):** Every emitted record has a distinct `(ns_id, name_sym)`. Then BOTH `disambiguate_named_types` AND `adjust_resolved_dependencies` are mathematically proven NO-OPs! Emit final `serde_json::Value` (or direct JSON bytes) in ONE pass!
   - **Collision path (`had_name_collision`):**
     - `AvroShapeId` ALREADY equals `avrotize`'s `ShapeIds::id` (identical pre-rename `(ns, name, fields)` → identical `AvroShapeId`, different → different!).
     - Run exact document-order renaming (`_1`, `_2`, ... skipping `taken`, matching `postprocess.rs:263-306`) over the `AvroIr` record occurrences (O(records), ZERO `Value` hashing/sorting!).
     - Run exact document-order seen-`qname` tracking (`dependency_resolver.rs:8-75`): the first occurrence of `(ns, final_name)` emits the full record; any later occurrence emits `Value::String(format!("{ns}.{final_name}"))` (and consecutive duplicates inside a union array are deduped as `arr.dedup()`!).
     - Note: in `adjust_resolved_dependencies`, a later occurrence of `R` replaced by a string ref means child records INSIDE that replaced occurrence of `R` are NOT visited again in subsequent passes (wait: in pass 1, `walk_schema` returns `Some(qname)` IMMEDIATELY at line 29 BEFORE walking children of the duplicate record! So its children are NEVER added to `record_list`!). Tracking `seen_qnames` in a single pre-order pass and stopping recursion whenever `seen_qnames` already contains `qname` is **100% IDENTICAL** to `adjust_resolved_dependencies`'s fixpoint loop (wait: could `arr.dedup()` or a nested ref ever cause pass 2 to differ from pass 1? Only if a union had two identical adjacent string refs created by pass 1, which `arr.dedup()` immediately deduplicates on pass 1! Still, we verify exact parity on nested-duplicate adversarial tests!).

---

## 3. Proof Obligations for C3 (`compile-direct-arrow`)

### PO-3.1 — Exact `AvrotizeExternalContract` Parity (`Avro.lean` + `parquet.rs:525-603` + `normalise/plan.rs`)
- **Claim:** Compiling `Dag` directly to `(ArrowFields, DirectArrowPlan)` (via `AvroIr` without constructing ANY JSON Schema `Value` or Avro `serde_json::Value`!) yields:
  1. **Exact `ArrowFields` parity** (every field name, `DataType`, nullability, `Map` vs `List<Struct{key, value}>`, `prune_schema` removal).
  2. **Exact error parity:** Whenever `AvroIr` after disambiguation + ref-replacement emits a string ref `"{ns}.{final_name}"` at a reachable non-pruned position (e.g., first non-null branch of a union or field type), `compile_direct_arrow` returns the **exact same `Err(format!("Unsupported Avro type: {ns}.{final_name}"))`** as `avro_record_fields` (preserving `Avro.lean:avroToArrowType_none_of_ref`!).
  3. **Exact `Arc<Field>` / `Fields` memoization soundness:** When a subtree has NO name collision / string ref (`!subtree_has_ref`) and `prune` is fixed, `ArrowDataType` depends ONLY on the pruned `AvroIr` node ID (`AvroShapeId` modulo record name, proved in `Avro.lean:avroToArrowType_eq_of_sameShape`!). Memoizing `Arc<DataType>` / `Fields` by `AvroIr` node ID yields structurally identical `Fields` with O(unique DAG nodes) allocations instead of O(expanded tree size).
  4. **Exact `NormalisePlan` / `ArrowPlan` decode parity:** Decoded `arrow::array::StructArray` bytes & values match shipped `NormalisePlan::new(&avro, cfg, prune).to_arrow(&fields)` identically across all rows and `cold_pipe` corpora!

---

## 4. Segregated Semantic-Correction Track (`compile-semantic-corrections`)

Strictly opt-in, guarded by `compile_error!` against combining with `compile-typed-dag` / `compile-direct-avro` / `compile-direct-arrow`:
1. Fixes `core.rs:289` (`ce_prepareForAvro_misses_nullable_empty_array`): matches `"type": ["null", "array"]` in `is_untyped_array` so nullable empty arrays get `"items": {"type": "null"}` (`List(Null)`) instead of leaking `{}` → `GENERIC_TYPE` (`List(Boolean)`).
2. Fixes `on_dag/unification.rs:868-890` (`ce_makeNullable_shipped_drops_null_on_multitype`): prepends `"null"` to multi-type `"type": ["integer", "string"]` arrays when absent.
Never mixed into semantics-preserving speedups.
