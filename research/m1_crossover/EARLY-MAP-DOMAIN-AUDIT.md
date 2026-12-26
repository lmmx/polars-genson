# Exact Domain Audit: `Genson.early_map_commit_homogeneous_exact`

*Provenance:*
- Shipped baseline: `lmmx/polars-genson` `master` @ `7b97888a734f96d6ccd568a9b6c2d59821e59be3`
- Lean foundation (provisional checkpoint): `research/genson-lean-foundation` @ `e31a6b3632db3d3942769dad8b2082c88fa26ba3`
- Lean foundation (final, superseding `e31a6b3`): `research/genson-lean-foundation` @ `69993b0e5fd0709099bc516da7bea94d6b5db0e0`
- Independent cost-model ledger: `research/perf-swarm-5-cost-model` @ `0468d61ef538aa02f0508814564f4e63ee026140`

## 1. Exact Theorem Statement (`lean/Genson/Algebra.lean:2423-2448`)

```lean
theorem early_map_commit_homogeneous_exact (cfg : Config) (fieldName : String)
    (k0 : String) (ks : List String) (t : TypeAtom)
    (ht : t = .string ∨ t = .integer ∨ t = .number ∨ t = .boolean)
    (_hnoUnify : ∀ k ∈ k0 :: ks, cfg.isNoUnify k = false) :
    let ps := SchemaProps.ofList ((k0 :: ks).map (fun k => (k, JSchema.typeOnly [t])))
    let fullObj := JSchema.record false (.some ps) none (defaultRecordKwOrder true false)
    Ref.forcedMapValueSchema cfg (some fieldName) fullObj = JSchema.typeOnly [t]
```

### Exact Hypotheses (What IS Proved)
1. **Explicitly forced map ONLY** (`Ref.forcedMapValueSchema`): Assumes the caller already set `forceFieldTypes[fieldName] = .map`. It does **not** prove anything about automatic `map_threshold` classification.
2. **Single already-merged non-nullable record schema**: Operates on `fullObj = JSchema.record false (.some ps) none (defaultRecordKwOrder true false)` — *after* Layer-1 merging, with outer `nullable = false`, non-empty property list `k0 :: ks`, and `req = none`.
3. **Homogeneous single non-null scalar `TypeAtom`**: Every property value schema in `k0 :: ks` is identically `JSchema.typeOnly [t]` where `t ∈ {.string, .integer, .number, .boolean}`.
4. **No `noUnify` keys** (`_hnoUnify`): Unused in the proof body (`_hnoUnify`) because `Ref.mapValueSchema` checks homogeneity (`rest.all (fun v => nonNullView v == fv)`) *before* checking `else if noUnify`. Consequently, `noUnify` only triggers once heterogeneity appears — which is the exact mechanism behind live `CE8` (`GENSON_PARALLEL=0` `"string"` vs `GENSON_PARALLEL=1` `"number"`).
5. **Conclusion scope**: Only concludes `Ref.forcedMapValueSchema cfg (some fieldName) fullObj = JSchema.typeOnly [t]`. It does **not** directly conclude:
   - Equivalence of a streaming constructor over `docs : List JVal`
   - Preservation of outer container `properties` order, `required` sets, or keyword order (`CE1`)
   - Preservation of Avro conversion or normalization semantics (`CE10`)
   - Empty `{}` objects (`ps = .nil`) or fallback semantics upon rejection.

## 2. Explicit Non-Covered Cases & Failure Modes

| # | Case | Covered by `early_map_commit_homogeneous_exact`? | Formal Witness / Mechanism | Required Handling |
|---|---|---|---|---|
| 1 | Multi-row streaming ingestion & outer container embedding (`required`, property order) | **NO** | Single pre-merged `fullObj` only | Must be proved separately over `List JVal` (see `lean/Genson/EarlyMap.lean`, Checkpoint 3). |
| 2 | Empty `{}` objects (`{"m":{}}` mixed with `{"m":{"a":"x"}}` or all-empty `[{}]`) | **NO** | Requires non-empty `k0 :: ks` | Separate policy: `strictNonEmpty` rejects `{}`; `allowEmptyObjects` requires proving `{}` is absorbed by `homogeneous t` and yields `{"type":"null"}` when all rows are `{}`. |
| 3 | Automatic map classification (`map_threshold`, `unify_maps`, `map_max_required_keys`) | **NO** | `lb_cannot_merge_keys_before_commit_general`, `lb_mapMaxRequiredKeys_flip`, `lb_noUnify_prevents_map`, `ce_map_classification_non_monotone` | **Forbidden** to commit early without explicit `force_field_types = "map"`. |
| 4 | Non-scalar map values: records (Wikidata `sitelinks`), arrays (Wikidata `aliases`), nested claims (`claims`) | **NO** | `ht` restricts `t` to `{string, integer, number, boolean}` | `sitelinks` has records with optional `url` and mixed `badges: []` vs `["Q..."]`; Layer-1 folding loses nullability (`ce_forced_map_record_fold_loses_nullability`). |
| 5 | Inner `null` values (`{"m":{"a":1,"a":null}}` vs `{"m":{"a":1,"b":null}}`) | **NO** | Same key merges to `["integer","null"]` whose `nonNullView` is `integer` (`isNullSchema = false` -> `{"type":"integer"}`); distinct key yields `isNullSchema = true` -> `{"type":["null","integer"]}`! | Reject any inner `null` immediately and fall back to full key-tracking inference (`ce_forced_map_null_same_key_vs_distinct`). |
| 6 | Duplicate keys with mixed scalars (`{"m":{"a":1,"a":"x"}}` vs `{"m":{"a":1,"b":"x"}}`) | **NO** (only same-scalar dup is admissible) | Same key dup yields `["integer","string"]`; distinct keys yield promoted record `{"m__integer":int,"m__string":str}` | Admit duplicate keys ONLY when every value shares the identical single non-null `ScalarTag`; otherwise reject and fall back (`ce_forced_map_dup_key_mixed_vs_distinct`). |
| 7 | Outer `null` (`{"m":null}`), absent field (`{}`), non-object (`{"m":42}` / `{"m":[1]}`) | **NO** | Changes outer `required`, outer nullability, union promotion, and `CE10` normalization | Absent field affects outer `required` (must still track outer field presence!). Outer `null` or non-object rejects early-map and falls back. |
| 8 | Nested forced maps (`{"outer":{"m":{...}}}`, `{"arr":[{"m":{...}}]}`) & self-nested key-vs-field (`{"a":{"a":0}}`) | **NO** | Inner `"a"` in `{"a":{"a":0}}` is a map **key**, not a forced field (`preprocess_map_values` / `schema.rs:692-713`). Nested occurrences inside sibling objects/arrays require recursive forcing. | Reject and fall back if a forced-map field name appears at depth >= 2 anywhere in the document! |
| 9 | `force_scalar_promotion` / `force_parent_field_types` interactions | **NO** | Precedence rules in `rewrite_objects` suppress or alter map forcing | Guard admission: disallow early-map when any forced-map field intersects `force_scalar_promotion` or `force_parent_field_types`. |
| 10 | Keyword order (`CE1`) and live seq/par divergence (`CE8`) | **NO** | `merge_forced_rows` emits `{"additionalProperties":...,"type":"object"}` vs post-merge `OnDag::convert_to_map` emitting `{"type":"object","additionalProperties":...}`. `CE8`: `GENSON_PARALLEL=0` emits `"string"` vs `GENSON_PARALLEL=1` emitting `"number"` on forced-map + `no_unify` + mixed scalars. | Preserve shipped keyword order and `CE8` in all semantics-preserving performance comparisons. Keep any post-merge `CE8` fix strictly segregated! |

## 3. Preserved Layer-2 Gaps (`69993b0:research/VERIFICATION-REPORT.md`)

All three explicit gaps between `Genson.Reference` and shipped `genson-core` remain explicitly documented and **must not** be silently dropped or claimed as proved-equivalent:
1. **Anonymous scalar promotion on array items** (`prune_sensors_jsonl`, `default`): live `genson-core` promotes mixed object + `"offline"` string inside `readings` items `anyOf` using anonymous `__string` promotion.
2. **All-array map-value unification** (`wikidata_claims` config on claims datasets): live `genson-core` applies `check_unifiable_item_schemas` for all-array map values (e.g., `P813`, `P31`, `P500`, `P248`).
3. **Empty-object map conversion under `map_threshold == 0`**: live `genson-core` converts `"labels": {}` to a map when `map_threshold == 0`.

## 4. Implications for Hypothesis M1 Forecasts

- **`ref_c0_sitelinks_forced_7b97888` (-62.3% `Ir` forecast in `0468d61`)**: Wikidata `sitelinks` values are **records** (`{site, title, badges, [url]}`), **not** non-null scalars. It is **outside** the domain of `early_map_commit_homogeneous_exact`. The `-62.3% Ir` forecast actually assumed eliminating `merge_forced_rows`'s `unintern()`/`to_schema()` round-trip (2,095,648 `to_schema_value_node` calls), which is a *different* mechanism (M1-R2 / M1-R3) that must be priced and proved separately.
- **`lean_m1_compact_summary_c0` (-14.9% `Ir` forecast in `0468d61`)**: Wikidata `claims` is a deeply nested automatic-map (`map_threshold=0`, `unify_maps=true`, `no_unify={"qualifiers"}`, `force_field_types={"mainsnak":"record"}`, `force_scalar_promotion={...}`) workload — completely **outside** the domain of `early_map_commit_homogeneous_exact`, and subject to `lb_cannot_merge_keys_before_commit_general` plus Layer-2 gaps (2) and (3).
- **Real production Wikidata `labels`/`descriptions`/`aliases`**: `wikidata-pq` (`c757354`) calls these with `map_threshold=0` (NOT `force_field_types="map"`). Only when a caller explicitly passes `force_field_types = {"labels": "map"}` (or `descriptions`) do homogeneous non-null scalar maps enter the proved domain — and even then, real Wikidata contains empty `{}` rows!
