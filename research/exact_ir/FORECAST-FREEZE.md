# Pre-Build Frozen Forecast & Constructor-First Stop Gates

Frozen **before** implementing any candidate IR constructor or end-to-end consumer.

- **Checked Lean foundation pin:** `research/genson-lean-distillation@bb1e73ff94d2167e7a775127c5092fa1895000bc`
- **New Lean proofs & counterexamples:** `lean/Genson/ExactIR.lean` (26/26 theorems audited via `lean/AxiomsCheckExactIR.lean`, receipt `research/exact_ir/data/exact_ir_axioms.txt`; zero `sorry`, zero `admit`, zero `native_decide`, standard axioms `{propext, Classical.choice, Quot.sound}` only)
- **Preserved comparison checkpoints (distinct programmes, not duplicated):**
  - Shipped baseline (`master`): `43621a2fa0c7e0b51bb7ded814b5a585ff2416c5` (`genson-core 1.4.1`)
  - In-place merge programme (`S1`): `research/perf-swarm-5-cost-model@9feb432866ccf3574c4369d9d9d2efd5cf88ff2e`
  - Forced-map crossover (`M1`): `research/m1-crossover-experiment@cbdf61ca6140508ce0bb91fa153dde0552e00668`
- **Structural census evidence:** `research/exact_ir/data/structural_census.json` (22 workloads: real Wikidata `c0`/`s30`/`r50`/`r90`/`pp_claims_30`, synthetic calibration/held-out, and 4 adverse uniqueness/order/dup-key/drift regimes).

## 1. Key Quantitative Census Findings Driving Candidate Design

1. **Global positional key cache fails on real Wikidata `claims` (`6.9%` hit on `c0_claims`, `0.5%` on `pp_claims_30`), whereas node-local slot verification hits `91.1%`–`97.1%`:**
   - `wd_c0_claims` (`16,586,333` keys): `global_last_key = 6.9%` vs `node_slot = 91.1%`, `absorbed_same_shape_key_share = 89.1%`.
   - `wd_s30_claims` (`9,361,812` keys): `global_last_key = 20.6%` vs `node_slot = 97.1%`, `absorbed_same_shape_key_share = 96.8%`.
   - `wd_r50_claims` (`1,203,387` keys): `global_last_key = 61.0%` vs `node_slot = 93.6%`, `absorbed_same_shape_key_share = 92.5%`.
   - `wd_pp_claims_30` (`2,179,082` keys): `global_last_key = 0.5%` vs `node_slot = 70.5%`, `absorbed_same_shape_key_share = 69.8%`.
   - **Implication:** `CONSTRUCTOR-LOWER-BOUNDS.md` treated `L1_lex_key_intern` (global `FlatKeys` hashing of every key) as an unbeatable lower bound. Direct-byte local-slot verification satisfies `constructor_must_distinguish_key_sets` while **deleting 91%–97% of key hashes**, so an exact constructor can break **below `L1`**.

2. **Whole-row skeleton uniqueness `u/n` is `0.84`–`1.00` on real Wikidata (falsifying whole-row dedup before building):**
   - `wd_c0_claims = 0.969`, `wd_c0_sitelinks = 0.972`, `wd_c0_labels = 0.991`, `wd_c0_descriptions = 0.931`, `wd_pp_claims_30 = 1.000`, `wd_s30_claims = 0.841`.

3. **Massive repeated substructure factoring across sibling properties in Layer-1 (`15×`–`45,000×`) AND field-independent redundancy in Layer-2 (`81%`–`99.99%`):**
   - `wd_c0_claims`: `290,717` tree nodes → `9,298` canonical DAG nodes (`31.3×`); `212,900 / 256,128` (`83.1%`) Layer-2 property edges are field-independent duplicates.
   - `wd_pp_claims_30`: `389,972` tree nodes → `7,525` canonical DAG nodes (`51.8×`); `378,140 / 386,645` (`97.8%`) Layer-2 property edges are field-independent duplicates.
   - `wd_c0_sitelinks`: `4,137` → `8` (`517.1×`); `wd_c0_labels`: `566` → `3` (`188.7×`, `100%` uniform slots); `wd_c0_aliases`: `980` → `4` (`245.0×`, `100%` uniform slots).
   - `ho_adversarial_map_churn`: `12,006` → `5` (`2,401.2×`); `adv_unique_keys_per_row`: `180,001` → `4` (`45,000.2×`).

4. **Wide map-like objects (`labels`/`descriptions`/`aliases`/`claims` root) pay double hashing in `S1` (`FlatKeys` string→`KeyId`, then `wide_index` `KeyId`→`prop_idx`) while `75%`–`99.9%` of visits already have `req = ∅` and `100%` uniform scalar/array values.**

## 2. Candidate Summary & Pre-Build Forecast Table

Full machine-readable predictions live in `FORECAST-FREEZE.json`. We do **not** trust CFAR `v2.1.0-cfar` absolute wall-time forecasts unconditionally (`err_1t_hw` P50 = `45.19%`); gating uses measured primitive op counts, Callgrind `Ir`/`D1m`/`DLm`, allocation counts/bytes, and matched multi-round 1T/4T wall/user times.

| Candidate | Mathematical Mechanism | Lean Proof / Counterexample | Forecast vs `L2` (`S1` ctor) | Pre-Registered Verdict |
|---|---|---|---|---|
| `C1_SlotGuardIR` | Local-slot direct-byte key check + absorbed-template short-circuit (`row_mask = (1<<j)-1` bailout) | `absorbed_obj_sufficient`, `slotVerifiedFold_eq_fold` / `ce_shape_subset_without_req_check` | `c0_claims`: **−22% to −38% `Ir`** (beats `L1`!); `s30_claims`: **−28% to −42% `Ir`**; `adv_shuffled`: 0% to +8% | **EXPECTED GO** |
| `C2_FreqCountIR` | Frequency-aware `(obj_count, pres_count)` exact homomorphism + per-object dup-key epoch guard | `toReqKeys_merge_mem_iff`, `empty_vs_emptyObj_separated` / `ce_freq_unguarded_dup_key`, `ce_freq_total_rows_vs_obj_rows` | `c0_claims`: **+3% to +15% `Ir`** (per-key writes on 98.7% narrow objs); `syn_wide`: −5% to +5% | **EXPECTED STOP** |
| `C3_DedupSkelIR` | Value-blind row skeleton `DedupFirst` stream quotient | `ofVal_eraseScalarValues_eq`, `dedupFirstBy_eraseScalarValues_exact` / `ce_skel_int64_overflow_boundary` | `c0_claims`: **+15% to +40% `Ir`** (`rowU=0.969`); `c0_labels`: **+10% to +30% `Ir`** | **EXPECTED STOP** |
| `C4_DirectWideIR` | Single-probe direct-byte wide table + monotone `req=∅` + uniform-scalar sibling compression | `UniformObj.update_new_key_exact`, `UniformObj.update_existing_absorbed_exact` | `c0_labels`: **−20% to −38% `Ir`**; `syn_wide`: **−15% to −30% `Ir`**; `c0_claims`: −5% to −14% | **EXPECTED GO** |
| `C5_CowFactoredIR` | Copy-on-Write shared-subtree prototype DAG across sibling keys + Layer-2 `isFieldIndependent` quotient | `factored_share_exact`, `rewriteObjectsFullAux_field_independent` / `ce_l2_field_dependent_promo`, `ce_l2_dedup_values_breaks_ce7`, `ce_l2_dedup_values_breaks_halves` | `c0_claims`: **−18% to −35% `Ir`**, **−70% to −92% allocs**; `sitelinks`: **−25% to −45% `Ir`**; `adv_unique`: **−30% to −55% `Ir`**, **−99.9% node allocs** | **EXPECTED GO** |

## 3. Constructor-First Gate Rule

Build isolated constructors (`L0`, `L1`, `L2_s1`, `L4_rowstates`, `C1..C5`) first with **zero consumers**. Any candidate that fails to reduce `Ir` by `≥ 10%` vs `L2_s1` on at least one major workload family, or regresses `> +10%` on non-pathological corpora, or whose constructor consumes more work than it deletes is **STOPPED** and never wired to a consumer.
