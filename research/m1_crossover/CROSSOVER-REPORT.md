# M1 Proof-to-Implementation Crossover Report

*Provenance:*
- Shipped baseline (`master`): `7b97888a734f96d6ccd568a9b6c2d59821e59be3`
- Lean foundation (final): `research/genson-lean-foundation @ 69993b0e5fd0709099bc516da7bea94d6b5db0e0` (39-op `OP-VOCABULARY.json`, held-out census)
- Independent cost-model ledger: `research/perf-swarm-5-cost-model @ 0468d61ef538aa02f0508814564f4e63ee026140` (`frozen_model.json` v2.0.0, SHA-256 `023c6a64dbff80ad9a926de892c11ac4665b6fb78fdff1f4390ab8aa8c5c4924`, **UNMODIFIED**)
- Experiment branch: `research/m1-crossover-experiment` (`genson-core/Cargo.toml` keeps `default = []`; zero edits to `.github/`, `genson-cli/`, `polars-genson-py/`, `polars-jsonschema-bridge/`)
- Binary provenance: [`data/binary_provenance.json`](data/binary_provenance.json) (14 distinct unstripped clean / counters / alloc-stats binaries verified newer than sources; `cold_pipe:c0_labels_forced` `tape_lex_byte = 26,473,506 = 2.000× input_bytes`)

Epistemic tags: **`[PROVED]`** (Lean 4.37.1 kernel, standard axioms only), **`[PRICED]`** (frozen v2.0.0), **`[MEASURED]`** (clean binaries, Callgrind `Ir`, 5-rep ABBA 1T/4T wall, `alloc-stats`, `cost-counters`), **`[UNMODELED-GAP]`** (explicitly outside Lean core model).

---

## 1. Executive Verdict: Does M1 Earn Adoption?

**M1 does NOT earn blanket or default adoption on production `wikidata-pq` pipelines (`0.00%` of `c0.parquet` is in the proved domain under current prod configs).** However, **two narrowly scoped, semantics-preserving, opt-in mechanisms deliver massive, verified wins on explicitly forced-map workloads** with `0` parity mismatches across all 23 targets × 5 arms:

| Mechanism | Feature Flag | Adoption Verdict | Key Evidence |
|---|---|---|---|
| **M1-S2 (`m1-early-map`, `allow_empty`)** | `m1-early-map` (opt-in) | **EARNS OPT-IN ADOPTION** for explicit `force_field_types="map"` scalar workloads (with `{}` allowed) | `[PROVED]` 14 Lean theorems (`EarlyMap.lean`); `[MEASURED]` `c0_labels_forced`: **`−94.90% Ir` / `−96.36%` 1T wall / `−100.0%` allocs** (`cold_pipe`: **`−83.89% Ir` / `−86.42%` 1T wall**); `c0_descriptions_forced`: **`−94.08% Ir`**. **Caveat**: `0%` hit under `map_threshold=0` prod calls; late fallback costs **`+45.58% Ir`**. |
| **M1-S1 (`strictNonEmpty` policy)** | `GENSON_M1_POLICY=strict` | **DO NOT ADOPT as default** | `[MEASURED]` Rejects real Wikidata `{}` rows → `c0_descriptions_forced` regresses **`+3.46% Ir`** (vs `−94.08%` under `allow_empty`); `r50.labels` regresses `+19.6%` 1T wall. |
| **M1-R2 (`m1-forced-dag-bypass`)** | `m1-forced-dag-bypass` (opt-in) | **STRONGEST CANDIDATE FOR OPT-IN / FUTURE DEFAULT ON FORCED-MAP PATH** | `[MEASURED]` Works on **record-valued** forced maps (`sitelinks`), **scalar** forced maps (`labels`), and mixed/outer-null (`outer_null_absent`: `−59.64%` 1T) with **zero two-pass fallback penalty** (`late_incompat_last_row`: `−3.82%` 1T, `−3.03% Ir`). `c0_sitelinks_forced`: **`−87.34% Ir` / `−84.28%` 1T / `−95.22%` allocs** (`cold_pipe`: **`−80.50% Ir` / `−81.76%` 1T**). Preserves `CE8` & `empty_obj_id` `required` parity. |
| **M1-R1 (naive Layer-1 record fold)** | *Not implemented* | **STOP (Refuted)** | `[PROVED]` `CE15` (`EarlyMap.lean`): loses optional-field nullability and corrupts `badges: []` vs `["Q..."]`. |
| **M1-C (compact claims summary)** | *Not implemented* | **STOP (Failed Gate)** | `[PRICED]` `−8.62% Ir` (0% fallback) / `+5.12% Ir` (100% fallback) once `1.435M` leaked tokens are restored; violates `lb_cannot_merge_keys_before_commit_general` + hits Layer-2 gaps 2 & 3. |
| **M1-R3 (post-merge `CE8`/`CE14` fix)** | `m1-semantic-correction-postmerge` | **SEGREGATED (Semantic Correction)** | Fixes live `GENSON_PARALLEL=0` vs `1` divergence on `CE8` (`number → string`) and `CE14` (`["integer","null"] → "integer"`). Measured separately in §6 — **NOT** counted as a semantics-preserving gain. |

*Note on combining flags:* `m1-semantic-correction-postmerge` is blocked via `compile_error!` from combining with `m1-early-map` or `m1-forced-dag-bypass`.

---

## 2. Proved Domain & Semantic Exclusions

- **`[PROVED]` Base theorem** (`lean/Genson/Algebra.lean:2423`, audited in [`EARLY-MAP-DOMAIN-AUDIT.md`](EARLY-MAP-DOMAIN-AUDIT.md)): `early_map_commit_homogeneous_exact` proves ONLY that a single already-merged non-nullable record with non-empty homogeneous single non-null scalar values `{string, integer, number, boolean}` and explicit `forceFieldTypes[field] = .map` collapses to `JSchema.typeOnly [t]`.
- **`[PROVED]` Extensions** (`lean/Genson/EarlyMap.lean`, 14 theorems incl. `earlyMap_wrapped_admitted_homogeneous`, `earlyMap_wrapped_admitted_empty`, `earlyMap_wrapped_exact`, `earlyMap_outerRecord_replace_exact`, `earlyMap_tree_partition_exact`, `CE13`–`CE16`):
  - Full `lake build`: 21 jobs, **0 errors, 0 warnings**.
  - `research/AXIOMS.txt`: **85 theorems**, strictly subsets of `{propext, Classical.choice, Quot.sound}`, zero `sorry`/`admit`/`native_decide`/custom axioms.
  - `research/semantics_check/src/early_map.rs`: **9/9 release tests passed** (`36` `early_map_vectors` + `3` `early_map_ce15`).
- **Explicit semantic exclusions (always fall back in `m1-early-map`)**:
  1. Automatic map classification (`map_threshold`, `unify_maps`, `map_max_required_keys`).
  2. Non-scalar map values: records (`sitelinks`), arrays (`aliases`), nested claims (`claims`).
  3. Inner `null` (`CE14`), duplicate keys with mixed scalars (`CE13`), empty `{}` under `strict` (`CE16`).
  4. Outer `null`, outer non-object (outer **absence** IS tracked via `required`).
  5. Forced-map field name at depth ≥ 2 (`{"outer":{"m":{...}}}` or self-nested `{"a":{"a":0}}`).
  6. Overlap with `force_scalar_promotion`, `force_parent_field_types`, or non-empty `no_unify` (`CE8`).
  7. Non-`\n` custom delimiters, malformed JSON / escapes / lone surrogates / huge negative integers.

---

## 3. Real Wikidata Prevalence (`[MEASURED]`, `wikidata_prevalence_census.json`)

| Corpus / Column | Actual `wikidata-pq` Config | Rows | Empty `{}` | Bytes (% of `c0`) | Admissible `strict` (M1-S1) | Admissible `allow_empty` (M1-S2) |
|---|---|---:|---:|---:|---|---|
| `c0` all columns (prod) | `map_threshold=0` / `SITELINKS_AVRO` | 10,000 | — | 433.6 MB (100%) | **0.00%** | **0.00%** |
| `c0.labels` (if forced-map) | `force_field_types="map"` | 10,000 | 0 | 13.24 MB (3.05%) | **YES** (100%) | **YES** (100%) |
| `c0.descriptions` (if forced-map) | `force_field_types="map"` | 10,000 | **4** | 12.56 MB (2.90%) | **NO** (fallback) | **YES** (100%) |
| `c0.aliases` (if forced-map) | `map_threshold=0` (array-valued) | 10,000 | 1,114 | 4.25 MB (0.98%) | **NO** | **NO** |
| `c0.sitelinks` (if forced-map) | `force_field_types="map"` (record-valued) | 10,000 | 13 | 28.72 MB (6.62%) | **NO** (`M1-R2` handles) | **NO** (`M1-R2` handles) |
| `c0.claims` (prod) | nested automatic maps + `no_unify` + promo | 10,000 | 0 | 374.8 MB (86.45%) | **NO** | **NO** |
| `r50.labels` (if forced-map) | `force_field_types="map"` | — | **4** | — | **NO** | **YES** |
| `r50.descriptions` (if forced-map) | `force_field_types="map"` | — | **741** | — | **NO** | **YES** |
| `r90.descriptions` (if forced-map) | `force_field_types="map"` | — | **3** | — | **NO** | **YES** |

If `labels` and `descriptions` are explicitly forced-map, `M1-S1` covers **`3.05%`** of `c0` bytes while `M1-S2` covers **`5.95%`**.

---

## 4. Identical-Input Parity & Performance (`[MEASURED]`)

- **Parity Gate**: **0 mismatches across 23 targets × 5 semantics-preserving arms** (`baseline`, `m1_early_allow_empty`, `m1_early_strict`, `m1_forced_dag`, `m1_both_allow_empty`) checking `schema_hash`, `avro_hash`, `arrow_hash` (non-zero on all 4 `cold_pipe` targets), and `processed_count` ([`data/crossover_parity.json`](data/crossover_parity.json)).
- **Callgrind Gate**: **35/35 runs across 8 targets, `Ir > 0`, 0 hash mismatches** ([`data/crossover_callgrind.json`](data/crossover_callgrind.json)).

### A. Active & Adversarial Targets (`infer` and `cold_pipe`)

| Target | `base` 1T / 4T (ms) | `base` Alloc / RSS | `m1_early_allow_empty` Δ 1T / 4T / Alloc / `Ir` | `m1_forced_dag` Δ 1T / 4T / Alloc / `Ir` |
|---|---:|---:|---:|---:|
| `infer:c0_labels_forced` | 759.96 / 216.04 | 1239.59 MB / 104.9 MiB | **−96.36% / −95.09% / −100.0% / −94.90%** | **−77.61% / −68.90% / −91.94% / −78.79%** |
| `infer:c0_descriptions_forced` | 479.47 / 132.90 | 687.12 MB / 94.8 MiB | **−95.74% / −94.80% / −100.0% / −94.08%** | **−77.56% / −70.29% / −91.27% / −77.53%** |
| `infer:r50_labels_forced` | 9.70 / 5.63 | 6.92 MB / 22.8 MiB | **−76.19% / −74.83% / −99.91% / n/a** | −34.49% / −38.50% / −73.99% / n/a |
| `infer:r50_descriptions_forced` | 19.46 / 10.10 | 20.40 MB / 28.9 MiB | **−79.13% / −79.78% / −99.97% / n/a** | −47.14% / −47.95% / −84.39% / n/a |
| `infer:synth_wide_forced_str` | 40.68 / 16.47 | 3.96 MB / 20.6 MiB | **−58.61% / −61.99% / −99.75% / −52.09%** | −8.65% / −11.76% / −65.40% / −2.75% |
| `infer:synth_outer_rec_forced_str` | 19.01 / 10.02 | 1.54 MB / 14.7 MiB | **−44.30% / −49.04% / −86.36% / −44.70%** | −3.35% / −12.27% / −58.44% / −2.06% |
| `infer:c0_sitelinks_forced` | 2616.93 / 809.78 | 3937.33 MB / 120.8 MiB | −1.28% / +1.21% / 0.00% / +0.03% (row-0 rej) | **−84.28% / −77.61% / −95.22% / −87.34%** |
| `infer:outer_null_absent` | 12.91 / 6.63 | 8.27 MB / 14.7 MiB | +10.91% / +13.52% / 0.00% / n/a (fallback) | **−59.64% / −30.62% / −78.96% / n/a** |
| `infer:dup_key_homog` | 2.32 / 2.04 | 0.11 MB / 14.5 MiB | **−38.16% / −52.15% / −90.91% / n/a** | +7.46% / −5.03% / 0.00% / n/a |
| `infer:late_incompat_last_row` | 11.04 / 5.53 | 1.17 MB / 14.4 MiB | **+27.33% / +55.89% / −0.12% / +45.58%** | −3.82% / +16.60% / −56.41% / −3.03% |
| `infer:early_incompat_row0` | 10.74 / 5.66 | 1.17 MB / 14.5 MiB | +1.00% / +11.28% / 0.00% / n/a | −2.53% / +33.08% / −56.41% / n/a |
| `cold_pipe:c0_labels_forced` | 887.82 / 501.19 | 1291.96 MB / 122.8 MiB | **−86.42% / −81.26% / −95.95% / −83.89%** | **−71.56% / −69.06% / −88.21% / −69.64%** |
| `cold_pipe:c0_descriptions_forced` | 483.25 / 229.19 | 729.45 MB / 104.8 MiB | **−83.91% / −71.33% / −94.20% / n/a** | −59.61% / −55.51% / −85.98% / n/a |
| `cold_pipe:c0_sitelinks_forced` | 2833.43 / 1073.51 | 3986.29 MB / 127.0 MiB | +0.47% / −5.89% / 0.00% / +0.09% | **−81.76% / −65.85% / −94.05% / −80.50%** |

*Inactive production workloads* (`c0_labels_prod`, `c0_aliases_prod`, `c0_claims_prod`, `s30_claims_prod`, `pp_claims_30`, `cold_pipe:c0_claims_prod`): identical counters (`m1_predicate_check = 0`) and identical `alloc_mb` across all arms. Peak RSS stays within `±0.5%` (except `cold_pipe:c0_sitelinks_forced` `dag`: `127.0 → 132.6 MiB`, `+4.4%`, within `stop_rules.md`'s `+5%` cap). Observed 1T variance on `infer:pp_claims_30` (`iqr ~ 600ms`) and `infer:c0_labels_prod` (`early` `min = 185.0ms` vs `base` `min = 190.0ms`, `iqr = 142.6ms`) is VM host jitter; 4T `pp_claims_30` medians cluster tightly at `511–554ms` (`IQR 4–32ms`).

---

## 5. Four-Column Reconciliation & Break-Even Analysis (`data/model_vs_actual.json`)

| Headline Comparison | (A) `0468d61` Forecast | (B) CF 39-op Forecast | (C) Actual Counters Priced (v2.0.0) | (D) Callgrind `Ir` | 1T / 4T Wall | Alloc MB |
|---|---:|---:|---:|---:|---:|---:|
| `infer:c0_labels_forced` (`m1_early_allow_empty`) | — | −92.09% | −92.10% | **−94.90%** | −96.36% / −95.09% | −100.0% |
| `cold_pipe:c0_labels_forced` (`m1_early_allow_empty`) | — | −81.61% | −82.56% | **−83.89%** | −86.42% / −81.26% | −95.95% |
| `infer:c0_sitelinks_forced` (`m1_forced_dag`) | −62.30% | −91.95% | −89.70% | **−87.34%** | −84.28% / −77.61% | −95.22% |
| `cold_pipe:c0_sitelinks_forced` (`m1_forced_dag`) | — | — | −82.90% | **−80.50%** | −81.76% / −65.85% | −94.05% |
| `infer:c0_descriptions_forced` (`m1_early_allow_empty`) | — | — | −89.06% | **−94.08%** | −95.74% / −94.80% | −100.0% |
| `infer:c0_descriptions_forced` (`m1_early_strict`) | — | — | +6.74% | **+3.46%** | −1.09% / +13.71% | 0.00% |
| `infer:late_incompat_last_row` (`m1_early_allow_empty`) | — | — | +82.21% | **+45.58%** | +27.33% / +55.89% | −0.12% |
| `infer:c0_claims_prod` (`M1-C`, STOPPED) | −14.87% | −8.62% | n/a | n/a | (−4.98% / −34.53% noise) | 0.00% |

### Measured Break-Even Thresholds
Let $q$ be the worst-case last-row fallback fraction and $a = 1 - q$ the admission fraction. Break-even is $q^*_{\max} = \frac{\Delta_{\text{admit}}}{\Delta_{\text{admit}} + \Delta_{\text{fallback}}}$ (equivalently minimum admission rate $a^*_{\min} = 1 - q^*_{\max}$):
- **`m1-early-map` vs shipped `baseline` (worst-case last-row fallback)**:
  - `c0_labels_forced` (`557,521` entries, `352.98 Ir/entry` Pass-1): **`q*_max = 94.90%` (`Ir`) / `96.36%` (1T wall)** — breaks even whenever at least **`a*_min = 5.10%` (`Ir`) / `3.64%` (1T)** of batches are admitted.
  - `synth_wide_forced_str` (`400,000` entries, `309.86 Ir/entry` Pass-1): **`q*_max = 52.09%` (`Ir`) / `58.61%` (1T wall)** — requires **`a*_min = 47.91%` (`Ir`) / `41.39%` (1T)** (narrower `merge_forced_rows` win when rows share identical keys).
- **`m1-early-map` vs stronger `m1-forced-dag-bypass` baseline**:
  - `c0_labels_forced`: **`q*_max = 75.95%` (`Ir`)** — adding `m1-early-map` on top of `m1-forced-dag-bypass` (`m1_both`) breaks even whenever at least **`a*_min = 24.05%`** of batches are admitted (and when a batch fails Pass 1, it still falls back to `m1-forced-dag-bypass` rather than baseline, saving `3.04B Ir` on the replay!).
- **`cold_pipe` constant normalisation overhead**:
  - `c0_labels_forced`: `506.1M Ir` constant (`72.01%` of `m1_early_allow_empty` runtime).
  - `c0_sitelinks_forced`: `1,257.5M Ir` constant (`40.13%` of `m1_forced_dag` runtime).
- **Resolution of `0468d61`'s `sitelinks` Callgrind discrepancy**: `frozen_model.json` v2.0.0's `15.03B Ir` matches our full 10k-row Callgrind `14.83B Ir` within **`+1.34%`** (`0468d61`'s `2.014B` was its `500`-row slice). See [`MODEL-CORRECTIONS.md`](MODEL-CORRECTIONS.md).

---

## 6. Segregated Semantic-Correction Track (`m1-semantic-correction-postmerge`)

**Kept strictly separate from all semantics-preserving performance comparisons above.** Deferring `force_field_types` post-merge fixes live `GENSON_PARALLEL=0` vs `1` divergence:
- **`CE8`** (`[{"m":{"a":1}}, {"m":{"b":1.5}}]`, `force_field_types={"m":"map"}`, `no_unify={"b"}`): `baseline` emits `"number"` (`04b99a3b0e73ad4d`); `m1_sem_corr` emits `"string"` (`97b6fcb7cc5d4838`), matching `GENSON_PARALLEL=0`.
- **`CE14`** (`[{"m":{"a":1}}, {"m":{"a":null}}]`): `baseline` `mode=1` emits `["integer","null"]`; `m1_sem_corr` emits `"integer"`, matching `GENSON_PARALLEL=0`.
- **Measured cost on `c0_sitelinks_forced`** (note: changes keyword order / per-row forcing semantics, so reported strictly as a separate track):
  - `infer`: `1,233,037,444 Ir` (`−91.69%`), `227.08 ms` 1T (`−91.32%`), `89.85 ms` 4T (`−88.90%`).
  - `cold_pipe`: `2,491,632,919 Ir` (`−84.51%`), `492.11 ms` 1T (`−82.63%`), `281.07 ms` 4T (`−73.82%`).

---

## 7. Preserved Layer-2 Reference Gaps (`[UNMODELED-GAP]`)

From `69993b0:research/VERIFICATION-REPORT.md` — **explicitly NOT proved equivalent** by `Genson.Reference` or this experiment:
1. **Anonymous `__string` scalar promotion on array items** (`prune_sensors_jsonl`, `default`).
2. **`check_unifiable_item_schemas` for all-array map values** (`wikidata_claims` config on claims datasets).
3. **`map_threshold == 0` empty-object map conversion** (`"labels": {}`).

---

## 8. Reproducible Verification Commands

```bash
# Lean proof & axiom audit (0 errors, 0 warnings, empty diff, prose-only grep)
export PATH="$HOME/.elan/bin:$PATH"
(cd lean && lake build && diff -u <(lake env lean AxiomsCheck.lean) ../research/AXIOMS.txt)
rg -n '\b(sorry|admit|axiom|native_decide)\b' lean/

# Standalone Rust semantic twin
CARGO_TARGET_DIR=$PWD/target cargo test --manifest-path research/semantics_check/Cargo.toml --release

# genson-core default & opt-in M1 suites (incl. empty_obj_id regression test)
cargo test -p genson-core --lib
cargo test -p genson-core --features "avro,parquet,m1-early-map,m1-forced-dag-bypass" --test m1_crossover_parity
cargo test -p genson-core --features "avro,parquet,m1-early-map,m1-forced-dag-bypass" --lib

# Frozen model integrity & protected paths
sha256sum research/m1_crossover/cost_model_ref/frozen_model.json
git diff 7b97888 -- .github/ genson-cli/ polars-genson-py/ polars-jsonschema-bridge/

# Benchmark & reconciliation runners
/tmp/m1-venv/bin/python research/m1_crossover/scripts/run_crossover_bench.py --phase verify_bins
/tmp/m1-venv/bin/python research/m1_crossover/scripts/reconcile_model.py
```
