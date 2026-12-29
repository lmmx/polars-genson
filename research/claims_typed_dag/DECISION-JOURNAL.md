# Decision Journal: Claims Typed-DAG Compilation (`research/claims-typed-dag`)

Base commit: `master@ae35c7a083bca502cd70203b94f80daa5fc5581a` (includes C2 `record-avro` from #337 and `DirectSlot` from #336; both left untouched at `0` bytes diff).
Environment: 4-CPU Linux x86_64 cloud VM (`Intel(R) Xeon(R) CPU @ 2.00GHz`, 15 GiB RAM, `rustc 1.100.0`, `valgrind-3.22.0`). No production merge, no release, no physical dispatch.

## 1. Durable Checkpoint Ledger

| Checkpoint | Commit | Branch | Summary |
|---|---|---|---|
| **CP0** | `0abf164` | `research/claims-typed-dag` | Recovered C1 (`compile-typed-dag`) and full-lifetime/ladder/exact-decoded-value harness from `c2560f0` onto `master@ae35c7a` (`0` bytes diff on `record_avro.rs`). |
| **CP1** | `8f6c21d` | `research/claims-typed-dag` | Profiled `base` vs `c1` (Callgrind `Ir`, `alloc-stats`, 1T/4T wall/RSS); froze `FROZEN-GATES.json` (SHA-256 `cb2d85c7e28cc3c930c7b8ad4d42d0ff29aa9ba00bf04fe5ee5a5705d455aaa7`); wrote `BASELINE-PROFILE.md`, `ALTERNATIVES.md`, `PROOF-OBLIGATIONS.md`. |
| **CP2** | `af94735` | `research/claims-typed-dag` | Implemented and priced full 2×2 factorial ablation (`R1`=`dag-compact`, `R1+U1`, `R2`=`dag-typed-ir`, `R2+U1`) + `record-avro` composition; verified `398/398` exact parity + `2,000/2,000` decoded differential fuzz + active 7-row `claims_prune.jsonl`; wrote `ITERATION-1.md`. |
| **CP3** | `a72115b` | `research/claims-typed-dag` | Iteration 2 refinements on `R2+U1` (lazy on-demand `canon_hash` + O(1) structural fast-reject in `Dag::same`, exact quotient path homomorphism + per-symbol `sym_dot_bits`, short-string zero-`memcmp` symbol interning, direct-slice `RecordTerm` loops + tag-direct predicates); fixed `syn_sc_claims` dot-flag and `hash_sym32` avalanche bugs found via Callgrind; completed full Gate 0–3 pricing (`ITERATION-2.md`). |
| **CP4** | `9a75f09` | `research/claims-typed-dag` | Independent read-only Gate 4 audit caught two real edge-case bugs in `unification.rs` (`kinds_clash` OOB panic on `>= 6` non-standard types; `normalise_nullable` missing `NULLABLE_ARR_BASE` immediate unwrap). Fixed both, added regression tests in `tests/on_dag.rs`, re-verified `264/264` parity + `2,000/2,000` decoded fuzz + post-audit Callgrind & archived 4T sensors confirmation (`data/iter2_post_audit_check.json`); Gate 4 re-audit passed (`INDEPENDENT-REVIEW.md`). |
| **Isolated Candidate** | `9ce34c3` | `candidate/typed-ir-unify-slab` | Clean opt-in branch directly off `master@ae35c7a` exposing a single default-off feature `dag-typed-ir` (combining `R2` split typed-IR DAG + `U1` dense-slab unification). 10 files changed, `default = []`, `0` bytes diff on `record_avro.rs`/`interned.rs`/`dag.rs`/`phase.rs`/`Cargo.lock`, `0` `unsafe`, `0` compiler warnings, `rustfmt`-clean, independently audited (`PASS`), pushed to `origin/candidate/typed-ir-unify-slab`. |

## 2. Design Decisions & Disposition of Competing Alternatives

| Candidate | Architecture | `real_pp_claims_30` `F1+F2b+dd` `Ir` (vs `base`) | `real_pp_claims_30` `F1+F2b` Allocs | Disposition |
|---|---|---:|---:|---|
| `base` (`master@ae35c7a`) | Generic arena `dag.rs` + `FxHashMap`-per-call unification | `1,524.21M` (+0.00%) | `925,018` | Baseline |
| `C1` (`compile-typed-dag`) | Arena + 40B `TermMeta` + eager 27 KB `Dag::new()` | `890.76M` (-41.56%) | `420,357` | **Rejected** — fails small-schema guard (`real_prune_sensors` +16.78% bytes, +74%/+76% wall), `syn_sc_claims` `F1` +6.01%, `real_x1818_l26_def` +61% bytes, leaves 560M `F2b` |
| `R1` (`dag-compact`) | Zero-alloc `Dag::new()`, immediates, 32B `TermMeta`, `canon_hash` | `669.28M` (-56.09%) | `412,568` | **Rejected / Superseded** — without `U1`, leaves 458M `Ir` and 401k allocs in `F2b` |
| `R1+U1` (`dag-compact,unify-dense-slab`) | `R1` + stamped CSR dense-slab unification | `383.92M` (-74.81%) | `53,348` | **Rejected / Superseded** — `F1` 1.78× heavier than `R2`, fails `real_x1818_l26_def` `F1` bytes guard (+5.13% vs `<= 0.0%`) |
| `R2` (`dag-typed-ir`) | `R1` + first-class 24B `RecordTerm`, deferred `required`, O(1) nullability twin | `571.57M` (-62.50%) | `365,672` | **Rejected / Superseded** — without `U1`, leaves 453M `Ir` in `F2b` |
| **`R2+U1` Iter 1** | `R2` + `U1` | `285.50M` (-81.27%) | `12,334` | **Advanced to Iter 2** — remaining hotspots: eager `canon_hash`, `Dag::sym` `memcmp`, `OnDag::join` allocs, non-inlined `PropsView` closures |
| **`R2+U1` Iter 2 (post-Gate-4)** | `R2+U1` + lazy `canon_hash` + quotient path homomorphism + short-sym zero-`memcmp` + direct-slice loops + Gate-4 fixes | **`198.16M` (-87.00%) / `206.35M` (-86.46% post-audit)** | **`1,786` (-99.81%)** | **QUALIFIED** — clears all frozen Gates 0–4; extracted to `candidate/typed-ir-unify-slab@9ce34c3` |

All rejected/superseded designs (`C1`, `R1`, `R1+U1`, `R2`) remain preserved in commit history and on `research/claims-typed-dag` with their full measurement receipts under `research/claims_typed_dag/data/`.

## 3. Frozen Gate Scorecard (`FROZEN-GATES.json`, SHA-256 `cb2d85c7e28cc3c930c7b8ad4d42d0ff29aa9ba00bf04fe5ee5a5705d455aaa7`)

- **Untouched contracts:** `record_avro.rs` `0` bytes diff, `DirectSlot` (`interned.rs`) `0` bytes diff, `Cargo.lock` `0` bytes diff, `default = []`, `0` `unsafe` blocks.
- **Gate 0 (Exactness veto):** **PASS** — `264/264` `--mode verify` byte/IPC/fallback checks (`0` mismatches), `2,000/2,000` differential decoded Arrow `StructArray` + ordered pruned-value cases (`1,000` seeds × `2` map encodings) + active 7-row `claims_prune.jsonl`, plus `test_rewrite_on_dag_edge_cases_audit` and `test_dag_decoded_arrow_and_pruning_parity` on the isolated candidate branch.
- **Gate 1 (Stage budget `F1+F2b+dd`):** **PASS** — `5/5` claims corpora cut `Ir` by `-83.95%` to `-87.93%` (`-86.46%` post-audit on `real_pp_claims_30`, vs `>= 65%` gate), cut stage allocs by `-99.57%` to `-99.81%` (vs `>= 75%` gate), cut further `Ir` vs `C1` by `-66.68%` to `-79.30%` (vs `>= 35%` gate), cut `syn_sc_claims` `F1` by `-65.83%` (vs `<= 0%`), and cut `real_x1818_l26_def` `F1` bytes by `-50.03%` (vs `<= 0%`).
- **Gate 2 (Full-lifetime claims, 16 fresh procs/arm, 1T & 4T, through worker drain):** **PASS**
  - vs `base`: Avro `Ir` `5/5` (`-25.33%` to `-47.41%`), Avro both-width wall `4/5` (`>= 20%`, gate `>= 3`); Pipe `Ir` `5/5` (`-15.57%` to `-37.20%`), Pipe both-width wall `3/5` (`>= 15%`, gate `>= 2`); worst peak RSS `+1.91%` (gate `<= +5.0%`), peak live heap `<= +0.00%` everywhere.
  - vs `c1`: `Ir` `5/5` Avro (`-15.23%` to `-32.28%`) and `3/5` Pipe (`-10.69%` to `-23.86%`) (gate `>= 3`); both-width wall `>= 10%` with `>= 12/16` wins on `2/5` Avro and `3/5` Pipe (gate `>= 2`); worst RSS delta vs `c1` `+1.09%` (gate `<= +2.0%`).
  - Untouched `record-avro` composition (`r2u1-ra` vs `base-ra`): `-25.19%` to `-47.49%` `Ir` across all 5 claims (`10/10` width-corpus wall pairs win `12–16/16`), plus `-24.22%` `Ir` on `real_prune_sensors` and `-6.49%` on `real_x1818_l26_def`.
- **Gate 3 (Small-schema, non-claims, and exotic fallback guards):** **PASS**
  - `real_prune_sensors`: `Ir` `-17.15% / -11.98% / -11.76%` (`avro/pipe/metadata`), bytes `-14.69% / -4.44% / -4.41%`, post-audit archived 4T `avro` `+1.80%` primary / `-8.35%` rotated (both `<= +5.0%`).
  - All 11 non-claims guards: max `Ir` `+0.46%` (gate `<= +1.0%`), max bytes `0.00%` (`real_x1818_l26_def` `-0.68%`), `0/11` both-width wall regression `> +5.0%`.
  - All 4 exotic fallback probes (`early_root`, `last_prop`, `depth_36`, `admitted_wide`): `Ir` `-2.59%` to `-6.56%`, `n=32` wall `-6.31%` to `+2.11%` (`17–24/32` wins).
- **Gate 4 (Independent read-only audit):** **PASS** (both on `research/claims-typed-dag@9a75f09` after fixing both initial blocking findings and on isolated `candidate/typed-ir-unify-slab@9ce34c3`).

## 4. Remaining Bottleneck & Stop Condition

After Iteration 2, the entire `F1 + F2b + drop_dag` stage on `real_pp_claims_30` is down from `1,524.21M Ir` (`34.2%` of full Avro lifetime) to `206.35M Ir` (`~5.3%` of full lifetime) and its remaining profile is flat across irreducible symbol interning, record merging, and schema-tree traversal (`~19–42M Ir` each). Further compilation-side work would yield diminishing returns; the largest remaining end-to-end cost is now upstream JSON lexing/row ingestion (`~1.7B Ir`), outside the typed-DAG compilation scope.
