# Constructor-First Pricing Test (`frozen_model.json` v2.0.0)

*Provenance:*
- Frozen price table: `research/m1_crossover/cost_model_ref/frozen_model.json` (v2.0.0 from `0468d61`, SHA-256 `023c6a64dbff80ad9a926de892c11ac4665b6fb78fdff1f4390ab8aa8c5c4924`, **UNMODIFIED**).
- Operation vocabulary: `research/OP-VOCABULARY.json` (`69993b0`, **39 ops** across 6 stages) mapped in [`costvocab_39_map.json`](costvocab_39_map.json) (adding `dupKeyMerge`, absent from `0468d61`'s 38-op map, marked `model_correction_uncalibrated`).
- Pricing script: [`scripts/constructor_pricing_test.py`](scripts/constructor_pricing_test.py) invoking `cost_model_ref/scripts/price_lean_ops.py`.
- Output data: [`data/constructor_pricing.json`](data/constructor_pricing.json).
- Acceptance gates: `cost_model_ref/stop_rules.md` (semantic parity hard gate; net gain ≥ 10% E2E / ≥ 15% target call after constructor & fallback pricing; RSS ≤ +5%).

## 1. Deconstruction of Original `0468d61` Forecasts

### A. `lean_m1_compact_summary_c0` (-14.9% `Ir` on `c0` claims) → **STOP**
The original `0468d61` spec lowered `tape_lex_token` from `35,864,521` (`ref_c0_claims_infer_7b97888`) to `34,429,940` (`-1,434,581` tokens × `148.06 Ir/tok` = **212.4M free `Ir`**) solely from offline Python rewriting of keys to `"*"`. It also undercharged constructor overhead on `c0` claims' actual object/key counts (`3,876,519` objects and `16,586,333` keys from [`wikidata_prevalence_census.json`](data/wikidata_prevalence_census.json)).

| Variant (`c0` claims, 10k rows, 374.8 MB) | Net `Ir` (frozen v2.0.0) | Δ `Ir` | Alloc MB | 1T model | Verdict |
|---|---:|---:|---:|---:|---|
| `ref_c0_claims_infer_7b97888` (baseline) | 12,163,790,497 | — | 445.65 | 2,039.32 ms | Baseline |
| `orig_0468d61_m1_c_claims_biased` (-1.435M free tokens) | 10,354,937,322 | **−14.87%** | −67.95% | −14.98% | **Biased (invalid)** |
| `m1_c_claims_constructor_first_identical_input` (0% fallback) | 11,115,258,422 | **−8.62%** | −66.71% | −8.64% | **STOP** (< 10%/15% gate, even before fallback!) |
| `m1_c_claims_with_100pct_fallback_if_unguarded` (100% fallback) | 12,786,069,983 | **+5.12%** | +0.00% | +5.23% | **STOP** (regression) |

Even **before** charging any fallback replay, restoring identical input bytes/tokens and pricing constructor checks drops `M1-C` below the `stop_rules.md` acceptance bar. Independently, `M1-C` violates `lb_cannot_merge_keys_before_commit_general` (`LowerBounds.lean:1222`) and hits Layer-2 gaps (2) (`check_unifiable_item_schemas`) and (3) (`map_threshold == 0` empty-object conversion). **Verdict: STOP — do NOT implement.**

### B. `lean_m1_sitelinks_no_unintern` (-62.3% `Ir` on `c0` sitelinks forced-map) → **Model Caveat + Two Distinct Mechanisms**
1. **Domain mismatch**: Wikidata `sitelinks` values are **records** (`419,991` records, all with `{badges, site, title}`, `2,112` rows mixing empty and non-empty `badges`), **not** non-null scalars. It is **outside** `Genson.early_map_commit_homogeneous_exact`.
2. **Frozen model overshoot caveat**: In `0468d61`, `ref_c0_sitelinks_forced_7b97888` priced `to_schema_value_node` at `4,470.90 Ir/node`, forecasting **`15.03B Ir`**, while `0468d61`'s own Callgrind measured **`2.014B Ir`** (a `7.46×` overshoot — logged for Checkpoint 6 `MODEL-CORRECTIONS.md`, NOT refitted here!).
3. **Actual mechanism separation**:
   - **M1-R1 (naive Layer-1 record folding in `States`)**: **STOP (REFUTED semantically)** — loses optional-field nullability (`required` vs `["null", T]`), breaks `badges: []` vs `["Q..."]`, and violates `CE6`/`CE7`/`CE8`.
   - **M1-R2 (state-memoized direct `RowStates → forced value` bypass in `merge_forced_rows`, preserving `CE8`)**: Eliminates `2,095,648` `to_schema_value_node` calls and `3,989,167` allocs on `c0` `sitelinks_forced` while preserving per-row semantics and `CE8`. Frozen-model forecast: **`−91.95% Ir`** (model upper bound; real VM Callgrind measured in Checkpoint 5!). **Verdict: GO (opt-in `m1-forced-dag-bypass`)**.
   - **M1-R3 (post-merge `force_field_types` deferral fixing `CE8`)**: Eliminates `CE8` (`par` matches `seq` = `"string"`). **Strictly segregated semantic-correction track** — opt-in feature `m1-semantic-correction-postmerge`, NEVER mixed into semantics-preserving comparisons!

## 2. Full Constructor-First Pricing Table

All arms charged identical original input bytes & tokens (`tape_lex_byte`, `tape_lex_token`):

| Candidate vs Baseline | Base `Ir` | Cand `Ir` | Δ `Ir` | Δ Alloc MB | Δ 1T Model | Verdict |
|---|---:|---:|---:|---:|---:|---|
| `m1_s1_c0_labels_forced` vs `base_c0_labels_forced_7b97888` | 4,419,153,540 | 349,546,300 | **−92.09%** | −99.62% | −92.08% | **GO** (proved domain) |
| `m1_s1_c0_labels_forced_late_fallback` vs `base_c0_labels_forced_7b97888` | 4,419,153,540 | 4,768,633,662 | **+7.91%** | +0.38% | +7.92% | Fallback worst-case |
| `cold_pipe_m1_s1_c0_labels_forced` vs `cold_pipe_base_c0_labels_forced` | 4,986,666,151 | 917,058,911 | **−81.61%** | −99.24% | −81.52% | **GO** (incl. normalise) |
| `m1_s2_c0_sitelinks_forced_fallback` vs `base_c0_sitelinks_forced_7b97888` | 15,028,792,318 | 15,028,874,418 | **+0.00%** | +0.00% | +0.00% | Fast reject at row 0 |
| `m1_r2_c0_sitelinks_direct_dag_bypass` vs `base_c0_sitelinks_forced_7b97888` | 15,028,792,318 | 1,923,562,428 | **−87.20%** | −97.03% | −87.13% | Unmemoized DAG |
| `m1_r2_memoized_c0_sitelinks_direct_dag_bypass` vs `base_c0_sitelinks_forced_7b97888` | 15,028,792,318 | 1,210,127,406 | **−91.95%** | −97.58% | −91.89% | **GO** (preserves `CE8`) |
| `m1_r3_segregated_semcorr_postmerge_sitelinks` vs `base_c0_sitelinks_forced_7b97888` | 15,028,792,318 | 1,154,739,300 | **−92.32%** | −97.92% | −92.27% | **Segregated (`CE8` fix)** |
| `orig_0468d61_m1_c_claims_biased` vs `ref_c0_claims_infer_7b97888` | 12,163,790,497 | 10,354,937,322 | **−14.87%** | −67.95% | −14.98% | Biased (invalid) |
| `m1_c_claims_constructor_first_identical_input` vs `ref_c0_claims_infer_7b97888` | 12,163,790,497 | 11,115,258,422 | **−8.62%** | −66.71% | −8.64% | **STOP** |
| `m1_c_claims_with_100pct_fallback_if_unguarded` vs `ref_c0_claims_infer_7b97888` | 12,163,790,497 | 12,786,069,983 | **+5.12%** | +0.00% | +5.23% | **STOP** |

### Real Wikidata Prevalence Context (`wikidata_prevalence_census.json`)
- **Under actual `wikidata-pq` production configs**: `0 / 433,600,193` bytes (`0.00%`) of `c0.parquet` are in the `early_map_commit_homogeneous_exact` domain (because `labels`, `descriptions`, `aliases`, `claims` use `map_threshold=0`, NOT `force_field_types="map"`, and `sitelinks` uses `SITELINKS_AVRO` in prod or record-valued `force_field_types="map"` when cold!).
- **If `labels`/`descriptions` are explicitly forced-map**:
  - **Strict v1 (`M1-S1`)**: `c0.labels` (`13.24 MB`, `3.05%`, 0 empty) is admissible; `c0.descriptions` (`12.56 MB`, `2.90%`, **4 empty `{}` rows**) is **rejected**; `r50.labels` (**4 empty**) and `r50.descriptions` (**741 empty**) are **both rejected**.
  - **Extended v2 (`M1-S2`, allowing `{}`)**: Admits both `labels` and `descriptions` across `c0`, `s30`, `r50`, and `r90` (`25.79 MB`, `5.95%` of `c0` JSON bytes).

## 3. Checkpoint 2 Go / Stop Decisions

1. **M1-S1 (`strictNonEmpty`) & M1-S2 (`allowEmptyObjects`)** → **GO** (extend Lean proof in `lean/Genson/EarlyMap.lean`, implement behind opt-in `m1-early-map`).
2. **M1-R2 (direct `RowStates` → forced-map bypass in `merge_forced_rows`, preserving `CE8`)** → **GO** (implement behind opt-in `m1-forced-dag-bypass`, verify exact parity including `CE8`).
3. **M1-R3 (post-merge defer fixing `CE8`)** → **SEGREGATED** behind `m1-semantic-correction-postmerge` for separate reporting.
4. **M1-R1 (naive Layer-1 record fold)** → **STOP** (semantically refuted).
5. **M1-C (compact claims summary)** → **STOP** (fails both constructor-first pricing AND `LowerBounds.lean`).
