# Shipped `genson-core` Semantics Specification

*Baseline:* `lmmx/polars-genson` `master` @ `7b97888a734f96d6ccd568a9b6c2d59821e59be3`  
*Archaeology reference (read-only):* `research/perf-archaeology` @ `5d32c9ab970462992be551eefe953068c4bda643`  
*Formalization:* [`lean/Genson/Syntax.lean`](../lean/Genson/Syntax.lean), [`lean/Genson/Reference.lean`](../lean/Genson/Reference.lean)

Every claim carries an explicit epistemic label (`proved` / `verified` / `measured` / `refuted` / `open`), matching the convention in `lmmx/upigz`.

---

## 1. Two-Layer Architecture

Shipped `genson-core` splits schema inference into two distinct layers:

1. **Layer 1 — Evidence collection (record interpretation):**
   - `genson-core/src/genson_rs/` builds a `SchemaNode` tree holding every object key as an explicit property entry (no map/record classification yet, except `apply_force_field_types_to_node` in the parallel path when `force_field_types` contains `"map"`).
   - Sequential path (`GENSON_PARALLEL=0` or `len < 10`, `genson-core/src/schema.rs:23, 246-283, 866-881`): folds each document via `SchemaNode::add_object`.
   - Parallel interned path (`len >= 10` and supported rows, `schema.rs:515-581`, `genson_rs/interned.rs`): lexes each row into hash-consed `RowState`s, deduplicates rows by `u64` schema hash keeping first occurrence, then calls `SchemaBuilder::add_interned_row_chunks`.
   - Parallel fallback path (`schema.rs:380-508`): builds per-row `SchemaBuilder`, applies `apply_force_field_types_to_node` if any field is forced to `"map"`, deduplicates by `schema_hash`, then merges via `SchemaBuilder::add_builders`.
2. **Layer 2 — Finalization (classification, unification, presentation):**
   - `rewrite_merged` (`schema.rs:784-826`): runs `preprocess_force_field_types`, then `rewrite_objects` (via `OnDag` when `debug == false` or `Value` when `debug == true`).
   - `reorder_unions` (`schema.rs:85-111`).
   - Optional Avro conversion (`schema.rs:208-227, 888-906`): `type_empty_array_items_as_null`, `keep_empty_objects_as_records`, `avrotize::converter::jsons_to_avro`.

**Critical observation (from `5d32c9ab`):** On real Wikidata rows (`rows200`), Layer 1 holds 13,136 nodes/row (812 slim) before Layer 2 collapses the 11 map paths to 53 nodes/row (40 slim).

---

## 2. Exact Semantic Rules with Source Anchors

### 2.1 Stable Property Ordering & Keyword Ordering
- **JSON parsing (`genson_rs/mod.rs:24-27`):** Uses `simd_json::to_tape` so object keys are visited in exact document order (even for objects with >32 keys, unlike `BorrowedValue`).
- **Duplicate keys within one object (`strategy/object.rs:124-131`, `interned.rs:661-681`):** First occurrence fixes key position; subsequent occurrences merge their value schema into the existing property node.
- **Property ordering across documents (`strategy/object.rs:7, 124-131, 817-826`):** `OrderMap<String, SchemaNode, FxBuildHasher>` preserves **first-seen order**. Merging `a` then `b` keeps all keys of `a` in order, followed by new keys of `b` in order (a **left-regular band**, NOT commutative).
- **Required array ordering (`strategy/object.rs:361, 895`):** `required` is sorted lexicographically (`sort()` / `sort_string_items`), making it order-insensitive.
- **Top-level keyword ordering (`strategy/object.rs:88-109, 401-419, 613-631`):**
  - Sequential `add_object` leaves `extra_keywords` empty, so `to_schema` emits `["type", "properties", "required"]`.
  - `SchemaNode::absorb` calls `absorb_keywords_and_required`, recording `"properties"` and `"required"` placeholders into `extra_keywords`, so `to_schema` emits `["properties", "required", "type"]`!
  - `ObjectStrategy::unintern` (`strategy/object.rs:656-663`) strips those placeholders when uninterning a forced row.
- **Strategy ordering & `anyOf` (`node.rs:196-203, 648-691`):**
  - Bare strategies (emitting only `{"type": t}`) are collapsed into one `{"type": t}` or sorted `{"type": [t1, t2, ...]}` placed **last**.
  - Non-bare strategies (`List`, non-empty `Object`, etc.) stay in first-seen order ahead of bare strategies.
  - During `SchemaNode::absorb` on a node with `>= 2` strategies, `schema_order` reorders bare strategies after non-bare ones, which can reorder `Object` (when bare vs non-empty) relative to `List`.

### 2.2 Requiredness & Absence vs Null
- **Collection (`strategy/object.rs:133-144`):**
  - First object initializes `required_properties = Some(keys_of_object)`.
  - Every subsequent object intersects `required_properties` with its keys.
  - Absent key → removed from `required`, field schema is NOT made nullable by Layer 1.
  - Present `null` value → key stays in `required`, field schema adds `"null"` strategy (e.g. `["null", "integer"]`).
- **Empty `required` distinction (`strategy/object.rs:29-30, 633-647`, `builder.rs:98-111`):**
  - `required_properties = None` means "no object has been seen yet" (identity element).
  - `required_properties = Some({})` means "at least one object was seen with no common keys" (absorbing zero).
  - `to_schema` omits `"required": []` unless `include_empty_required` is true. Consequently, `SchemaBuilder::add_builder` under `schema_uri = Some("AUTO")` falls back to `self.add_schema(other.to_schema())` (`builder.rs:109`), which **drops empty `required`** and loses optionality information!
- **Record unification `required` — `5d32c9ab` vs `master`:**
  - At `5d32c9ab` (`research/perf-archaeology`, `unification.rs:533-565` then): a field was marked `required` if it appeared in `properties` of every input schema — ignoring each input's own `required` list. Under pairwise/parallel merging, unified schemas list every field seen so far in `properties`, causing optional fields to become `required` again (**10,040 / 64,293 violations** on `rows200`!).
  - At `master` (`7b97888`, `unification.rs:633-750`): fixed to track `required_in` across input schemas; a field is `required` iff every input schema requires it, and otherwise is passed through `make_nullable`.
- **Normalization absence vs null (`normalise.rs:125-132`):**
  - Missing field against a **non-nullable** record Avro schema normalizes to a **struct of nulls**.
  - Missing field against a **nullable** record Avro schema normalizes to **`null`**.
  - In `5d32c9ab`, this caused `49,566` spurious structs of nulls on `rows200` and `1,676 / 1,676` sampled value-less snaks in published `wikidata-claims`.

### 2.3 Arrays
- **Homogeneous list (`strategy/array.rs:37-171`):** All elements across all arrays merge into a single `items` `SchemaNode`.
- **Empty array:** Produces `{"type": "array", "items": {}}`.
  - Avro fixup (`schema.rs:238-252`): replaces `{}` with `{"type": "null"}` (or scalar union types if sibling of scalars in `anyOf`).
  - During `unify_array_schemas` (`unification.rs:361-377`), absent/`{}` items constrain nothing.
- **Parallel split inside long arrays (`strategy/array.rs:12, 113-134`):** Arrays with `>= 10` elements fold in parallel with `rayon` and reduce via `SchemaNode::absorb`. `interned.rs:612-614` explicitly refuses (`Err(Invalid)`) long lists whose items contain both an object and a list because parallel reduction order is rayon-dependent.

### 2.4 Heterogeneous Scalar Promotion & Number Widening
- **Integer vs Float (`strategy/scalar.rs:125-178`, `interned.rs:526-545`):**
  - Integers fitting in `i64` are `"integer"`.
  - Integers outside `i64` (`> i64::MAX`) and floating-point values are `"number"`.
  - Joining `"integer"` and `"number"` widens to `"number"`.
  - Note: in `map_inference.rs` / `unification.rs`, if `"integer"` and `"number"` meet via **record field unification** (`unify_field_pair`), they do **not** widen to `"number"` — `try_mixed_scalar_promotion` promotes them to `precision__integer` and `precision__number`! (Documented in issue #110 and `5d32c9ab`.)
- **Mixed scalar / scalar-vs-record promotion (`unification.rs:254-295, 770-803, 882-981`):**
  - When `wrap_scalars = true`, a scalar `t` colliding with a record or clashing scalar kind is wrapped under `{field}__{t}`.
  - With `try_mixed_scalar_promotion` (pairwise, `unification.rs:796-802`), two clashing scalars emit **non-nullable** promoted fields with no `required` array. When a third value (or duplicate) enters, `unify_record_schemas` makes them **nullable** — **non-idempotent**!
  - Under `unify_field_schemas` (`unification.rs:611-627`), `len >= 50` without scalar+object or array+other switches to `unify_field_schemas_parallel` (`unification.rs:592-607`), which uses `unify_pair` (no mixed scalar promotion across halves!).
- **`coerce_strings` (`unification.rs:809-823`):** When `true`, `"string"` does not clash with `"integer"`, `"number"`, or `"boolean"`.
- **`force_scalar_promotion` (`map_inference.rs:415-425, 521-555`):** Keeps parent objects as records and wraps listed scalar fields unconditionally (unless also in `force_field_types`).

### 2.5 Record / Map Classification & Known Divergences
In `rewrite_objects` (`map_inference.rs:266-502`), priority order is:
1. `promote_forced_scalar` (`force_scalar_promotion` and not in `force_field_types`).
2. `force_field_types`: `"map"` rewrites via `forced_map_value_schema` (falls back to `{"type": "string"}` if values cannot unify or a key is in `no_unify`; empty object → `{"type": "null"}`); `"record"` prevents conversion.
3. `type_union_clashes` / `anyOf` unification.
4. `map_threshold == 0` and empty object (not guarded by `no_root_map`) → map of `null`.
5. `force_parent_field_types == "record"` or `holds_promoted` or `is_promoted` → keep as record.
6. `may_be_map = props.len() >= map_threshold && !(is_root && no_root_map)`.
7. **Bypass (`map_inference.rs:442-449`):** `identical_record_values` converts `> 1` identical non-empty records to a map **even when `required_key_count > map_max_required_keys`!**
8. `may_be_map && few_required` → `unified_values`:
   - Checks homogeneity using `non_null_view` (`map_inference.rs:574-582`). **Bug:** returns `first = non_null_view(props[0])`, **stripping nullability** when one key is `string` and another is `["null", "string"]`!
   - **Bug (`map_inference.rs:476`):** overwrites `"type"` with `"object"`, **dropping outer `"null"`** on nullable records (`["null", "object"]`)!
   - Otherwise, if `unify_maps && !any key in no_unify`, unifies values via `check_unifiable_schemas` (or `check_unifiable_item_schemas` for all-array values).
9. Early forced-map rewriting in parallel non-interned path (`schema.rs:459`) vs post-merge `preprocess_force_field_types` (`schema.rs:799, 817`): can diverge when a forced map contains `no_unify` keys, heterogeneous records, or `integer` vs `number`.

### 2.6 Union Ordering (`schema.rs:85-157`)
- `reorder_unions` sorts any `type` array by `type_string_rank`:
  `null=0, map=1, array=2, object/record=3, boolean=10, integer/int/long=11, number/float/double=12, enum=13, string=14, fixed=15, bytes=16, fallback=99`.
- **Exception (`schema.rs:90`):** 2-element arrays containing `"null"` are left in their original order (preserving `["null", T]`).
