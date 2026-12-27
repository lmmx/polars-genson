# Failed Mechanisms, Counterexamples & Preserved Regressions

Every rejected mechanism, adversarial failure mode, live-vs-Lean discrepancy, and caught implementation bug from the M1 crossover experiment is preserved here with exact evidence.

## 1. Rejected Mechanisms

### F1. `M1-S1` (`strictNonEmpty` Policy) on Real Wikidata `{}` Rows
- **Hypothesis**: Commit early only when every forced-map object is strictly non-empty (`Genson.early_map_commit_homogeneous_exact` from `69993b0`).
- **Why it failed on real data** ([`data/wikidata_prevalence_census.json`](data/wikidata_prevalence_census.json)):
  - `c0.descriptions`: **4 empty `{}` rows** out of 10,000 → **rejected**!
  - `r50.labels`: **4 empty `{}` rows** → **rejected**!
  - `r50.descriptions`: **741 empty `{}` rows** → **rejected**!
  - `r90.descriptions`: **3 empty `{}` rows** → **rejected**!
- **Measured penalty** (`infer:c0_descriptions_forced`, `m1_early_strict` vs `m1_early_allow_empty`):
  - `m1_early_strict`: **`2,309,198,039 Ir`** (**`+3.46%` regression** vs baseline `2,231,995,491 Ir`), `687.12 MB` allocs (`0%` saved), `4T wall +13.71%`, `m1_reject_fallback = 1`.
  - `m1_early_allow_empty` (extended theorem in `lean/Genson/EarlyMap.lean`): **`132,121,946 Ir`** (**`−94.08%`**), `0.01 MB` allocs (`−100.0%`), `1T wall −95.74%`.
  - `r50_labels_forced`: `strict` `11.60 ms` (`+19.6%` vs baseline `9.70 ms`) vs `allow_empty` **`2.31 ms` (`−76.19%`)**.
  - **Delta on `c0.descriptions`**: strict wastes **`2,177,076,093 Ir`** on just 4 empty rows!

### F2. `M1-R1` (Naive Layer-1 Record Folding for `sitelinks`)
- **Hypothesis**: Fold record-valued forced-map entries directly into a single record summary during Layer-1 ingestion (`States`).
- **Why it failed (`CE15`, `lean/Genson/EarlyMap.lean`)**:
  - Real Wikidata `c0.sitelinks` contains `419,991` records (`{badges, site, title}`), with `2,112` rows mixing empty `badges: []` and non-empty `badges: ["Q..."]`.
  - Naive Layer-1 folding loses per-entry optional-field nullability (`required` vs `["null", T]`), corrupts `badges: []` vs `["Q..."]`, and violates `CE6` (non-associative `unify_record_pair`), `CE7` (non-idempotent scalar promotion), and `CE8` (forced-map + `no_unify`).
- **Verdict**: **STOP (semantically refuted)**. Replaced by semantics-preserving `m1-forced-dag-bypass` (`M1-R2`).

### F3. `M1-C` (Compact Claims Summary)
- **Hypothesis**: `0468d61`'s `−14.87% Ir` forecast for collapsing `claims` property keys early.
- **Why it failed**:
  1. **Pricing gate fail** ([`CONSTRUCTOR-FIRST-PRICING.md`](CONSTRUCTOR-FIRST-PRICING.md)): after restoring the `1,434,581` `tape_lex_token` leaked by offline pre-collapse and pricing constructor checks on `3,876,519` objects / `16,586,333` keys, `M1-C` drops to **`−8.62% Ir`** (0% fallback, below `stop_rules.md`'s 10%/15% gate) and **`+5.12% Ir`** (100% fallback).
  2. **Lower-bound violation**: violates `lb_cannot_merge_keys_before_commit_general` (`LowerBounds.lean:1222`).
  3. **Layer-2 gaps**: hits both Gap 2 (`check_unifiable_item_schemas` for all-array map values) and Gap 3 (`map_threshold == 0` empty-object map conversion).
- **Verdict**: **STOP — not implemented**.

### F4. Worst-Case Late-Row Fallback (`infer:late_incompat_last_row`)
- **Workload**: 1,999 homogeneous string-valued 50-key rows followed by 1 incompatible row `{"z": 1}` (`m1_admit_entry = 99,951`, `m1_admit_obj = 2,000`, `m1_reject_fallback = 1`, `m1_fallback_replay_rows = 2,000`).
- **Measured penalty**:
  - `m1_early_allow_empty`: **`100,792,641 Ir`** vs baseline `69,237,151 Ir` (**`+45.58% Ir`**, `1T wall +27.33%`, `4T wall +55.89%`, **`+315.71 Ir/entry`**).
  - Contrast with row-0 fast reject:
    - `infer:early_incompat_row0`: `m1_admit_entry = 51`, `1T wall +0.11 ms` (`+1.00%`).
    - `infer:c0_sitelinks_forced`: `m1_early_allow_empty` rejects at row 0 → **`+0.03% Ir`** (`+5.06M Ir` on `14.83B Ir`).

## 2. Refuted Unguarded Shortcuts (Formal Counterexamples)

| Counterexample | Payload / Condition | Why Shortcut Fails | Guard in `m1-early-map` |
|---|---|---|---|
| `CE8` (live seq/par divergence) | `[{"m":{"a":1}}, {"m":{"b":1.5}}]`, `force_field_types={"m":"map"}`, `no_unify={"b"}` | `GENSON_PARALLEL=0` emits `"string"`, `GENSON_PARALLEL=1` emits `"number"` | Bail out when `!config.no_unify.is_empty()` |
| `CE13` (dup-key mixed vs distinct) | `{"m":{"a":1,"a":"x"}}` vs `{"m":{"a":1,"b":"x"}}` | Dup key merges to `["integer","string"]`; distinct keys yield promoted record | Admit dup keys ONLY when every value shares the identical single non-null `ScalarTag` |
| `CE14` (inner `null` same-key vs distinct) | `[{"m":{"a":1}},{"m":{"a":null}}]` vs `[{"m":{"a":1}},{"m":{"b":null}}]` | Same-key merges to `integer` (`mode=0`/Lean) vs `["integer","null"]` (`mode=1`) | Reject any inner `null` immediately and fall back |
| `CE16` (self-nested key vs field) | `{"a":{"a":0}}` with `force_field_types={"a":"map"}` | Inner `"a"` is a map **key**, not a forced field | Bail out if forced-map field name appears at depth ≥ 2 |
| Outer `null` / non-object / absent | `{"m":null}`, `{"m":42}`, `{}` | Changes outer `required`, outer nullability, union promotion, `CE10` | Track outer presence; reject outer `null` / non-object and fall back |
| `force_scalar_promotion` / `force_parent_field_types` | Overlap with forced-map field | Precedence rules in `rewrite_objects` suppress or alter forcing | Bail out when any forced-map field intersects either set |

## 3. Four Live-vs-Lean Discrepancies on Rejected (Fallback-Only) Cases

Found by `research/semantics_check/src/early_map.rs` differential tests (all 4 are **outside** the `m1-early-map` admission domain and fall back identically to baseline `7b97888`):
1. **`ce13_dup_mixed`** (`{"m":{"a":1,"a":"x"}}`): live `genson-core` promotes `additionalProperties: ["integer","string"]` to `{"__integer":{"type":["null","integer"]},"__string":{"type":["null","string"]}}` (empty prefix because `rewrite_objects` recurses with `field_name = None`), whereas `Ref.rewriteObjectsAux` leaves `["integer","string"]`. `CE13` still distinguishes dup vs distinct in both Lean and live.
2. **`ce13_distinct_mixed` (`mode=1`)**: `add_schema` round-trip (`CE1`) sorts bare types alphabetically (`["integer","null"]` vs Lean's `["null","integer"]`).
3. **`ce14_null_same_key` (`mode=1`)**: **live seq/par divergence** — `mode=0`/Lean emits `additionalProperties: {"type":"integer"}`, whereas `mode=1` forces row 1 (`integer`) and row 2 (`null`) separately and merges to `["integer","null"]`! (`ce14_null_distinct_key mode=1` also sorts `["integer","null"]` alphabetically.)
4. **`late_incompatible_int_after_str` (`mode=1`)**: **live seq/par divergence** — `mode=0`/Lean emits `m__string`/`m__integer`, whereas `mode=1` merges per-row forced schemas to `["integer","string"]` and promotes with empty prefix to `__integer`/`__string`.

## 4. Preserved `empty_obj_id` Regression Catch & Baseline `7b97888` Behaviors

### Preserved `empty_obj_id` Regression (`m1-forced-dag-bypass`)
- **Caught by**: existing fuzz test `genson-core/src/tests/schema.rs:1508` (`test_interned_forced_maps_match_the_builders`).
- **Symptom**: when an empty forced-map object (`{"f0":{}}`) bypassed `unintern()`/`to_schema()` alongside a non-empty object (`{"f0":{"k0":"v"}}`) and a scalar (`{"f0":1}`), omitting `(name, empty_obj_id)` from `forced_fields` skipped the `add_schema` round-trip that clears `required_properties` to `None`, dropping `required: ["k0"]` on `.properties.f0.anyOf[0]`.
- **Fix**: 1-line addition at `genson-core/src/schema.rs:1091`: `forced_fields.push((name.to_string(), empty_obj_id));`.
- **Preserved regression test**: [`genson-core/tests/m1_crossover_parity.rs`](../../genson-core/tests/m1_crossover_parity.rs) (`cat7_empty_obj_id_forced_map_required_regression`), asserting exact `processed_count` and JSON schema parity (incl. `required` inside `anyOf`) across `infer_seq` and `infer_par` for mixed `{"f0":{}}` / `{"f0":{"k0":"v"}}` / scalar inputs.

### Two Shipped Baseline `7b97888` Behaviors Preserved Verbatim
1. **Outer `null` dropped on forced-map**: `[{"m":{"a":"x"}}, {"m":null}]` emits `type: "object"` (not `["null","object"]`) on `7b97888`. M1 matches baseline identically.
2. **Lone surrogate & huge negative integer accepted by fallback**: `{"\uD800":"lone_surrogate"}` and `{"a":-99999999999999999999999999999}` fail `tape.rs` and fall back to `process_json_strings_parallel` (`serde_json::IgnoredAny` + `simd_json::to_tape`), which accepts both (as `string` and `number` respectively). M1 matches baseline identically.
