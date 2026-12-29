# Proof Obligations for Claims Typed-DAG Candidates

All candidates on `research/claims-typed-dag` are strictly semantics-preserving against `master@ae35c7a` (`Rewrite::Dag` and `Rewrite::Values`, both JSON and Avro, both Arrow map encodings, and exact decoded `StructArray` + ordered pruned values).

## PO-1 — Tagged Immediate IDs & Arena Soundness (`R1`, `R2`)

1. **Injectivity & non-overlap:** Tagged immediate IDs (`STR_TAG | sym`, `TYPED_TAG | kw`, `NULLABLE_TAG | kw`, fixed constants for `null`/`false`/`true`/`{}`/`[]`) occupy disjoint bit-prefixed spaces from compound arena IDs (`0..MAX_ARENA_ID`), reserving `UNSET = u32::MAX`. Exhaustion checks panic inside the public inference `catch_unwind` boundary without UB or silent truncation (`0` `unsafe`).
2. **Exact static keywords (`0..18`):** `dag.sym(s)` returns `i as Sym` iff `s == kw::WORDS[i]`, matching `Dag::new()`'s exact pre-interning order. `dag.name(sym)` returns `kw::WORDS[sym as usize]` for `sym < 18` and `&sym_buf[s..e]` otherwise.
3. **Exact `record_avro.rs` contract:** Without modifying a single byte of `genson-core/src/schema/record_avro.rs`, `dag.as_object(id)`, `dag.get(id, key)`, `dag.as_array(id)`, `dag.as_sym(id)`, `dag.is_sym(id, sym)`, `dag.name(sym)`, `Dag::new()`, and `dag.intern_value(&Value)` preserve exact behavior for every schema (both admitted and refused).

## PO-2 — Order-Independent Equivalence Hash & Shadow-Free `Dag::same` (`R1`, `R2`)

Let `canon(id)` denote the mathematical canonical JSON value of `id` (objects' entries sorted by `Sym`, numbers mapped to the first equal `serde_json::Number`, arrays preserving order).
1. **Hash invariance theorem:** Define `canon_hash(id): u64` bottom-up:
   - `Null`, `Bool(false)`, `Bool(true)`: distinct fixed 64-bit constants.
   - `String(sym)`: `splitmix64(TAG_STR ^ sym as u64)`.
   - `Number(idx)`: `splitmix64(TAG_NUM ^ first_equal_idx as u64)` where `first_equal_idx = numbers.iter().position(|m| m == n)`.
   - `Array(items)`: order-sensitive hash fold over `(TAG_ARR, items.len(), [canon_hash(x) for x in items])`.
   - `Object(entries)`: commutative & associative additive hash `mix(TAG_OBJ, entries.len(), sum_{k,v} splitmix64(k as u64, canon_hash(v)))` wrapping mod $2^{64}$ (combined with XOR-folded secondary mix for extra collision resistance).
   - **Soundness:** If `canon(a) == canon(b)`, then `a` and `b` have identical tag, identical length, identical ordered child canonical hashes (arrays) or identical multiset of `(k, canon_hash(v))` pairs (objects), hence `canon_hash(a) == canon_hash(b)`. Contrapositively, `canon_hash(a) != canon_hash(b) ==> !same(a, b)` with **zero false negatives**.
2. **Zero false positives:** Whenever `a != b && canon_hash(a) == canon_hash(b)`, `same(a, b)` executes exact recursive order-independent structural comparison (`eq_canonical_exact(a, b)`):
   - Different tags or lengths → `false`.
   - `Number` → compare `first_equal_idx`.
   - `Array` → element-wise `same(a[i], b[i])`.
   - `Object` → every `(k, va)` in `a` matches `(k, vb)` in `b` with `same(va, vb)` (handling the rare duplicate-key edge case by checking multiset/sorted `(k, v)` parity if keys repeat; standard JSON objects have unique keys).
   - Memoized in a compact cache keyed by `(min(a, b), max(a, b))` ONLY for hash-matching pairs, allocating **zero** throwaway terms in `term_pool`.

## PO-3 — Fast `F1` Placeholder Handling, Prefix-Keyed Sort, and Deferred `Required` (`R1`, `R2`)

1. **Exact placeholder key order (`R1`, `R2`):** In `ObjectStrategy::to_dag`, `extra_keywords` produced by `absorb_interned_keywords` contains only placeholder keys `"properties": {}` and/or `"required": null`. Emitting keys directly in the exact order `to_schema` produces:
   - `{"properties": {}, "required": null}` → `[properties?, required?, type]` (dropping `required` if `!writes_required()`, inserting `type` at end if absent — matching `schema.insert(kw::TYPE, ...)` in `to_dag_with_keywords`!).
   - `{"properties": {}}` → `[properties?, type, required?]` (when `required` was NOT in `extra_keywords`, `schema.insert(kw::REQUIRED, ...)` appends it AFTER `type`!).
   - Any other `extra_keywords` (e.g. `$schema`, `title`, non-empty `properties`/`required` values, `patternProperties`, `additionalProperties`) falls back immediately to the exact general `to_dag_with_keywords` path!
2. **8-byte big-endian `sym_prefix: u64` ordering theorem (`R1`):** Let `prefix(s)` be the first 8 bytes of `s.as_bytes()` zero-padded on the right, interpreted as a big-endian `u64`.
   - If `prefix(a) < prefix(b)`, let `i < 8` be the first differing byte. Either `i < min(a.len(), b.len())` with `a[i] < b[i]`, or `a.len() <= i < b.len()` with `b[i] > 0` (meaning `a` is a proper prefix of `b`). In both cases `a.as_bytes() < b.as_bytes()`.
   - If `prefix(a) == prefix(b)`: if `a.len() <= 8 && b.len() <= 8`, any trailing bytes of the longer string must be `0x00`, so `a.len().cmp(&b.len())` is exact even with embedded NULs! Otherwise compare `a.as_bytes().cmp(b.as_bytes())`.
   - **Result:** 100% identical total order to `str::cmp` for all UTF-8 strings including embedded NULs and multi-byte Unicode.
3. **Exact `ReqRepr::All` & deferred `required` sort (`R2`):**
   - `ObjectStrategy` tracks `required_from_schema: bool` (false by default; set to `true` only in `merge_required` / `add_schemas` — zero cost in `add_object` / `absorb_interned`). When `!required_from_schema`, every key in `required_properties` was inserted alongside `properties`, so `req.len() == properties.len()` proves `req == properties.keys()` identically (`ReqRepr::All`).
   - When `required` is `SortedOnEmit` (`All`, `Mask64`, or unsorted `Sym` slice from `F1`), `canon_hash` and `same(a, b)` must treat `required` as a **sorted JSON array**:
     - `SortedOnEmit` vs `SortedOnEmit`: equal iff their required `Sym` sets are identical (exact, because alphabetical sorting of a set of distinct `Sym`s is a bijection!). Note: `canon_hash` of `required` is **array-order-sensitive** when comparing against an `Explicit` (F2b-unified, `in_all`-ordered) record!
     - Therefore, for `SortedOnEmit` records, `canon_hash` MUST either compute the exact order-sensitive hash of the alphabetically sorted `required` (or `SortedOnEmit` records with `>= 2` required keys whose `props` order is NOT already sorted use a canonical-order-independent `Record` hash tag that triggers `same_canonical_exact` when comparing a `SortedOnEmit` record against an `Explicit` record!). Specifically: if `Record` hashes its `required` field by the **commutative set hash** of its required `Sym`s (strictly coarser than ordered array hash!), then `canon(a) == canon(b) ==> set(req_a) == set(req_b) ==> hash(a) == hash(b)` STILL HOLDS WITH ZERO FALSE NEGATIVES, AND `same_canonical_exact` verifies exact ordered array equality (sorting `SortedOnEmit` only on the rare hash-matching `SortedOnEmit` vs `Explicit` pair) with ZERO FALSE POSITIVES!
   - When a `SortedOnEmit` record survives to `F3` (`to_value` / `to_value_reordered`), its `required` keys are sorted lexicographically via `sym_prefix` before emitting `Value::Array`.

## PO-4 — Exact Unification Order & `Layer2.lean` Invariants (`U1`)

1. **First-seen field order & `unified_anyofs` deferral:** In `unify_record_schemas`:
   - `counts[name]` counts all records containing property `name` (whether its schema had `anyOf` or not).
   - If a record's normalized property schema has `anyOf` AND `unify_anyof_schemas(&any_of, name)` returns `Some(unified)`, `(name, unified)` is deferred to `unified_anyofs` and pushed to `fields` AFTER all non-deferred occurrences across all `schemas`! If `unify_anyof_schemas` returns `None`, the original `field_schema` is pushed in place.
   - Pre-resolving `unify_anyof_schemas` in exact `(schema_idx, prop_idx)` order is sound because `unify_anyof_schemas(&any_of, name)` depends only on `(OnDag, any_of, name)` and never reads `fields`/`at`/`counts`/`required_in`.
   - When no input record has `contains_anyof`, the entire `anyOf` check is skipped in O(1).
2. **`in_all` before `in_some`, `required_by_all`, and duplicate-`required` guard:**
   - Fields with `count == schemas.len()` are emitted first in first-seen `fields` order, followed by `count < schemas.len()` in first-seen `fields` order.
   - `required_by_all(name)` holds iff `req_count == schemas.len()`. To preserve exactness even if a hand-crafted exotic JSON schema repeats a key in `required: ["a", "a"]`, increment `req_count` per entry in `required` identically to `unification.rs:484`.
3. **Exact `len < 50` sequential-vs-halves split & `make_nullable` semantics:**
   - Never deduplicate `schemas` before `unify_field_schemas` (`STOP-1`).
   - Never shortcut `unify_pair(a, a) -> Some(a)` (`STOP-2`).
   - Preserve exact shipped `make_nullable` multi-type behavior (`Some(t) if as_array(t).is_some() => schema`) and exact `type_rank` union ordering.
4. **Pre-interned config syms:** `OnDag::new` only pre-interns config names (`force_field_types`, `force_scalar_promotion`, `no_unify`, `force_parent_field_types`) when those config maps/sets are non-empty, adding zero symbols or allocations on default configs! Note: pre-interning a config name into `dag` does not alter any emitted schema term, `Sym` string values, or canonical ordering (wait: check `Dag::canonical`! `Dag::canonical` only compares `canonical(a) == canonical(b)` which is invariant under any bijection of `Sym` IDs! What about `entries.sort_unstable_by_key(|&(k, _)| k)`? Still a bijection on `Sym` — wait: pre-interning config syms into `dag` WOULD add `Sym`s to `dag.sym_spans`! Better: look up config keys ONLY when `config` sets are non-empty via a `FxHashMap<&str, ...>` or check `dag.lookup_sym(name)` lazily WITHOUT mutating `dag`'s symbol table, OR pre-intern into `OnDag`'s own `FxHashSet<Sym>` via `dag.lookup_sym` after `F1`! Even cleaner: `lookup_sym` after `F1` adds ZERO unused symbols to `dag`, and only matches symbols that actually exist in the schema!).
