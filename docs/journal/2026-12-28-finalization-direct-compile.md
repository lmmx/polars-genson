# Direct finalization and conversion compilation (`F0..F7`)

28 December 2026. Perf Swarm 5 campaign on `research/finalization-direct-compile` starting from `master@43621a2fa0c7e0b51bb7ded814b5a585ff2416c5`, guided by `research/genson-lean-distillation@bb1e73ff94d2167e7a775127c5092fa1895000bc` (`Layer2.lean`, `Avro.lean`, `CostVocab.lean`). Derives, freezes predictions for, implements behind opt-in feature flags (`default = []`), and independently audits three exact direct-compilation alternatives (`C1`, `C2`, `C3`) targeting both measured finalization walls: DAG construction / `OnDag::rewrite_objects` unification on claims (Wall 2) and redundant JSON Schema → Avro → Arrow materialisation on wide schemas (Wall 1).

No shipped crate (`genson-core/`, `genson-cli/`, `polars-genson-py/`, `polars-jsonschema-bridge/`), `Cargo.toml`, `Cargo.lock`, or CI workflow on `master` is modified by this journal commit.

## 1. Pins and exact SHAs

- **Campaign base (`master`):** `43621a2fa0c7e0b51bb7ded814b5a585ff2416c5`
- **Current `master` parent of this journal:** `19ca775a22d909da1d0a8bf1003edce237d91b57`
- **Lean reference:** `research/genson-lean-distillation@bb1e73ff94d2167e7a775127c5092fa1895000bc` (`Layer2.lean`, `Avro.lean`, `CostVocab.lean`)
- **Prior Perf Swarm 5 controls:** `m1-crossover@cbdf61ca`, `m5-streaming-decode@4d144b8c`, `perf-swarm-5-cost-model@9feb4328` (39-op `OP-VOCABULARY.json`; CFAR elapsed-time estimates excluded)
- **Research branch:** `research/finalization-direct-compile` @ `7658539082610715368cf4d2c6f4cfaf1ad03fdc`
  - CP1 (22-corpus `F0..F7` baseline ladder, `primitive_costs.json`, `PROOF-OBLIGATIONS.md`, `COST-LADDER-AND-BUDGET.md`, frozen predictions): `475403e42cc993d8c9c3b9c7e9b0c8ef663e535d`
  - CP1 raw Callgrind archive (`callgrind_baseline_475403e.tar.xz` + `PROVENANCE.md`): `af898e2bd3edff7d0928f46268b8d36e91548d25`
  - CP2 (`C1`/`C2`/`C3` + segregated `compile-semantic-corrections`, `ALTERNATIVES.md`, blind parity suite, runner): `c5c61a151c862b8a0a09d63f10eb2442eaa17d2e`
  - CP3 (`C1` `F1` fix, `parse_cg_file` fix + re-parse, solo ABBA/RSS, fallback, `MODEL-VS-ACTUAL.md`, `COMPOSITION-S1-M1-M5.md`): `a0cc6b3123e35e79f1a4f4edf0afc3f4b068656f`
  - CP4 (independent read-only audit, `PASS WITH NOTES`): `7658539082610715368cf4d2c6f4cfaf1ad03fdc`
- **Compact receipts (this directory):** [`frozen_predictions.json`](2026-12-28-finalization-direct-compile/frozen_predictions.json), [`primitive_costs.json`](2026-12-28-finalization-direct-compile/primitive_costs.json), [`candidate_summary.json`](2026-12-28-finalization-direct-compile/candidate_summary.json), [`provenance.json`](2026-12-28-finalization-direct-compile/provenance.json), [`audit_summary.md`](2026-12-28-finalization-direct-compile/audit_summary.md)

## 2. Constructor-first cost ladder and deletion budget

Measured with deterministic 1T Callgrind `Ir` (`--collect-atstart=no --toggle-collect=*on_the_pool*`) and separate `alloc-stats` heap accounting across 22 real and synthetic corpora. Primitive medians (`Ir / op` from [`primitive_costs.json`](2026-12-28-finalization-direct-compile/primitive_costs.json)):

- `F0` zero-alloc `SchemaNode` walk (physical floor): **70.1** `Ir / builder_node`
- `F1` `SchemaBuilder::to_dag`: **1,157.4** `Ir / builder_node` (16.5× above `F0`)
- `F2b` `classifyMapVsRecord` (inert): **1,879.4** `Ir / rewritten_node`; unification: **212,944.5** `Ir / on_dag_pair`
- `F3` `Dag::to_value`: **526.1** `Ir / jval_node`; `F4` `reorderUnions`: **88.5**
- `F5a` `avro_clone`: **339.4** + `drop_json_val`: **207.0** = **546.4** `Ir / jval_node` (exceeds `F3`)
- `F5bc` `prepareForAvro`: **275.9** `Ir / jval_node`
- `F6` `avrotize 0.2.0`: **4,352.8** `Ir / avro_node` (no collision), **7,614.8** (name collision)
- `F7a` `avro_record_fields`: **3,535.4** `Ir / arrow_field`; `F7b` `NormalisePlan::new + to_arrow`: **2,742.5**
- `F7c` `serde_json::to_string`: **18.1** `Ir / json_byte`; `drop_dag`: **120.6** `Ir / dag_f2_term`

This separates the corpus space into three regimes:
- **Wall 1 (uncollapsed wide schemas, `F3..F7b` = 61–95% of finalization):** `syn_sc_entities`, `syn_wide_norewrite_2000`, `syn_wide_collision_500`, `real_x1818_l26_def`, `real_x1818_l12_def`.
- **Wall 2 (map unification / DAG churn on claims, `F1+F2` = 97.9–99.4% of finalization):** `real_pp_claims_30`, `syn_sc_claims`, `real_x1818_l26_wiki`, `real_x1818_l12_wiki`, `real_claims_pq`.
- **Regime 3 (row-lexing / decoding dominated, finalization `<= 0.48%` of E2E / `<= 0.20%` of `cold_pipe`):** `syn_sc_narrow` (`0.046%`), `real_labels_pq_forced` (`0.005%`), `real_labels_pq_map` (`0.144%`), `syn_sc_usual` (`0.355%`), `syn_sc_events` (`0.481%`).

## 3. Alternatives, GO survivors, and STOP verdicts

Only **GO** survivors were implemented (all behind opt-in features, `default = []`, zero `unsafe`):

- **C1 (`compile-typed-dag`, GO):** flat `Vec<u32>` term pool + `String` sym arena with open-addressed `FxHasher` tables, zero `FxHashMap` property indexes, O(1) intern-time `TermMeta`, dense `non_null`/`make_nullable` caches, `with_key_direct`, lazy `join`, bitmask `kinds_clash`, guarded `Instant::now()`, `unify_two_records` scratch reuse, `required_to_dag_fast` (extended to `to_dag_with_keywords` + bytewise UTF-8 comparison), and reorder-fused `to_value_reordered`.
- **C2 (`compile-direct-avro`, GO; implies C1):** O(1) `TermMeta` admission (`!F_SUBTREE_EXOTIC && !F_EXCEEDS_AVROTIZE_DEPTH`), single-pass `prepareForAvro` (`f2 ∘ f1`, preserving `core.rs:289` and pre-`f2` `anyOf` scalar collection), hash-consed `AvroIr` arena (`avrotize 0.2.0` exact lowering, fast path when no collision, O(records) `_1`/`_2` renaming + `arr.dedup()` on collision), emitting `Value` or direct JSON bytes.
- **C3 (`compile-direct-arrow`, GO; implies C2):** compiles `AvroIr` directly to memoized `ArrowFields` (exact `prune_schema`, `visit_pruned_resolved` preserving `seen` updates inside pruned fields, exact `Unsupported Avro type` and `bytes` `Err` parity) and `NormalisePlan::from_avro_ir`.
- **STOPped alternatives (not built):** canonical-id pair memo (unsound: first-seen key order), rayon-parallel unify (unsound: `ce_unify_record_pair_not_assoc_order`), whole-tree DAG bypass (0% hit on entities/def, destroys hash-consing), standalone `F4`/`F5bc` fusion (`<= 15%`, subsumed by C2), serializer-only (`<= 2.7%`, subsumed by C2).
- **Segregated semantic fixes (`compile-semantic-corrections`):** fixes `core.rs:289` (`ce_prepareForAvro_misses_nullable_empty_array`) and `make_nullable` multi-type drop (`ce_makeNullable_shipped_drops_null_on_multitype`). Mutually exclusive with `compile-*` via `compile_error!`; never counted as semantics-preserving speedups.

## 4. Model vs actual, ABBA/RSS, and rejected regressions

`frozen_predictions.json` remained byte-identical from CP1 `475403e` through CP4 `7658539` (5/5 baseline SHA-256s verified).

| Candidate | Gate | Headline Measured Results | Frozen Bands |
|---|---|---|---|
| **C1** (`F1+F2+dd`) | **PASS** (`>= 35%` `Ir`, `>= 50%` allocs, `<= +5%` RSS) | `real_pp_claims_30`: **-43.51%** (`-54.56%` allocs, RSS `-0.3%`/`+0.0%`); `syn_sc_claims`: **-53.05%** (`-77.59%` allocs, RSS `-0.0%`/`+1.6%`); `real_x1818_l26_wiki`: **-43.24%**; `real_claims_pq`: **-42.09%**; `real_x1818_l12_wiki`: **-43.45%**; `real_x1818_l26_def`: **-19.39%** (`-72.86%` allocs, `+60.96%` bytes from arena doubling, `peak_live` lower) | **1/6 IN, 5/6 OUT** |
| **C2** (`F3..F6`) | **PASS** (`>= 60%` `Ir`, `>= 40%` E2E, `<= +5%` RSS) | `syn_sc_entities`: **-82.39%** (`json` **-89.00%**, E2E **-66.42%**, wall **-68.6% 1T / -79.4% 4T**, RSS **-40.1% / -38.2%**); `syn_wide_norewrite_2000`: **-87.43%** (`json` **-93.12%**, E2E **-51.20%**); `syn_wide_collision_500`: **-85.95%** (`json` **-91.20%**, E2E **-69.09%**); `real_x1818_l26_def`: **-83.54%** (`json` **-90.62%**) | **7/7 IN** |
| **C3** (`F3..F7b`) | **PASS** (`>= 80%` `Ir`, exact Arrow/`Err` parity) | `syn_sc_entities`: **-88.94%** (`-88.58%` allocs); `syn_wide_norewrite_2000`: **-91.92%** (`-89.96%` allocs, `cold_pipe` **-37.71%**); `syn_wide_collision_500`: **-90.32%**; `real_x1818_l26_def`: **-90.09%** (`-89.16%` allocs); `real_x1818_l12_def`: **-90.13%** (`cold_pipe` **-18.87%**); `real_prune_sensors`: `cold_pipe` **-46.96%** | **6/6 IN** |
| **Fallback** | **PASS** (early `<= +1.0%`) | `c2 vs base`: `early_root` **-8.372%**, `last_prop` **-8.441%**, `depth_36` **-12.863%**, `admitted_wide` **-68.880%** (`a*_min = 0.0`). `c2 vs c1`: `-7.424%` / `-7.430%` / `-10.528%` / `-68.533%` (`a*_min = 0.0`, zero admit allocs; `c2`'s fallback path also drops `F4`/`F5a` clone) | — |

**Rejected regressions and preserved misses:**
- **Initial C1 `F1` regression (caught & fixed pre-campaign):** `to_dag_with_keywords` originally called `required_to_dag` and `dag_typed.rs` did UTF-8 char-boundary slicing in `sym`/`sort_string_items`, regressing `real_pp_claims_30` `F1` `410.5M → 538.4M` (`+31.2%`, failing the gate at `-29.0%`). Routing through `required_to_dag_fast` and bytewise `as_bytes()` comparisons cut `F1` to `316.7M` (`-22.8%`).
- **C1 isolated band misses (5/6 OUT):** `F1` kept 77–102% of baseline `Ir` (`syn_sc_claims` `F1` `+2.6%`), and `real_x1818_l26_def` is `F1`-dominated (`90.7M` of `97.9M`), so actuals landed 0.6–14.8 pp above the frozen centers while still passing the `>= 35%` GO gate on claims.
- **C3 claims `cold_pipe` regression vs C2 (rejected):** `cand_cold_pipe` trails `c2` by `+1.4%..+2.3%` on `real_claims_pq` (`-16.54%` vs `-17.96%`), `real_x1818_l12_wiki` (`-17.88%` vs `-19.42%`), and `syn_sc_claims` (`-14.17%` vs `-16.45%`) because `cand_cold_pipe` runs `build_merged_builder`, allocates `opt_rows`, and executes `emit_json_string` + `hash_bytes` *inside* `measured(...)` (unlike `cold_pipe`). No claim is made that C3 improves claims `cold_pipe` over C2.
- **ABBA variance notes:** `real_pp_claims_30` 1T `c3` was bimodal (`[1652.0, 1579.6, 808.9, 1121.6, 815.2]`, `+12.9%` median; 4T `-23.9%`). `syn_sc_narrow` 4T (20 ms Regime 3) oscillated between 36.9 and 38.9 MiB (one 2 MiB allocator segment) across all 4 arms including `base`.
- **Regime 3 disclosure:** direct compilation saves at most `<= 0.48%` E2E / `<= 0.20%` `cold_pipe` on `syn_sc_narrow`, `real_labels_pq_forced`, `real_labels_pq_map`, `syn_sc_usual`, and `syn_sc_events` (small `-0.95%..-2.48%` E2E deltas reflect `unattributed_ir` and code-layout shifts in `front_ir`).

## 5. Non-double-counted composition with `S1`, `M1`, and `M5`

Using disjoint stage ownership across `[Front, F1, F2+drop_dag, F3..F6, F7ab, Decode]`:

- **`S1` (`SummaryArena`, `Front + F1`):** excludes `C1`'s `F1` delta (`-4.3M` to `-4.4M Ir` on `real_claims_pq` / `real_x1818_l12_*`); only `C1`'s `F2+drop_dag` saving is additive (`-41.5M Ir` / `-15.9%` of `cold_pipe` on `real_claims_pq`, `-46.1M` / `-17.4%` on `real_x1818_l12_wiki`, `-463.7M` / `-15.9%` on `syn_sc_claims`).
- **`M1` (`m1-early-map` / `m1-forced-dag-bypass`):** applies exclusively to forced-map columns (`c0_labels_forced`, `c0_descriptions_forced`, `c0_sitelinks_forced`); `0.00%` hit on claims, entities, and wide production schemas. Disjoint from `C1`/`C2`/`C3`.
- **`M5` (`StreamPlan`, `Decode` only, conservative `-46.78%` decode `Ir`):** strictly disjoint additive `cold_pipe` totals:
  - `real_prune_sensors`: `C3` `-46.96%` + `M5` `-13.38%` = **`-60.34%`**
  - `syn_wide_norewrite_2000`: `C3` `-37.71%` + `M5` `-21.27%` = **`-58.98%`**
  - `syn_deep_12_norewrite`: `C3` `-23.17%` + `M5` `-24.15%` = **`-47.32%`**
  - `real_x1818_l12_def`: `C3` `-18.87%` + `M5` `-15.52%` = **`-34.39%`**
  - `syn_sc_narrow` *(Regime 3)*: `C3` `+0.18%` + `M5` `-28.10%` = **`-27.92%`**

## 6. Independent audit summary

Read-only audit ([`audit_summary.md`](2026-12-28-finalization-direct-compile/audit_summary.md)) returned **`PASS WITH NOTES`** (0 blocking findings):
- Confirmed `default = []`, zero dependency/lockfile changes, `compile_error!` mutual exclusion (`exit=101`), zero `unsafe`, and strict gating of `compile-semantic-corrections`.
- Confirmed 5/5 baseline SHA-256s, 14/14 binary provenance entries, **66/66** ladder, **90/90** E2E, **33/33** `cold_pipe` (`schema_hash` and `decode_hash`), **4/4** fallback, **48/48** ABBA sample hash parity, **0** bogus 1-`Ir` entries, and **0** arithmetic diffs across `candidate_summary.json`.
- Logged 5 non-blocking notes: latent cursor-desync on inner record error inside `direct_arrow.rs:237`; minor doc drift in `PROOF-OBLIGATIONS.md` (lines `58`, `74`, `107`; code matches `avrotize 0.2.0` / stricter `< 35` cutoff); structural batch-geometry `decode_hash` (cell-level parity checked in `finalise_compile_parity.rs`); 2 baseline-only extra keys in `candidate_summary.json`; and unchecked `u32` casts in `dag_typed.rs:407-410`.
