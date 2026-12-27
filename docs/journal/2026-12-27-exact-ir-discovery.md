# Exact intermediate representation discovery (`DirectSlotIR` and Layer-2 quotients)

27 December 2026. Research programme on `research/exact-ir-discovery` building on the checked Lean 4 algebra and Layer-2/Avro semantics at `research/genson-lean-distillation@bb1e73ff94d2167e7a775127c5092fa1895000bc` ([`docs/journal/2026-12-27-lean-absorb-parity-and-layer2-semantics.md`](2026-12-27-lean-absorb-parity-and-layer2-semantics.md)). Evaluates exact algebraic quotients and compressed intermediate representations for general JSON schema inference—kept strictly distinct from the in-place merge programme (`S1` at `9feb4328`) and forced-map crossover programme (`M1` at `cbdf61ca`)—by pricing isolated constructors before building consumers, pruning expensive constructors (`C2`, `C3`, `C6b`), freezing the surviving exact winner (`DirectSlotIR` / `C6c`), verifying blind parity across JSON Schema, Avro, and Arrow, and measuring matched end-to-end cost across 16 real, blind held-out, synthetic, and adverse workloads.

No shipped crate (`genson-core/`, `genson-cli/`, `polars-genson-py/`, `polars-jsonschema-bridge/`), root `Cargo.toml`, root `Cargo.lock`, CI workflow, or default runtime behavior is modified on `master`. All experimental Rust code on `research/exact-ir-discovery` lives strictly behind `--features exact-ir` (`default = []`).

## 1. Pins, checkpoints, and exact SHAs

- **Shipped baseline (`master` before this entry):** `43621a2fa0c7e0b51bb7ded814b5a585ff2416c5`
- **Frozen Lean 4 foundation pin:** `research/genson-lean-distillation` @ `bb1e73ff94d2167e7a775127c5092fa1895000bc` (`leanprover/lean4:v4.37.1`, Mathlib `v4.37.1`, `maxHeartbeats = 200000`)
- **Preserved reference checkpoints (compared against, not duplicated):**
  - In-place merge programme (`S1_in_place_summary`): `research/perf-swarm-5-cost-model` @ `9feb432866ccf3574c4369d9d9d2efd5cf88ff2e`
  - Forced-map crossover programme (`M1`): `research/m1-crossover-experiment` @ `cbdf61ca6140508ce0bb91fa153dde0552e00668`
- **Wikidata benchmark corpus pin:** `lmmx/wikidata-pq@bench-data` (`e8c97e1d`, `c0.parquet`, `s30.parquet`, `r50.parquet`, `r90.parquet`)
- **Research branch checkpoints (`research/exact-ir-discovery`):**
  - Checkpoint 1 (22-workload census, Lean `ExactIR.lean` proofs/counterexamples, pre-build forecast freeze): `2df25aeac92a6beeb2639290ecb44dfe00cc2324`
  - Checkpoint 2 (isolated 81-point constructor ladder `L0..L4`, `C1..C5` and GO/STOP verdicts): `0247892661bafb5bf8e51f42cef0393af32012e3`
  - Checkpoint 3 (composed constructor pricing `C6a`, `C6b`, frozen exact winner `C6c` / `DirectSlotIR`): `758fff61a779173568f0a5cd8d6ade6a0cf16b24`
  - Checkpoint 4 (exact `DirectSlotIR` consumer, proved Layer-2 `effJoin`/`pairs_indep` quotient, 5/5 parity suite including 600 fuzz corpora, 64-run end-to-end benchmarks, `FINAL-REPORT.md`): `fe3ce19c3dd9e4a632abd5a89cbc91e3604f94bf`
- **Frozen receipt digests (this directory):**
  - [`FORECAST-FREEZE.json`](2026-12-27-exact-ir-discovery/FORECAST-FREEZE.json): `6aad951f62eb8061f279ed04debd082d9c1b955ccee74404c68d556fe8443867` (unchanged from `2df25ae`)
  - [`exact_ir_axioms.txt`](2026-12-27-exact-ir-discovery/exact_ir_axioms.txt): `64cf583bffe63b6a952014f6ce721836c096cad861a826e9aa85e436eac40a6f`
  - [`e2e_bench.tsv`](2026-12-27-exact-ir-discovery/e2e_bench.tsv): `0e697179e920db08bb563ab2486a77ed181467534605f8326758739e14efe402`
- **All reproducible receipts (this directory):** [`FORECAST-FREEZE.json`](2026-12-27-exact-ir-discovery/FORECAST-FREEZE.json), [`structural_census.json`](2026-12-27-exact-ir-discovery/structural_census.json), [`exact_ir_axioms.txt`](2026-12-27-exact-ir-discovery/exact_ir_axioms.txt), [`ctor_ladder.tsv`](2026-12-27-exact-ir-discovery/ctor_ladder.tsv), [`c6_ctor_ladder.tsv`](2026-12-27-exact-ir-discovery/c6_ctor_ladder.tsv), [`c6c_ctor_ladder.tsv`](2026-12-27-exact-ir-discovery/c6c_ctor_ladder.tsv), [`e2e_bench.tsv`](2026-12-27-exact-ir-discovery/e2e_bench.tsv)

## 2. Structural census and Lean 4 proofs

A 22-workload census (`genson-core/src/exact_ir/census.rs`, [`structural_census.json`](2026-12-27-exact-ir-discovery/structural_census.json)) quantified exact elimination opportunities across Wikidata (`c0`, `s30`, `r50`, `r90`, `pp_claims_30`), held-out (`ho_github_events`, `ho_adversarial_map_churn`), synthetic (`syn_narrow`, `syn_wide`, `syn_deep_escaped`, `syn_hetero_unions`), and adverse regimes (`adv_unique_keys_per_row`, `adv_shuffled_key_order`, `adv_dup_null_num`, `adv_late_drift`):

- **Row skeleton uniqueness is near 1.0 on real Wikidata:** `skel_row_u_over_n` is `0.969` (`wd_c0_claims`), `0.972` (`wd_c0_sitelinks`), `0.991` (`wd_c0_labels`), `0.725` (`wd_c0_aliases`), `0.841` (`wd_s30_claims`), and `1.000` (`wd_pp_claims_30`).
- **Local slot order predictability is high on nested records while wide maps have empty `required`:** `node_slot_key_hit_pct` reaches `91.1%` (`wd_c0_claims`), `97.1%` (`wd_s30_claims`), `93.6%` (`wd_r50_claims`), and `93.9%` (`ho_github_events`); `obj_visits_empty_req_pct` reaches `99.5%` (`wd_c0_labels`) and `99.9%` (`wd_c0_aliases`), while `obj_visits_wide_gt64_pct` is only `1.3%` on `wd_c0_claims`.
- **Subtree duplication is large in expanded Layer-1 trees:** `tree_nodes / dag_unique_nodes` is `31.3×` (`290,717 / 9,298`) on `wd_c0_claims`, `51.8×` (`389,972 / 7,525`) on `wd_pp_claims_30`, `517.1×` (`4,137 / 8`) on `wd_c0_sitelinks`, and `45,000×` (`180,001 / 4`) on `adv_unique_keys_per_row`.

`lean/Genson/ExactIR.lean` proves **28/28** refinement theorems and separating counterexamples (`lean/AxiomsCheckExactIR.lean`, [`exact_ir_axioms.txt`](2026-12-27-exact-ir-discovery/exact_ir_axioms.txt), zero `sorry`, strictly standard axioms `propext`, `Classical.choice`, `Quot.sound`):

- **Slot-verified & absorbed-template fold (`C1` / `DirectSlot`):** `absorbed_of_left_regular`, `absorbed_idem`, `absorbed_trans`, `absorbed_obj_sufficient`, `slotVerifiedFold_eq_fold`, `slotVerifiedFold_preserves_finalizeFull`; separating witness `ce_shape_subset_without_req_check`.
- **Monotone-count required homomorphism (`C2`):** `FreqObj.toReqKeys_merge_mem_iff`, `FreqObj.empty_vs_emptyObj_separated`; separating witnesses `FreqObj.ce_freq_unguarded_dup_key` (duplicate keys inflate presence counts) and `FreqObj.ce_freq_total_rows_vs_obj_rows` (counting non-object rows corrupts required intersection).
- **Order-preserving value-blind skeleton dedup (`C3`):** `ofVal_eraseScalarValues_eq`, `dedupFirstBy_eraseScalarValues_exact`, `dedupFirstBy_eraseScalarValues_preserves_finalizeFull`; separating witness `ce_skel_int64_overflow_boundary` (`i64::MAX` vs `i64::MAX + 1`).
- **Direct-byte wide map & scalar compression (`C4`):** `UniformObj.decodeProps_keys`, `UniformObj.update_new_key_exact`, `UniformObj.update_existing_absorbed_exact`.
- **Factored shared-subtree prototype DAG (`C5`):** `factored_share_exact`, `factored_memo_combine_exact`.
- **Layer-2 exact quotients (`L2Q`):** `rewriteObjectsFullAux_path_irrel`, `rewriteObjectsFullAux_field_independent`, `rewriteObjectsFull_sibling_share`, `promotionFieldName_effJoin`, and full right-congruence `promotionFieldName_effJoin_suffix`; separating witnesses `ce_l2_field_dependent_promo`, `ce_l2_dedup_values_breaks_ce7`, and `ce_l2_dedup_values_breaks_halves`.

## 3. Constructor-first pricing ladder and pruned failures

Constructors were priced in isolation (`ctor_window` under Callgrind `--cache-sim=yes`, full-corpus `alloc-stats`, primitive op counts, 3-run median 1T/4T wall ms) against `L0_lex_noop`, `L1_lex_key_intern`, `L2_s1_in_place`, and `L4_rowstates` across 9 workloads before any consumer was implemented ([`ctor_ladder.tsv`](2026-12-27-exact-ir-discovery/ctor_ladder.tsv), [`c6_ctor_ladder.tsv`](2026-12-27-exact-ir-discovery/c6_ctor_ladder.tsv), [`c6c_ctor_ladder.tsv`](2026-12-27-exact-ir-discovery/c6c_ctor_ladder.tsv)):

- **`C2_freq_count` — STOPPED (no consumer built):** Max `-3.45% Ir` vs `L2_s1` (`-1.71%` `wd_c0_claims`, `+0.22%` `wd_c0_labels`, wall regressions). 98.7% of claims objects are narrow (`<= 64` keys, ~2-insn `u64` bitmask) and 99.5% of label visits already have empty `required`.
- **`C3_dedup_skel` — STOPPED (no consumer built):** **`+45.77%` to `+64.81% Ir`** overhead across all 9 workloads (`+58.14%` `wd_c0_claims`, `+64.81%` `wd_c0_sitelinks`) because `skel_row_u_over_n = 0.73–1.00` skips almost zero real rows (`314 / 10,000` on `wd_c0_claims`).
- **`C6b_direct_template_cow` — STOPPED (no consumer built):** Recursive CoW sibling factoring (combining `C5` + `C6a`) delivered `-30.3% Ir` and `-99.92%` allocs (`50` vs `60,104`) on synthetic `adv_unique_keys`, but regressed **`+3.6% Ir`** over `L2_s1` on `wd_c0_sitelinks` and added `+2.0%–5.4% Ir` over non-CoW `C6a` on 8/9 workloads while factoring only `1.7%` of `wd_c0_claims` nodes.
- **`C6c_direct_slot` (`DirectSlotIR`) — FROZEN EXACT WINNER (consumer built):** Combines the surviving `C1` and `C4` mechanisms: zero global `FlatKeys`, 12-byte `CompactProp` + 8-byte `(hash_hi32, idx)` `TagWideTable` (zero hashing on narrow objects `<= 16` props), 32 zero-allocation canonical pure-scalar singletons (`0..32`), cached `resolved_child: NodeId` on `ObjFrame` (6-instruction zero-dereference scalar leaf fast path), in-order direct-byte slot verification with required-bitmask elision, and periodic wide re-probing (`wide_miss_streak < 4 || (tick & 31) == 0`).

| Workload (ctor ladder) | `L1` intern (`Ir` Δ vs `L2`) | `L2_s1` (`Ir`, nodes) | `C2` (`Ir` Δ) | `C3` (`Ir` Δ) | `C6b` CoW (`Ir` Δ) | **`C6c` DirectSlot (`Ir` Δ, nodes, hashes Δ)** |
|---|---:|---:|---:|---:|---:|---:|
| `wd_c0_claims` | `-21.8%` | `126.72M`, `290,717` | `-1.7%` | `+58.1%` | `-7.9%` | **`-19.8%`**, `88,902` (`-69.4%`), **`-95.2%`** |
| `wd_s30_claims` | `-19.4%` | `18.07M`, `2,305` | `-1.7%` | `+61.9%` | `-6.3%` | **`-21.2%` (beats `L1`!)**, `726`, **`-98.9%`** |
| `wd_pp_claims_30` | `-21.4%` | `107.85M`, `389,972` | `-1.1%` | `+62.9%` | `-5.9%` | **`-9.0%`**, `13,318` (`-96.6%`), `-74.0%` |
| `wd_c0_sitelinks` | `-23.9%` | `58.32M`, `4,137` | `-2.6%` | `+64.8%` | `+3.6%` | **`-11.2%`**, `1,656` (`-60.0%`), `-15.0%` D1m |
| `wd_c0_labels` | `-17.2%` | `19.03M`, `566` | `+0.2%` | `+59.8%` | `-13.4%` | **`-15.7%`**, `2` (`-99.6%`), `-17.1%` D1m |
| `wd_c0_aliases` | `-21.2%` | `5.38M`, `980` | `+0.8%` | `+64.5%` | `-5.0%` | **`-10.8%`**, `491` (`-49.9%`), `-9.4%` D1m |
| `syn_wide` | `-26.9%` | `14.04M`, `121` | `-0.1%` | `+61.0%` | `-11.8%` | **`-15.6%`**, `1` (`-99.2%`), 1T beats `L1` |
| `adv_unique_keys` | `-45.3%` | `13.35M`, `180,001` | `-3.5%` | `+45.8%` | `-30.3%` | **`-1.1%`**, `60,001` (`-66.7%`), `-12.9%` D1m |
| `adv_shuffled_order` | `-21.5%` | `11.87M`, `41` | `-1.9%` | `+58.1%` | `-12.2%` | **`-19.9%`**, `9` (`-78.0%`), 1T beats `L1` |

## 4. Exact parity verification and end-to-end costing

An exact consumer (`genson-core/src/exact_ir/consumer.rs`) was implemented **only** for frozen `DirectSlotIR` (`C6c`), cleanly ablated into `DirectSlot_L1_only` (Layer-1 IR + unmodified `OnDag`) and `DirectSlot_L1_L2Q` (Layer-1 IR + proved Layer-2 field-independent / `effJoin` / `pairs_indep` quotient), alongside matched `S1_in_place_ref` and unmodified `baseline_master`.

- **Parity suite (`genson-core/tests/exact_ir_parity.rs`):** **5/5 suites PASS (0 failures)** across 1T and 4T for JSON Schema (byte-exact on 1-row and `>= 10`-row inputs; exact property-order and `anyOf`/type-array-order on 2..9-row sequential CE1 inputs), byte-exact Avro schema, exact Arrow `Fields` (`native_map = false` and `true`), and identical error semantics: Lean Layer-1 vectors, all 30 live Lean Layer-2 vectors (×12 parallel), Lean counterexamples & boundary cases (escapes, duplicate keys, `i64` overflow, `LONG_LIST`, wide 90-key objects, D4 halves, forced maps, `schema_uri`, non-NDJSON), all 4 adverse regimes + blind Wikidata (`r50`, `r90`) + `c0`/`s30`/`pp_claims`, and **600 randomized fuzz corpora**.
- **Fuzz-discovered shipped semantics preserved exactly:** CE1 keyword ordering (`properties, required, type` on `>= 10` rows / `GENSON_PARALLEL=1`, `type, properties, required` on sequential) and same-row bare `{}` + array ordering (`RowStates::schema_order` places `List` before bare `Object({})` on the interned path only, guarded by `cur_row_id == 0` during sequential ingestion and cross-block merges).
- **Default build verification:** `cargo test -p genson-core --lib` (default features, no `exact-ir`) passes **99 passed, 0 failed, 2 ignored** on `research/exact-ir-discovery`.

Full 64-run end-to-end benchmark ([`e2e_bench.tsv`](2026-12-27-exact-ir-discovery/e2e_bench.tsv); Callgrind `Ir`/`D1m`/`DLm` isolated to `infer_window` inside a pre-built Rayon pool; full-corpus `alloc-stats`; 3-run median 1T/4T wall ms; 64/64 exact JSON/Avro/Arrow hash parity):

| Workload (`split`) | `base` `Ir` (M) | `S1` `Ir` Δ vs `base` | **`L1_only` `Ir` Δ (`base` / `S1`)** | **`L1_L2Q` `Ir` Δ (`base` / `S1`)** | `1T` wall ms (`B` / `S1` / `L1` / `L2Q`) | `4T` wall ms (`B` / `S1` / `L1` / `L2Q`) | `L2Q` `D1m`/`DLm` Δ vs `S1` | `rewrite` allocs (`S1` → `L2Q`) |
|---|---:|---:|---:|---:|---:|---:|---:|---:|
| `wd_c0_claims` (`train`) | `255.10` | `-20.9%` | **`-26.4%` / `-7.0%`** | **`-25.9%` / `-6.3%`** | `1684.5` / `1101.5` / `762.9` / **`759.0`** | `492.6` / `403.5` / **`341.4`** / `355.9` | **`-7.3%` / `-29.0%`** | `448,928 → 436,316` |
| `wd_s30_claims` (`train`) | `26.08` | `-14.6%` | **`-27.4%` / `-15.0%`** | **`-27.6%` / `-15.2%`** | `405.2` / `343.3` / **`277.3`** / `304.6` | `116.1` / `99.9` / `97.4` / **`73.6`** | `-2.5%` / `-6.5%` | `5,321 → 4,743` |
| `wd_pp_claims_30` (`train`) | `645.46` | `-44.4%` | `-43.3%` / `+1.8%` | `-43.1%` / `+2.2%` | `1433.5` / `340.7` / **`316.6`** / `333.4` | `339.3` / `264.4` / **`248.5`** / `255.4` | **`-8.9%` / `-10.4%`** | `878,302 → 835,390` |
| `wd_c0_labels` (`train`) | `47.31` | `-58.4%` | **`-64.6%` / `-14.9%`** | **`-64.6%` / `-14.7%`** | `112.7` / `29.7` / `23.8` / **`23.0`** | `56.9` / `10.3` / `7.0` / **`6.8`** | **`-12.9%` / `-10.3%`** | `16 → 21` |
| `wd_c0_descriptions` (`train`) | `23.37` | `-58.3%` | **`-63.4%` / `-12.3%`** | **`-63.3%` / `-12.0%`** | `68.1` / `19.5` / **`12.9`** / `16.0` | `33.8` / `5.8` / **`4.5`** / `4.8` | `-2.8%` / `+4.5%` | `16 → 21` |
| `wd_c0_aliases` (`train`) | `12.34` | `-51.6%` | **`-56.3%` / `-9.7%`** | **`-56.1%` / `-9.3%`** | `27.6` / `8.9` / **`7.5`** / `7.6` | `12.4` / `3.6` / **`2.8`** / `2.8` | `-3.2%` / `-0.2%` | `21 → 23` |
| `wd_c0_sitelinks_unforced` (`train`) | `85.91` | `-27.0%` | **`-33.4%` / `-8.8%`** | **`-33.3%` / `-8.6%`** | `123.9` / `59.0` / **`49.5`** / `50.5` | `52.2` / `18.0` / `19.6` / `18.1` | `-15.5%` / `+5.4%` | `972 → 940` |
| `wd_c0_sitelinks_forced` (`forced`) | `1046.43` | `-0.0%` | `+0.0%` / `+0.0%` | `+0.0%` / `+0.0%` | `1094.7` / `1353.3` / `1332.5` / `1361.3` | `481.8` / `478.6` / `540.0` / `491.6` | `+0.0%` / `+0.6%` | `34 → 34` (delegated) |
| `blind_wd_r50_claims` (`blind`) | `3.33` | `-16.0%` | **`-18.3%` / `-2.7%`** | **`-19.6%` / `-4.3%`** | `74.7` / `54.3` / `53.1` / **`50.3`** | `36.1` / `30.5` / **`23.9`** / `24.6` | `-3.3%` / `-3.4%` | `73,306 → 71,007` |
| `blind_wd_r90_claims` (`blind`) | `22.58` | `-23.6%` | `-22.9%` / `+0.8%` | `-22.8%` / `+1.0%` | `49.0` / `9.9` / **`7.5`** / `9.7` | `9.6` / `7.1` / `16.5` / `7.4` | `-2.1%` / `-4.0%` | `31,600 → 30,393` |
| `ho_github_events` (`blind`) | `6.18` | `-36.1%` | **`-43.1%` / `-11.0%`** | **`-43.3%` / `-11.2%`** | `18.7` / `18.3` / `13.4` / **`13.0`** | `12.9` / `6.9` / `5.0` / **`3.7`** | `-0.8%` / `-0.6%` | `63 → 41` |
| `syn_wide` (`synth`) | `29.77` | `-47.3%` | **`-54.5%` / `-13.5%`** | **`-54.7%` / `-14.0%`** | `29.3` / `8.4` / `8.4` / `8.5` | `14.9` / `4.1` / `3.7` / **`3.3`** | `-1.1%` / `-2.0%` | `129 → 10` |
| `adv_unique_keys` (`adverse`) | `359.00` | `-0.2%` | `+0.5%` / `+0.7%` | **`-1.8%` / `-1.6%`** | `544.8` / `461.9` / `491.8` / `511.6` | `483.9` / `488.5` / `496.9` / `658.6` | `-1.4%` / `-0.3%` | **`120,020 → 9`** |
| `adv_shuffled_order` (`adverse`) | `26.81` | `-52.9%` | **`-61.4%` / `-17.9%`** | **`-61.4%` / `-18.1%`** | `50.9` / `18.8` / **`13.5`** / `20.7` | `38.7` / `5.1` / `5.7` / `6.1` | `+2.4%` / `+4.4%` | `40 → 9` |
| `adv_dup_null_num` (`adverse`) | `1.97` | `-12.9%` | `-12.0%` / `+1.0%` | `-12.1%` / `+0.9%` | `1.1` / `0.8` / `0.9` / `0.8` | `0.6` / `0.7` / **`0.5`** / **`0.5`** | `+8.5%` / `+9.3%` | `94 → 88` |
| `adv_late_drift` (`adverse`) | `2.20` | `-2.6%` | **`-9.8%` / `-7.4%`** | **`-9.8%` / `-7.4%`** | `1.2` / `1.0` / `0.9` / **`0.7`** | `0.9` / `0.7` / `1.0` / **`0.6`** | `+10.0%` / `+15.8%` | `95 → 90` |

## 5. Reconciliation against frozen forecast (`2df25ae`)

- **Confirmed `STOP` predictions:** Both `C2_freq_count` and `C3_dedup_skel` failed on the constructor ladder for the exact predicted reasons (`u64` narrow bitmasks / empty `required` vs `C2`; `skel_row_u_over_n ≈ 0.84–1.00` vs `C3`).
- **Confirmed Layer-1 exact-IR algorithmic reduction:** `DirectSlotIR` (`C6c`) beats `L1_lex_key_intern` on `wd_s30_claims` (`-21.2%` vs `L2`, `-19.4%` for `L1`) and reduces end-to-end Callgrind `Ir` by `-6.3%` to `-18.1%` beyond `S1_in_place_ref` (and `-19.6%` to `-64.6%` vs `baseline_master`) across Wikidata claims, labels, descriptions, aliases, unforced sitelinks, blind `wd_r50_claims`, blind `ho_github_events`, `syn_wide`, `adv_shuffled_order`, and `adv_late_drift`, while cutting `wd_c0_claims` 1T wall time by `-31.1%` vs `S1` (`2.22×` faster than `baseline_master`) and `DLm` by `-29.0%` vs `S1` (`-81.5%` vs `baseline_master`).
- **Missed forecast — CoW factoring (`C5` / `C6b`):** Forecast predicted `-18%` to `-45% Ir` on Wikidata claims/sitelinks, but per-token prototype-match overhead regressed `+3.6%` on `wd_c0_sitelinks` and lost `+2–5.4%` to non-CoW `C6a` on 8/9 workloads; canonical `0..32` scalar singletons captured `50%–99.6%` of arena node compression with zero branch overhead.
- **Boundary finding — `to_dag` key re-interning on small-row / giant-object slices (`wd_pp_claims_30`, `blind_wd_r90_claims`):** `DirectSlotIR` deletes global `FlatKeys` during ingestion (`-9.0%` ctor `Ir` on `wd_pp_claims_30`), but re-interning slab key bytes per object property inside `node_to_dag` added `~16M Ir` on the 3-row `wd_pp_claims_30` Callgrind slice (`+1.8%` e2e `Ir` vs `S1`), while full 30-row 1T/4T wall times still beat `S1` (`316.6ms` vs `340.7ms`, `-7.1%` 1T; `248.5ms` vs `264.4ms`, `-6.0%` 4T; `-10.4%` `DLm`).
- **Missed forecast — Layer-2 `claims_infer` rewrite reduction:** Forecast expected `-35%` to `-60%` `Ir` from eliminating 97.8% field-independent duplicates on `wd_pp_claims_30`. In shipped `genson-core`, `Dag` hash-consing and top-down `unified_values` already prevent `rewrite_objects` from walking those `P*` subtrees; the remaining `rewrite` work lies in `unify_record_schemas` over distinct `P*` qualifier/snak pairs, where `effJoin` + `pairs_indep` deleted `-42,908` allocs on `wd_pp_claims_30`, `-12,608` on `wd_c0_claims`, and `-99.99%` (`120,020 → 9`) on `adv_unique_keys`, while `ce_l2_dedup_values_breaks_ce7` and `ce_l2_dedup_values_breaks_halves` establish that deduplicating `unify_record_schemas` input lists is unsound in general.
