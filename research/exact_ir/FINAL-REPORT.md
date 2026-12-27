# Exact Intermediate Representation Discovery: Final Report

> **Branch:** `research/exact-ir-discovery` (strictly feature-gated behind `--features exact-ir`; zero default build/runtime changes).
> **Frozen Lean 4 foundation:** `research/genson-lean-distillation@bb1e73ff94d2167e7a775127c5092fa1895000bc`
> **Preserved reference checkpoints (distinct programmes, never duplicated):**
> - Shipped baseline (`master`): `43621a2fa0c7e0b51bb7ded814b5a585ff2416c5`
> - In-place merge programme (`S1_in_place_summary`): `research/perf-swarm-5-cost-model@9feb432866ccf3574c4369d9d9d2efd5cf88ff2e`
> - Forced-map crossover programme (`M1`): `research/m1-crossover-experiment@cbdf61ca6140508ce0bb91fa153dde0552e00668`
> **Frozen pre-build forecast (unmodified):** [`FORECAST-FREEZE.json`](FORECAST-FREEZE.json) & [`FORECAST-FREEZE.md`](FORECAST-FREEZE.md) at checkpoint `2df25aeac92a6beeb2639290ecb44dfe00cc2324`
> **Constructor-first checkpoints:** `0247892661bafb5bf8e51f42cef0393af32012e3` (`L0..L4`, `C1..C5`), `758fff61a779173568f0a5cd8d6ade6a0cf16b24` (`C6a`, `C6b`, frozen winner `C6c` / `DirectSlotIR`).

---

## 1. Executive Summary

We sought an algorithmically cheaper **exact** intermediate representation (IR) for general JSON schema inference—deleting operations *before* merging rather than re-tuning in-place merging (`S1`) or forced maps (`M1`)—grounded in the checked Lean 4 algebra (`bb1e73ff`), quantified by a 22-workload structural census, gated on an isolated constructor-first pricing ladder before any consumer was built, and verified end-to-end across JSON Schema, Avro, and Arrow.

1. **Machine-checked mathematical foundations (`lean/Genson/ExactIR.lean`, [`data/exact_ir_axioms.txt`](data/exact_ir_axioms.txt)):** **28/28** theorems and separating counterexamples compile in Lean 4.37.1 (`maxHeartbeats = 200000`, zero `sorry`, strictly standard axioms `propext`, `Classical.choice`, `Quot.sound`), proving exact refinement for five candidate IR families plus Layer-2 field-independent and path-collapse quotients (`effJoin` right-congruence), alongside **7 separating counterexamples** ruling out unsound shortcuts (omitting required-key intersection on shape subsets, unguarded duplicate-key frequency counting, counting total rows instead of object visits, ignoring `i64` overflow in value-blind skeletons, collapsing field-dependent `wrap_scalars` promotions, and deduplicating Layer-2 unification inputs across CE7 / `len >= 50` halves boundaries).
2. **Constructor-first pruning (STOPped expensive constructors before building consumers):**
   - **STOPPED:** `C2_freq_count` (max `-3.45% Ir`, wall regressions—narrow objects already pay ~2 instructions for `u64` bitmask intersection and wide maps already have empty `required` on 99.5% of visits), `C3_dedup_skel` (`+45.8%` to `+64.8% Ir` overhead—real Wikidata row skeleton uniqueness `u/n = 0.73–1.00`), and `C6b_direct_template_cow` (recursive CoW sibling factoring won `-30.3% Ir` / `-99.92%` allocs on synthetic `adv_unique_keys`, but regressed `+3.6% Ir` over `L2_s1` on `wd_c0_sitelinks` and added `+2.0%–5.4% Ir` on 8/9 workloads).
   - **FROZEN EXACT WINNER:** **`DirectSlotIR` (`C6c_direct_slot`)** eliminates the global `FlatKeys` table completely, packs properties into 12-byte `CompactProp` + 8-byte `(hash_hi32, prop_idx)` `TagWideTable` (zero hashing on narrow objects `<= 16` props), compresses all 32 pure-scalar unions into zero-allocation canonical singletons (`0..32`), caches `resolved_child: NodeId` directly on `ObjFrame` for a 6-instruction zero-dereference leaf fast path, and pairs direct-byte local-slot verification with required-bitmask elision and periodic wide re-probing. On the isolated constructor ladder, `DirectSlotIR` beat `L2_s1_in_place` on **9/9 workloads (`0` regressions)**, reduced key hashes by **`-95.2%` to `-98.9%`** and arena nodes by **`-50%` to `-99.6%`**, and **beat `L1_lex_key_intern`** on `wd_s30_claims` (`14.24M` vs `14.57M Ir`, `277ms` vs `296ms` 1T) as well as 1T wall time on `syn_wide` and `adv_shuffled_order`.
3. **100% blind parity across JSON Schema, Avro, Arrow, sequential/parallel, forced maps, and errors:** All 5 test suites in `genson-core/tests/exact_ir_parity.rs`—covering all Lean Layer-1 vectors, all 30 live Lean Layer-2 vectors (×12 parallel), all Lean counterexamples & edge boundaries, all 4 adverse regimes + blind Wikidata (`r50`, `r90`) + `c0`/`s30`/`pp_claims` + forced-map parity, and **600 randomized fuzz corpora** across 1T and 4T—pass with **0 mismatches**. All 64 full-corpus benchmark runs assert identical JSON Schema, Avro, and Arrow (`native_map = false` & `true`) hashes across 1T and 4T.
4. **Matched end-to-end results (16 workloads × 4 arms = 64 runs, [`data/e2e_bench.tsv`](data/e2e_bench.tsv)):**
   - Compared to shipped `baseline_master` (`43621a2`): `DirectSlotIR` cuts end-to-end Callgrind `Ir` by **`-26.4%`** on `wd_c0_claims` (`2.22×` faster 1T wall: `759ms` vs `1685ms`, `-85.1%` allocs, `-81.5%` `DLm`), **`-27.6%`** on `wd_s30_claims` (`-96.4%` allocs), **`-64.6%`** on `wd_c0_labels` (`4.9×` faster 1T, `8.4×` faster 4T, `-99.7%` allocs), **`-63.4%`** on `wd_c0_descriptions` (`5.3×` faster 1T), **`-56.3%`** on `wd_c0_aliases`, **`-33.4%`** on `wd_c0_sitelinks_unforced`, **`-43.3%`** on blind `ho_github_events`, **`-19.6%`** on blind `wd_r50_claims`, **`-54.7%`** on `syn_wide`, and **`-61.4%`** on adverse `adv_shuffled_order`.
   - Compared to `S1_in_place_ref` (matched reference of `9feb4328`): `DirectSlotIR` delivers genuine algorithmic reductions *beyond* in-place merging—cutting end-to-end Callgrind `Ir` by **`-7.0%`** (`-31.1%` 1T wall, `-15.4%` 4T wall, `-29.0%` `DLm`) on `wd_c0_claims`, **`-15.2%`** (`-26.3%` 4T wall) on `wd_s30_claims`, **`-14.9%`** (`-33.9%` 4T wall) on `wd_c0_labels`, **`-12.3%`** (`-33.6%` 1T wall) on `wd_c0_descriptions`, **`-9.7%`** on `wd_c0_aliases`, **`-8.8%`** on `wd_c0_sitelinks_unforced`, **`-11.2%`** (`-46.2%` 4T wall) on blind `ho_github_events`, **`-4.3%`** (`-21.6%` 4T wall) on blind `wd_r50_claims`, **`-14.0%`** on `syn_wide`, **`-18.1%`** on `adv_shuffled_order`, and **`-7.4%`** on `adv_late_drift`.
   - **Layer-2 ablation (`DirectSlot_L1_L2Q` vs `DirectSlot_L1_only`):** Adding the proved Layer-2 Field-Independent + Path-Collapse Quotient (`effJoin` + `pairs_indep`) deletes **`-99.99%`** of `rewrite` allocations on `adv_unique_keys` (`120,020 → 9`, `-1.6% Ir` vs `S1`), **`-92.2%`** on `syn_wide` (`129 → 10`), **`-77.5%`** on `adv_shuffled_order` (`40 → 9`), **`-42,908`** allocs on `wd_pp_claims_30`, and **`-12,608`** allocs on `wd_c0_claims`—while revealing why the remaining `rewrite` cost in `claims_infer` is dominated by `unify_record_schemas` over distinct `P*` qualifier/snak pairs rather than `rewrite_objects` tree walks (which `Dag` hash-consing already deduplicates).

---

## 2. Structural Census & Exact Algebraic Landscape

Raw evidence: [`data/structural_census.json`](data/structural_census.json) (22 real Wikidata, held-out, synthetic, and adverse workloads).

| Workload | Rows | Keys | Row Skel `u/n` | Local Slot Hit | Empty-Req Visits | Wide `>64` Visits | Tree Nodes | DAG Nodes | Factor Ratio | L2 Field-Indep Dup Edges |
|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| `wd_c0_claims` | 10,000 | 16,586,333 | `0.969` | `91.1%` | `9.7%` | `1.3%` | 290,717 | 9,298 | `31.3×` | `212,900 / 256,128` (`83.1%`) |
| `wd_s30_claims` | 7,301 | 9,361,812 | `0.841` | `97.1%` | `0.7%` | `0.0%` | 2,305 | 154 | `15.0×` | `1,646 / 2,020` (`81.5%`) |
| `wd_pp_claims_30` | 30 | 2,179,082 | `1.000` | `70.5%` | `2.6%` | `27.7%` | 389,972 | 7,525 | `51.8×` | `378,140 / 386,645` (`97.8%`) |
| `wd_c0_sitelinks` | 10,000 | 1,679,964 | `0.972` | `74.9%` | `2.3%` | `2.3%` | 4,137 | 8 | `517.1×` | `3,303 / 3,309` (`99.8%`) |
| `wd_c0_labels` | 10,000 | 557,521 | `0.991` | `0.3%` | `99.5%` | `100.0%` | 566 | 3 | `188.7×` | `563 / 565` (`99.6%`) |
| `wd_c0_descriptions` | 10,000 | 322,574 | `0.931` | `1.2%` | `75.2%` | `100.0%` | 441 | 3 | `147.0×` | `438 / 440` (`99.5%`) |
| `wd_c0_aliases` | 10,000 | 91,826 | `0.725` | `1.0%` | `99.9%` | `100.0%` | 980 | 4 | `245.0×` | `488 / 490` (`99.6%`) |
| `wd_r50_claims` | 7,000 | 1,203,387 | `0.263` | `93.6%` | `8.8%` | `2.5%` | 39,479 | 1,675 | `23.6×` | `28,686 / 34,826` (`82.4%`) |
| `ho_github_events` | 20,000 | 468,054 | `0.011` | `93.9%` | `15.4%` | `0.0%` | 73 | 17 | `4.3×` | `55 / 69` (`79.7%`) |
| `syn_wide` | 2,000 | 205,104 | `1.000` | `16.3%` | `0.0%` | `100.0%` | 121 | 5 | `24.2×` | `116 / 120` (`96.7%`) |
| `adv_unique_keys_per_row` | 3,000 | 180,000 | `1.000` | `0.0%` | `4.8%` | `4.8%` | 180,001 | 4 | `45,000×` | `179,997 / 180,000` (`100.0%`) |
| `adv_shuffled_key_order` | 10,000 | 400,000 | `1.000` | `42.5%` | `0.0%` | `0.0%` | 41 | 4 | `10.2×` | `37 / 40` (`92.5%`) |

Three structural laws drove our entire design:
1. **Row-level deduplication cannot win on real Wikidata:** `skel_row_u_over_n = 0.725–1.000` across every `c0`/`s30`/`pp` column—pre-hashing full row skeletons adds a second pass while skipping almost zero rows.
2. **Local key-slot order predictability is massive on nested records (`91.1%–97.1%` on claims, `93.9%` on GitHub events) while wide maps have zero `required` keys (`99.5%–99.9%` empty-req visits on labels/aliases):** Replacing global `FlatKeys` interning + per-object lookup with direct-byte local-slot verification on narrow objects and single-probe direct-byte `TagWideTable` on wide objects deletes ~95%–99% of hashing work.
3. **Pure-scalar leaves dominate node counts (`60%–99.6%` of arena nodes):** Replacing allocated scalar `SumNode`s with 32 canonical zero-allocation singletons (`0..32`) collapses `wd_c0_labels` to `2` nodes, `syn_wide` to `1` node, and `wd_pp_claims_30` from `389,972` to `13,318` nodes (`-96.6%`) without any CoW branch overhead.

---

## 3. Lean 4 Refinement Proofs & Separating Counterexamples

Module: `lean/Genson/ExactIR.lean` (checked by `lean/AxiomsCheckExactIR.lean`, receipt [`data/exact_ir_axioms.txt`](data/exact_ir_axioms.txt), 28/28 items, standard axioms only, zero `sorry`).

| Candidate / Quotient | Refinement Theorems | Separating Counterexamples (Ruled-Out Shortcuts) |
|---|---|---|
| **C1 / DirectSlot** (Slot-verified & absorbed-template fold) | `absorbed_of_left_regular`, `absorbed_idem`, `absorbed_trans`, `absorbed_obj_sufficient`, `slotVerifiedFold_eq_fold`, `slotVerifiedFold_preserves_finalizeFull` | `ce_shape_subset_without_req_check` (shape subset without required-key check breaks `required`) |
| **C2** (`FreqObj` monotone-count required homomorphism) | `FreqObj.toReqKeys_merge_mem_iff`, `FreqObj.empty_vs_emptyObj_separated` | `FreqObj.ce_freq_unguarded_dup_key` (duplicate keys inflate presence count); `FreqObj.ce_freq_total_rows_vs_obj_rows` (counting scalar/null rows corrupts required) |
| **C3** (Order-preserving skeleton deduplication) | `ofVal_eraseScalarValues_eq`, `dedupFirstBy_eraseScalarValues_exact`, `dedupFirstBy_eraseScalarValues_preserves_finalizeFull` | `ce_skel_int64_overflow_boundary` (`i64::MAX` vs `i64::MAX + 1` changes `integer` to `number`) |
| **C4** (`UniformObj` direct-byte wide map & scalar compression) | `UniformObj.decodeProps_keys`, `UniformObj.update_new_key_exact`, `UniformObj.update_existing_absorbed_exact` | — |
| **C5** (Factored shared-subtree prototype DAG) | `factored_share_exact`, `factored_memo_combine_exact` | — |
| **Layer-2 Exact Quotients** (Field-Independent & Path-Collapse `effJoin`) | `rewriteObjectsFullAux_path_irrel`, `rewriteObjectsFullAux_field_independent`, `rewriteObjectsFull_sibling_share`, `promotionFieldName_effJoin`, `promotionFieldName_effJoin_suffix` | `ce_l2_field_dependent_promo` (mixing `wrap_scalars` across distinct field names changes promoted keys); `ce_l2_dedup_values_breaks_ce7` (deduping `[int, str, int]` breaks nullability); `ce_l2_dedup_values_breaks_halves` (deduping across `len >= 50` alters halves split) |

---

## 4. Constructor-First Pricing Verdict & Preserved Failures

Full ladder tables: [`CONSTRUCTOR-LADDER-VERDICT.md`](CONSTRUCTOR-LADDER-VERDICT.md), [`data/ctor_ladder.tsv`](data/ctor_ladder.tsv), [`data/c6_ctor_ladder.tsv`](data/c6_ctor_ladder.tsv), [`data/c6c_ctor_ladder.tsv`](data/c6c_ctor_ladder.tsv).

| Arm | Verdict | Key Callgrind `Ir` Δ vs `L2_s1` | Consumer Built? | Mechanistic Reason |
|---|---|---|---:|---|
| `C2_freq_count` | **STOP** | `-1.7%` claims, `+0.2%` labels, `-3.5%` max | No | Per-key `(count, epoch)` writes cost more than 2-insn `u64` bitmask intersection on narrow objects and zero-cost empty-`req` skip on wide maps. |
| `C3_dedup_skel` | **STOP** | **`+45.8%` to `+64.8%`** (all 9 workloads) | No | Extra full skeleton hash pass with `u/n = 0.73–1.00` skips almost zero real rows. |
| `C1_slot_guard` | **SURVIVED** → folded into `C6c` | `-16.0%` `c0_claims`, `-17.2%` `s30_claims` | Folded | `-84.5%` key hashes via local slot verification, but still fell back to global `FlatKeys` + double-probing on misses. |
| `C4_direct_wide` | **SURVIVED** → folded into `C6c` | `-13.7%` `c0_claims`, `-10.5%` `pp_claims`, `0` regressions | Folded | Deleted `FlatKeys` (`-95.5%` hashes) and `-96.6%` `pp_claims` nodes via canonical scalar singletons, but used 24B `DirectProp` without `in_order` bitmask elision. |
| `C5_cow_factored` / `C6b_cow` | **STOP** (`C6b`) | `-30.3%` `adv_unique_keys`, **`+3.6%`** `sitelinks`, `+2–5.4%` vs `C6a` on 8/9 | No | Checking `match_stack` + `shared_ro` per token exceeded deleted work on real Wikidata; canonical `0..32` scalar singletons already deleted 60–99.6% of nodes at zero branch cost. |
| **`C6c_direct_slot` (`DirectSlotIR`)** | **FROZEN WINNER** | **`-19.8%`** `c0_claims`, **`-21.2%`** `s30_claims` (**beats `L1`!**), **`-19.9%`** `adv_shuffled`, `0/9` regressions | **Yes** | 12B `CompactProp` + 8B `TagWideTable` + canonical `0..32` scalar singletons + cached `resolved_child` 6-insn scalar fast path + `in_order` required-bitmask elision + periodic wide re-probing. |

---

## 5. End-to-End Parity & Adversarial Verification

Every consumer arm (`S1_in_place_ref`, `DirectSlot_L1_only`, `DirectSlot_L1_L2Q`) was verified against unmodified `baseline_master` (`infer_json_schema_from_strings`) across 1T and 4T for:
- **JSON Schema:** byte-exact on `1`-row and `>= 10`-row corpora (including CE1 keyword ordering `properties, required, type` and same-row bare `{}` + array `RowStates::schema_order` semantics), and exact structural + property-order + `anyOf`/`type`-array-order equality on `2..9`-row sequential inputs.
- **Avro Schema:** byte-exact JSON serialization equality.
- **Arrow Fields:** exact `avro_record_fields(&schema, false)` and `avro_record_fields(&schema, true)` equality.
- **Error semantics:** identical `Err(...)` behavior on empty input, invalid JSON, malformed NDJSON lines, and unsupported configurations.

Two subtle shipped-engine invariants were uncovered and made exact by the 600-corpus randomized parity fuzzer (`genson-core/tests/exact_ir_parity.rs`):
1. **CE1 keyword-order contract:** `rows.len() >= 10` (or `GENSON_PARALLEL=1`) takes `process_json_strings_interned`, emitting `properties, required, type`; sequential `< 10` rows uses `add_object` (`type, properties, required`).
2. **Same-row bare `{}` + array ordering (`interned.rs:466-481`):** On the interned path (`>= 10` rows), when a single row contributes both bare `{}` and `[...]` to the same node without inserting any property into `{}` during that row, `RowStates::schema_order` places non-bare `List` before bare `Object({})` (`[array, object]`), whereas sequential `< 10` rows and cross-block merges keep `[object, array]`. Tracked with zero hot-path overhead via `ORD_ARR_OBJ_BARE_SAME_ROW` and `cur_row_id == 0` sentinel for sequential/merge mode.

Test receipts:
- `cargo test --release -p genson-core --test exact_ir_parity --features "exact-ir,avro,parquet"` → **5/5 suites PASS** (Lean Layer-1 vectors, 30 live Lean Layer-2 vectors × 12 par, Lean counterexamples & boundaries, adverse + blind Wikidata corpora, 600 randomized fuzz corpora × 3 arms × 1T & 4T).
- `cargo test -p genson-core --lib` (default features, **no** `exact-ir`) → **99 passed, 0 failed, 2 ignored** (identical to `origin/master`).

---

## 6. End-to-End Costing Across 16 Workloads (Training, Blind Held-Out, Forced-Map, Synthetic, Adverse)

Raw evidence: [`data/e2e_bench.tsv`](data/e2e_bench.tsv) and [`data/e2e_bench.json`](data/e2e_bench.json) (64 runs: 16 workloads × 4 arms; Callgrind `Ir`/`D1m`/`DLm` isolated strictly to `infer_window` inside a pre-built Rayon pool; full-corpus `alloc-stats`, 3-run median 1T/4T wall & user ms, peak RSS, and full-corpus JSON + Avro + Arrow exact hash parity).

| Workload (`split`) | `base` `Ir` (M) | `S1` `Ir` Δ vs `base` | **`L1_only` `Ir` Δ (`base` / `S1`)** | **`L1_L2Q` `Ir` Δ (`base` / `S1`)** | `1T` wall ms (`B` / `S1` / `L1` / `L2Q`) | `4T` wall ms (`B` / `S1` / `L1` / `L2Q`) | `L2Q` `D1m`/`DLm` Δ vs `S1` | `rewrite` allocs (`S1` → `L2Q`) | Parity |
|---|---:|---:|---:|---:|---:|---:|---:|---:|:---:|
| `wd_c0_claims` (`train`) | `255.10` | `-20.9%` | **`-26.4%` / `-7.0%`** | **`-25.9%` / `-6.3%`** | `1684.5` / `1101.5` / `762.9` / **`759.0`** | `492.6` / `403.5` / **`341.4`** / `355.9` | **`-7.3%` / `-29.0%`** | `448,928 → 436,316` | EXACT |
| `wd_s30_claims` (`train`) | `26.08` | `-14.6%` | **`-27.4%` / `-15.0%`** | **`-27.6%` / `-15.2%`** | `405.2` / `343.3` / **`277.3`** / `304.6` | `116.1` / `99.9` / `97.4` / **`73.6`** | **`-2.5%` / `-6.5%`** | `5,321 → 4,743` | EXACT |
| `wd_pp_claims_30` (`train`) | `645.46` | `-44.4%` | `-43.3%` / `+1.8%` | `-43.1%` / `+2.2%` | `1433.5` / `340.7` / **`316.6`** / `333.4` | `339.3` / `264.4` / **`248.5`** / `255.4` | **`-8.9%` / `-10.4%`** | `878,302 → 835,390` | EXACT |
| `wd_c0_labels` (`train`) | `47.31` | `-58.4%` | **`-64.6%` / `-14.9%`** | **`-64.6%` / `-14.7%`** | `112.7` / `29.7` / `23.8` / **`23.0`** | `56.9` / `10.3` / `7.0` / **`6.8`** | **`-12.9%` / `-10.3%`** | `16 → 21` | EXACT |
| `wd_c0_descriptions` (`train`) | `23.37` | `-58.3%` | **`-63.4%` / `-12.3%`** | **`-63.3%` / `-12.0%`** | `68.1` / `19.5` / **`12.9`** / `16.0` | `33.8` / `5.8` / **`4.5`** / `4.8` | `-2.8%` / `+4.5%` | `16 → 21` | EXACT |
| `wd_c0_aliases` (`train`) | `12.34` | `-51.6%` | **`-56.3%` / `-9.7%`** | **`-56.1%` / `-9.3%`** | `27.6` / `8.9` / **`7.5`** / `7.6` | `12.4` / `3.6` / **`2.8`** / `2.8` | `-3.2%` / `-0.2%` | `21 → 23` | EXACT |
| `wd_c0_sitelinks_unforced` (`train`) | `85.91` | `-27.0%` | **`-33.4%` / `-8.8%`** | **`-33.3%` / `-8.6%`** | `123.9` / `59.0` / **`49.5`** / `50.5` | `52.2` / `18.0` / `19.6` / `18.1` | `-15.5%` / `+5.4%` | `972 → 940` | EXACT |
| `wd_c0_sitelinks_forced` (`forced`) | `1046.43` | `-0.0%` | `+0.0%` / `+0.0%` | `+0.0%` / `+0.0%` | `1094.7` / `1353.3` / `1332.5` / `1361.3` | `481.8` / `478.6` / `540.0` / `491.6` | `+0.0%` / `+0.6%` | `34 → 34` (delegated) | EXACT |
| `blind_wd_r50_claims` (`blind`) | `3.33` | `-16.0%` | **`-18.3%` / `-2.7%`** | **`-19.6%` / `-4.3%`** | `74.7` / `54.3` / `53.1` / **`50.3`** | `36.1` / `30.5` / **`23.9`** / `24.6` | **`-3.3%` / `-3.4%`** | `73,306 → 71,007` | EXACT |
| `blind_wd_r90_claims` (`blind`) | `22.58` | `-23.6%` | `-22.9%` / `+0.8%` | `-22.8%` / `+1.0%` | `49.0` / `9.9` / **`7.5`** / `9.7` | `9.6` / `7.1` / `16.5` / `7.4` | **`-2.1%` / `-4.0%`** | `31,600 → 30,393` | EXACT |
| `ho_github_events` (`blind`) | `6.18` | `-36.1%` | **`-43.1%` / `-11.0%`** | **`-43.3%` / `-11.2%`** | `18.7` / `18.3` / `13.4` / **`13.0`** | `12.9` / `6.9` / `5.0` / **`3.7`** | `-0.8%` / `-0.6%` | `63 → 41` | EXACT |
| `syn_wide` (`synth`) | `29.77` | `-47.3%` | **`-54.5%` / `-13.5%`** | **`-54.7%` / `-14.0%`** | `29.3` / `8.4` / `8.4` / `8.5` | `14.9` / `4.1` / `3.7` / **`3.3`** | `-1.1%` / `-2.0%` | `129 → 10` (`-92.2%`) | EXACT |
| `adv_unique_keys` (`adverse`) | `359.00` | `-0.2%` | `+0.5%` / `+0.7%` | **`-1.8%` / `-1.6%`** | `544.8` / `461.9` / `491.8` / `511.6` | `483.9` / `488.5` / `496.9` / `658.6` | `-1.4%` / `-0.3%` | **`120,020 → 9` (`-99.99%`)** | EXACT |
| `adv_shuffled_order` (`adverse`) | `26.81` | `-52.9%` | **`-61.4%` / `-17.9%`** | **`-61.4%` / `-18.1%`** | `50.9` / `18.8` / **`13.5`** / `20.7` | `38.7` / `5.1` / `5.7` / `6.1` | `+2.4%` / `+4.4%` | `40 → 9` (`-77.5%`) | EXACT |
| `adv_dup_null_num` (`adverse`) | `1.97` | `-12.9%` | `-12.0%` / `+1.0%` | `-12.1%` / `+0.9%` | `1.1` / `0.8` / `0.9` / `0.8` | `0.6` / `0.7` / **`0.5`** / **`0.5`** | `+8.5%` / `+9.3%` | `94 → 88` | EXACT |
| `adv_late_drift` (`adverse`) | `2.20` | `-2.6%` | **`-9.8%` / `-7.4%`** | **`-9.8%` / `-7.4%`** | `1.2` / `1.0` / `0.9` / **`0.7`** | `0.9` / `0.7` / `1.0` / **`0.6`** | `+10.0%` / `+15.8%` | `95 → 90` | EXACT |

---

## 7. Honest Reconciliation Against Frozen Forecast (`2df25ae`)

Per the pre-registration protocol, [`FORECAST-FREEZE.json`](FORECAST-FREEZE.json) was never edited after `2df25ae`. Comparing actuals against frozen predictions yields four concrete scientific lessons:

1. **Where predictions held strongly:**
   - Both predicted `STOP` candidates (`C2_freq_count`, `C3_dedup_skel`) failed on the constructor ladder for the exact predicted reasons (`u64` bitmask & empty-`req` dominance vs `C2`; `row_skel_u_over_n ≈ 0.84–1.00` vs `C3`).
   - `DirectSlotIR` (`C6c`) achieved its core Layer-1 goal: breaking the `L1_lex_key_intern` barrier on `wd_s30_claims` (`-21.2%` vs `L2`, beating `L1` `-19.4%`) and delivering `-8.8%` to `-18.1%` end-to-end `Ir` reductions *on top of* `S1` across Wikidata sparse claims, labels, descriptions, aliases, sitelinks, blind GitHub events, `syn_wide`, and `adv_shuffled_order`, plus `-31.1%` 1T wall / `-29.0%` `DLm` on `wd_c0_claims`.
2. **Why `C5` / `C6b` CoW factoring missed its forecast on Wikidata:**
   - We predicted `-18% to -45% Ir` for CoW sibling factoring on claims/sitelinks. In reality, CoW won big on synthetic `adv_unique_keys` (`-30.3% Ir`, `-99.92%` allocs), but regressed `+3.6%` on `wd_c0_sitelinks` and lost `+2%–5.4%` to non-CoW `C6a` on 8/9 workloads because checking prototype-match stacks and `shared_ro` on every token outweighed the `1.7%` of `wd_c0_claims` nodes it actually factored. Canonical `0..32` scalar singletons captured nearly all real-world arena compression (`-50%` to `-99.6%` nodes) at zero branch cost.
3. **Why `DirectSlot` showed `+1.8%` Callgrind `Ir` vs `S1` on the 3-row `wd_pp_claims_30` slice (despite `-9.0%` faster constructor and `-7.1%` faster full 30-row 1T wall time):**
   - `DirectSlotArena` eliminates the global `FlatKeys` table during `rows` ingestion (saving `9.7M Ir` on `pp_claims_30`). However, during `to_dag`, `S1Arena` maps each pre-interned `KeyId → Dag::Sym` once in a flat `Vec<Sym>`, whereas `DirectSlotArena::node_to_dag` hashes slab key bytes into `Dag::sym` per object property (`~16M Ir` on 3-row `pp_claims_30` with `389k` props across `13,318` objects). On small row counts with huge object counts (`pp_claims_30` 3-row slice and `r90_claims` 20-row slice), `to_dag` dominates enough to offset the constructor win in `Ir`; on full 30-row `pp_claims_30`, `DirectSlot` still finishes faster in both 1T (`316.6ms` vs `340.7ms`, `-7.1%`) and 4T (`248.5ms` vs `264.4ms`, `-6.0%`) with `-8.9%` `D1m` and `-10.4%` `DLm`. A single local-arena key-offset memo table in `node_to_dag` would eliminate that re-interning gap without re-introducing `FlatKeys` to the constructor hot path.
4. **Why Layer-2 `DirectSlot_L1_L2Q` cut `rewrite` allocations by `-99.99%` on `adv_unique_keys` (`120,020 → 9`) but only `-2.8%` to `-4.9%` on `claims_infer` (short of the `-35% to -60%` forecast):**
   - The census counted `378,140 / 386,645` (`97.8%`) field-independent duplicate edges in the expanded schema tree, expecting `rewrite_objects` to traverse them. In shipped `genson-core`, two things already prevent that traversal on `claims_infer`: (a) `Dag` hash-consing collapses identical subtrees during `to_dag`, and (b) `unified_values` runs top-down on `claims.P*` *before* `rewrite_objects` descends into `P*` children. The remaining `835k` `rewrite` allocations on `wd_pp_claims_30` (`436k` on `wd_c0_claims`) occur inside `unify_record_schemas` / `unify_field_schemas_halves` unifying heterogeneous `P*` qualifiers and reference snaks; our proved `effJoin` + `pairs_indep` quotient cleanly eliminated the path-duplicated portion (`-42,908` allocs on `pp_claims`, `-12,608` on `c0_claims`), while `ce_l2_dedup_values_breaks_ce7` and `ce_l2_dedup_values_breaks_halves` prove that further deduplication of `unify_record_schemas` input lists is unsound in general without altering Layer-2 `unify_field_schemas` semantics.

---

## 8. Epistemic Scope & Boundaries

- **Machine-checked (universal over Lean models):** 28 theorems and separating counterexamples in `lean/Genson/ExactIR.lean` (`exact_ir_axioms.txt`), building atop `bb1e73ff`.
- **Empirically verified (finite corpora + fuzzing):** 5/5 parity test suites (`exact_ir_parity.rs`, including 600 randomized corpora × 1T & 4T) and 64/64 full-corpus benchmark hash checks across JSON Schema, Avro, and Arrow.
- **Deterministic hardware-independent costing:** Callgrind `Ir`/`D1m`/`DLm` (isolated to `infer_window` / `ctor_window`) and `alloc-stats` exact stage allocation counters.
- **Environment-dependent timing:** 3-run median 1T/4T wall and user ms + Linux `VmHWM` peak RSS measured on this single remote Ubuntu 24.04 x86_64 VM; sub-10ms workloads (`aliases`, `adv_dup_null_num`, `adv_late_drift`) exhibit OS jitter in wall ms, so decisions are anchored primarily on deterministic Callgrind `Ir`/`D1m`/`DLm`, allocation counts, and larger corpora (`>= 20ms`).
- **Strictly out of scope / preserved:** Zero default changes (`genson-core/Cargo.toml` keeps `default = []`), zero edits to `.github/`, `genson-cli/`, `polars-genson-py/`, `polars-jsonschema-bridge/`, no forced-map duplication (`wd_c0_sitelinks_forced` delegates verbatim to the shipped/M1 path), and no production merges.
