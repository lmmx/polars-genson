# Cross-Stage Storage Organisation Decision Journal (`CP4`)

**Branch:** `research/storage-organisations` (base `master@ae35c7a083bca502cd70203b94f80daa5fc5581a`)
**Frozen prospective gates:** [`FROZEN-GATES.json`](FROZEN-GATES.json) (SHA-256 `ee5ea08249c487fd54df96fa2b6146e1242faf9e49fc20c28183ebc8f35d9136`, unchanged since `CP1`)
**Status:** Research, VM screening, held-out evaluation, and 5-round independent read-only review (`Gate G5: PASS`) complete. **No production merge, no default change, no release, no unregistered physical run.**

---

## 1. Executive Summary

Starting from shipped `master@ae35c7a` (`Org 0a: BaselineTape`) and the strongest shipped opt-in baseline (`Org 0b: StreamPlan #335 + record-avro #337`), we derived a compositional storage-effects model (`Q_Genson = Q_5^(raw, key_ord, req, jval)` in [`STORAGE-EFFECTS.md`](STORAGE-EFFECTS.md)), backed every preserved cross-stage invariant with executable separating examples (`SE-1..SE-9` in [`check_effects.py`](check_effects.py)), priced full-lifetime alternatives prospectively ([`PRICING-AND-GATES.md`](PRICING-AND-GATES.md)), and implemented and VM-screened **four materially different cross-stage storage organisations** behind `--features storage-org` (`default = []` untouched).

**Primary architectural verdict:**
- **Winning architecture:** **`Org 3` (`DynColOnePass`: Single-Pass Schema-Evolving Columnar Builder + Late Zero-Copy Cross-Block Reconciliation + `DirectPipeIR`)**.
  - Eliminates **both** Stage 1's intermediate schema arenas (`RowStates`, `SchemaBuilder`) and Stage 4's full-corpus JSON re-lexing pass across steady-state, map-heavy, wide, AND monotonically drifting corpora.
  - On the **6 unseen held-out workloads**, reduces deterministic full-lifetime `1T` Callgrind `Ir` by **`-45.3%` to `-71.7%` vs `Org 0a`** and **`-32.7%` to `-66.3%` vs `Org 0b`** (`StreamPlan + record-avro`), cuts `1T` wall time by **`-31.9%` to `-72.0%`**, cuts `4T` wall time by **`-42.5%` to `-76.9%`**, and lowers or holds `1T` peak live heap at **`0.36×–1.01×` `Org 0b`** (and `4T` `VmHWM` RSS at **`-8.4%` to `-39.0%`**). *(Note: because `record-avro` is a compile-time Cargo feature, the `storage_org_bench` binary built with `--features storage-org,record-avro` runs `Org 0a` as `Tape + record-avro`, a conservative baseline faster than unfeatured `avrotize`; true gains vs default `avrotize` are equal or larger.)*
  - Beats `Org 2` (`SpecInferDecode`) even on steady-state workloads (`real_labels_pq`, `syn_flat_50k`, `syn_nested_records_10k`, `ho_flat_typed_80k`, `ho_forced_map_nested_10k`), while avoiding `Org 2`'s `+45%..+55%` abort cliff on late-arriving fields, late `Int -> Float` widening (`SE-6`), cross-block field permutations (`SE-8`), and localized duplicate keys (`SE-5`).
  - Even on all 3 **adverse** workloads (`adv_struct_to_map_late_5k`, `adv_dup_keys_10k`, `adv_union_late_10k`), `Org 3` achieves **`-8.4%`, `-34.9%`, `-21.3%` `Ir` vs `Org 0a`** (`-3.9%`, `-18.9%`, `+4.2%` vs `Org 0b`) — beating `Org 0b` on 2 of 3 adverse workloads!
- **Complementary component kept:** **`Org 1` (`DirectPipeIR`)** is the shared zero-`Value` Stage 3 compiler + direct streaming decoder inside `Org 2` and `Org 3`. Standalone `Org 1` alone (keeping 2 lex passes) only matches `Org 0b` (`-0.0%` to `-2.2% Ir` vs `0b`) because `master@ae35c7a` already has `StreamPlan` and `record-avro` — proving empirically that **eliminating Stage 1 <-> Stage 4 double lexing is where the `50–66%` cross-stage win lives**, not another local S2/S3 tweak.
- **Secondary alternative (dominated on drift/adverse):** **`Org 2` (`SpecInferDecode`)** achieves `-46%` to `-63% Ir` vs `0b` on prefix-stable corpora with very low allocation counts on wide schemas (`syn_wide_500`, `ho_wide_collision_400`), but **fails `G2` and `G4`** (`+45.4%` to `+55.2% Ir` vs `0b`) whenever any late optional field, numeric widening, or localized anomaly misses the 16-row prefix. Preserved as a valuable upper-bound comparator and diagnostic proof of the single-pass ceiling.
- **Formally rejected control (preserved with receipts):** **`Org 4` (`SharedTape`)** retains a flat `Vec<Tok>` slab per block across `S1 -> S4`. As predicted by `Q_5` in `STORAGE-EFFECTS.md`, it **catastrophically fails memory bounds** (`1.60×–3.91×` peak live heap across `11/17` workloads, and `> 1.05×` on `13/17`; the remaining `6/17` are `syn_wide_500` `1.21×`, `ho_wide_collision_400` `1.09×`, `real_x1818_l12_def` `1.05×`, `ho_forced_map_nested_10k` `1.02×`, `real_prune_sensors` `0.99×`, `real_claims_pq` `0.77×`) while still losing on `Ir` and wall time to `Org 3` on every steady-state and drift workload. Kept intact in [`shared_tape.rs`](../../genson-core/src/storage_org/shared_tape.rs) as empirical confirmation of the storage-effects bound.

---

## 2. Gate-by-Gate Scorecard (`FROZEN-GATES.json`, `Org 3: DynColOnePass`)

| Gate | Requirement (Frozen at `CP1`) | `Org 3` Result (Iter 2 + CP4 Audit Fixes, All 17 Workloads) | Verdict |
| :--- | :--- | :--- | :--- |
| **`G0` Exactness & Safety** | Byte-exact Avro JSON, Arrow `StructArray` buffers/nulls, `PrunedValue` order; `>= 1000` fuzz seeds; `default = []` unchanged; `0` `unsafe`; `0` new deps | 17/17 workloads at `1T` & `4T` + `SE-1..SE-9` + 28 audit counterexamples (`R1..R4`) + real fixtures + `1,200` fuzz seeds = `0` diffs; `cargo check --all-targets` & `99/99` default tests pass; `0` `unsafe` in `storage_org/` and bench; `Cargo.lock` untouched | **PASS** |
| **`G1` Cross-Stage Work (`Ir` & Allocs)** | R1/R2/R3 `1T Ir` `<= -40%` vs `0a` and `<= -25%` vs `0b`; alloc count `<= -50%` vs `0a` | **Ir: `7/8` R1/R2/R3 PASS:** all `7` R1, R2, and synthetic R3 wide workloads hit `-45.3%..-71.7%` vs `0a` and `-32.7%..-66.3%` vs `0b`; the 8th R3 workload (`real_x1818_l12_def`, 12 giant mixed-union rows) falls back at `+19.0%` vs `0a` / `+24.7%` vs `0b`. **Allocs: PARTIAL:** R2 map workloads pass massively (`-83.7%` `real_labels_pq`, `-99.0%` `ho_forced_map_nested_10k`); R1 narrow (`syn_flat_50k`) is `-6.3%` near the `814`-alloc Arrow builder floor; R3 wide (`syn_wide_500`, `ho_wide_collision_400`) is `+58.6%..+141.0%` due to per-block `Box<str>` + `FxHashMap` | **PARTIAL (`7/8` R1–R3 `Ir`; `alloc count` on R1 floor & R3 wide)** |
| **`G2` Monotonic Late Drift** | Late field & `Int->Float` widening `<= -35%` vs `0a`, zero full-corpus re-lex (`lex_passes = 1.0`) | `syn_optional_drift_20k` (`-64.1%`), `ho_late_field_last_30k` (`-63.3%`), `ho_late_int_to_float_30k` (`-62.4%`), `ho_cross_block_order_20k` (`-63.4%`), all `lex_passes = 1.000` (vs `Org 2` failing all 4 with abort) | **PASS** |
| **`G3` Full-Lifetime Memory & Wall** | Peak live heap `<= 1.05×` baseline; `>= 7` interleaved wall rounds; measured through output drop + `rayon::broadcast` worker drain | **`1T` Peak Heap: PASS (17/17)** (`max 1.03×` on `real_labels_pq`, `0.36×–1.01×` on 16/17). **`4T` Peak Heap: 16/17 PASS** (`0.23×–1.03×`), **1 exception** (`real_x1818_l12_def` at `1.21×` `0a` / `1.22×` `0b` during Pass-1 concurrent giant-row bail). **Wall:** `9` samples/cell (`3` outer interleaved processes × `3` inner rounds; note `FROZEN-GATES.json` specifies `7` single-round interleaved processes) through full drain; `-42.5%..-76.9%` on all 6 held-out workloads at `4T`; **1 diagnosed `4T` fallback defect** on `real_x1818_l12_def` (`+240%`, see §4) | **PASS (`1T` & 16/17 `4T`) / 1 diagnosed `4T` fallback defect on `real_x1818_l12_def`** |
| **`G4` Adverse Fallback & Rejected Control** | Worst-case structural fallback `Ir` `<= +20%`; `Org 4` peak live heap bloat `>= +40%`; preserve rejected designs | All 3 adverse R5 workloads **PASS** (`-8.4%`, `-34.9%`, `-21.3%` vs `0a`; `-3.9%`, `-18.9%`, `+4.2%` vs `0b`); giant mixed-union R3 fallback `real_x1818_l12_def` is `+19.0%` vs `0a` (`+24.7%` vs `0b`). `Org 4` confirmed at `+60%..+291%` peak live heap bloat (`11/17` workloads) and preserved in `shared_tape.rs` | **PASS** |
| **`G5` Independent Review** | Fresh read-only auditor; `0` blocking findings | 5 fresh read-only audit rounds (`9116467` -> `cea5076`), culminating in **Round 5 `PASS` (`0` blocking findings)** recorded in [`INDEPENDENT-REVIEW.md`](INDEPENDENT-REVIEW.md) | **PASS** |

---

## 3. Explicit Separation of Claim Epistemology (`[DERIVED]` vs `[MODEL]` vs `[UNCERTAIN]`)

1. **`[DERIVED]` Exact Semantic & Deterministic Work Claims:**
   - The `Q_Genson` resource-effect lattice, the `Required < NullFirst < NullSecond` container-nullability ordering (`genson_rs::SchemaNode::to_dag` + `avrotize`), the unforced-map per-entry invariance condition (`B1`), and the 9 separating examples (`SE-1..SE-9`) + `WD-1` are exact deterministic properties verified by [`check_effects.py`](check_effects.py), `storage_org_parity.rs` (`1,200` fuzz seeds + audit counterexamples), and `17/17` workload hash checks.
   - `1T` Callgrind `Ir` and `alloc-stats` (`allocs`, `bytes`, `peak_live_bytes`) measure exact deterministic instruction and heap counts across the full cold-pipe lifetime (including output drop and `rayon::broadcast` teardown).
2. **`[MODEL]` Calibrated Projections vs Reality:**
   - Pre-build `FROZEN-GATES.json` intervals accurately predicted `Org 2`, `Org 3` (`R1`, `R2`, `R4`, `R5`), and `Org 4` heap bloat, while over-estimating standalone `Org 1` on `400–500` col wide schemas (`[-52%, -36%]` predicted vs `-16%..-19%` actual) because `record-avro` already eliminates S3 Avro `Value` materialisation at moderate widths and S2/S3 `OnDag` is fixed overhead.
3. **`[UNCERTAIN]` Worker/Host & Scheduling Effects Observed on the 2-Core / 4-vCPU KVM VM:**
   - `4T` wall-time IQRs widened sharply on large-allocation workloads (`syn_wide_500`: `24.42±24.19 ms` vs `15.84 ms` on the immediately preceding run of the identical binary; `ho_wide_collision_400`: `0b` IQR `±43.54 ms`; `real_x1818_l12_def`: `±117 ms`), consistent with `CFAR v2.4` HT contention on 2 physical cores and mimalloc's `> 335 KB` purge cliff. Accordingly, architectural conclusions rely primarily on deterministic `1T Ir` + `alloc-stats` corroborated by `1T` and `4T` interleaved wall medians, never on a single noisy `4T` wall run.

---

## 4. Honest Limitations & Exact Pre-Production Follow-Ups (Outside Scope of This Research Branch)

No production merge or default change is requested or performed here. Before any future opt-in production PR of `Org 3` (`DynColOnePass`), three concrete, narrowly scoped items are identified:
1. **Parallelize fallback chunks in [`storage_org/mod.rs:220-239`](../../genson-core/src/storage_org/mod.rs#L220-L239) and add a byte-budget early bail for giant rows (`real_x1818_l12_def`):**
   - Replace the sequential `for (arr_opt, b_idx) in fast_res` fallback loop in `run_direct_pipe` with `.into_par_iter()` (eliminating the `4T` `+240%` regression on `real_x1818_l12_def`), and bail early to `Org 1` when average row size exceeds a giant-row threshold (e.g. `> 64 KB/row` with `< 32` rows, avoiding Pass-1 concurrent giant-row `DynNode` allocation on `real_x1818_l12_def`).
2. **Per-block key interning / shared key table for wide multi-block schemas (`syn_wide_500`, `ho_wide_collision_400`):**
   - Replacing per-block `Box<str>` + `FxHashMap` allocations in `DynNode::Struct` with a block-local string slab or seeding block `1..B-1` from the 8-row probe's `Arc<[Box<str>]>` key table will eliminate the `+58.6%..+141.0%` allocation count overhead on wide records and close the remaining `~5 pp` `Ir` gap to `Org 2` on `syn_wide_500` / `ho_wide_collision_400`.
3. **Physical-host CFAR validation:**
   - Re-run registered physical-machine benchmarks (`CFAR v2.4` protocol) before any promotion beyond opt-in experimental status; this VM study explicitly makes no unregistered physical-run claims.

---

## 5. Phase 2 Production-Candidate Addendum (`CP5`–`CP9` on `master@439ffb8`)

**Branch:** `research/storage-org-prod-candidate` (base `439ffb8dc39ecf7665226414f36f52ba47d9e323`, post-`polars-genson 1.7.0`, preserving `default = ["dag-typed-ir"]` and `record-avro`).
**Immutable Phase 1 checkpoint:** `origin/research/storage-organisations@94569515974d6015e0b4637ea5009d27c784c2d6` (pushed and untouched).
**Fresh disjoint gates:** [`PHASE2-FROZEN-GATES.json`](PHASE2-FROZEN-GATES.json) (SHA-256 `fb4223a36eb24d675717e98788d069f2da6f83e168297a0c3ef12d30af2ac9b4`, frozen at `6ea7efc` prior to running `p2_heldout`; original `FROZEN-GATES.json` untouched).

### Architectural Decisions Recorded (`CP5`–`CP8b`)

1. **Target A — Giant Mixed-Union Fallback (`CP6` `1dba369`):**
   - **Rejected `A1`** (1-row `infer_to_rewritten_dag` + `decode_chunk_direct` probe): left `+7.1% Ir` on `real_x1818_l12_def` and regressed `syn_giant_homog_16` (`148.4 -> 181.7 M Ir`, `857 -> 8,728` allocs).
   - **Accepted `A2`**: parallelized `.into_par_iter()` fallback decoding in `storage_org/mod.rs`, skipped `avro_schema.clone()` when `prune.is_empty()` in `direct_pipe.rs`, and added a zero-waste single-row Pass-1 giant scout (`scout_b`) with Block-0 retention and `try_direct_decode = false` delegation on bail. Closed `real_x1818_l12_def` from `+19.5% Ir` / `+140% 4T wall` / `1.44× 4T heap` to **`-1.7% Ir` / `-6.9% 4T wall` / `0.98× 4T heap` vs `Org 0a`**, while holding `syn_giant_homog_16` at **`-48.0% Ir` vs `0b` (`-58.6%` vs `0a`)**.
2. **Target B — Wide-Schema Allocation Overhead (`CP7` `7745e76`):**
   - **Rejected `B2`** (`KeyTable` + move merge while keeping the 8-row `infer_to_rewritten_dag` probe): still `25,217` 1T allocs (`1.04×` `0b`) because the throwaway probe burned `~12,000` allocs and `11.4 M Ir`.
   - **Accepted `B3`**: contiguous `KeyTable` slab with raw byte-slice equality and flat open-addressed hash table, move-only `DynSchema::merge_from` with in-order fast path, DAG-direct `MapHintArena::from_dag`, zero-throwaway `DynNode` prefix probe with `rayon::join` Block-0 continuation, flat `DirectRecord.slots: Vec<u32>`, zero-clone Stage 3/4, and `chunk_len`-bounded Arrow builder capacities. Cut `syn_wide_500` from `36,717` (`1.51×`) to **`11,293` (`0.47×` `0b`)** `1T` allocs, `4T` peak live heap from `46.82 MB` to **`5.05 MB (0.11×)`**, `4T VmHWM` by **`-62.4%`**, and `1T Ir` to **`-46.0%` vs `0b` (`-54.1%` vs `0a`)**.
3. **Fresh Disjoint Held-Out Evaluation (`p2_heldout`, 8 unseen workloads):**
   - All 7 fast-path `p2_ho_*` workloads passed `G_P2_3` and `G_P2_4` cleanly (`-54.7%..-63.9%` `1T Ir` vs `0a`, `-45.1%..-54.4%` vs `0b`, `0.01×–0.48×` `1T` allocs, `0.14×–1.02×` `4T` live heap, `-18.2%..-67.6%` `4T VmHWM`, indicative VM wall `-42.6%..-55.1%` `1T` / `-39.6%..-60.8%` `4T` vs `0b`).
   - `p2_ho_giant_mixed_union_16` hit `+0.0% Ir` vs `0a`, `-28.4% 4T` wall vs `0a`, `1.00×` `0a` `VmHWM` (`60.2` vs `60.1 MB`), and `1.00×` `0b` `4T` live heap (`18.57 MB`, both via `StreamPlan`), with the `1.36×` vs `0a` (`13.63 MB` via `ArrowPlan` Tape) `StreamPlan`-vs-Tape heap tradeoff disclosed transparently in [`PHASE2-EVALUATION.md`](PHASE2-EVALUATION.md).
4. **Phase 2 Independent Read-Only Audit (`CP8` `7d562f9` + `CP8b` `a0a1c39`):**
   - Round 1 caught `P2-B1` (`strip_empty_required` generalized `anyOf` collapsing), `P2-B2` (`DynNode::extract_schema` `obj_count == 0` -> `Empty`/`NullOnly` + hybrid merge guard), and `P2-B3` (`has_map_candidate_node` for `map_threshold == 0` / `no_root_map == false`).
   - Round 2 caught `P2-R2-B1` (`type_branch_count >= 1` so a single stripped `{"type":"object"}` branch moves to the end of `anyOf` matching `SchemaNode::to_dag`).
   - Round 3 on **`a0a1c39`** returned **`PASS` (`0` blocking findings)**, with `26/26 × 6 orgs` at `1T` and `4T` verified exact, `7/7` parity suites + `124/124` unit tests + clippy `-D warnings` passing across all CI feature matrices.
5. **Handoff & Registration (`CP9`):**
   - Full evaluation: [`PHASE2-EVALUATION.md`](PHASE2-EVALUATION.md)
   - Integration handoff: [`INTEGRATION-HANDOFF.md`](INTEGRATION-HANDOFF.md)
   - Physical qualification registration packet (registered, not dispatched): [`PHYSICAL-QUALIFICATION-REGISTRATION.md`](PHYSICAL-QUALIFICATION-REGISTRATION.md)
6. **Pre-Dispatch Qualification Harness Repair & Off-i9 Smoke Verification (`CP10`):**
   - Repaired `PHYSICAL-QUALIFICATION-REGISTRATION.md` CLI mismatches against `run_bench.py`, generalized `run_bench.py` to Williams-balanced `1T/2T/4T/8T` `verify`, `alloc`, `wall+VmHWM`, `1T` Callgrind (`--bench-cg`), and balanced hybrid-Intel-aware `perf stat -x ,` PMU sweeps across all 20 primary + 3 unfeatured workloads, and added fail-closed completeness/gate verifier [`check_phys_qual.py`](check_phys_qual.py).
   - Verified end-to-end on the off-i9 KVM VM (`104/104` `26×4T` verify, `0` completeness errors, `0` deterministic failures, `19/19` fail-closed mutations rejected, hybrid Intel i9 PMU aggregation verified) and independently audited with zero changes to audited candidate `a0a1c39:genson-core`, `Cargo.lock`, frozen gates, or prior receipts. No physical dispatch or default change performed.

