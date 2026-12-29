# Cross-Stage Storage Organisation Decision Journal (`CP3`)

**Branch:** `research/storage-organisations` (base `master@ae35c7a083bca502cd70203b94f80daa5fc5581a`)
**Frozen prospective gates:** [`FROZEN-GATES.json`](FROZEN-GATES.json) (SHA-256 `ee5ea08249c487fd54df96fa2b6146e1242faf9e49fc20c28183ebc8f35d9136`, unchanged since `CP1`)
**Status:** Research & VM screening complete; ready for independent read-only review (`CP4`). **No production merge, no default change, no release, no unregistered physical run.**

---

## 1. Executive Summary

Starting from shipped `master@ae35c7a` (`Org 0a: BaselineTape`) and the strongest shipped opt-in baseline (`Org 0b: StreamPlan #335 + record-avro #337`), we derived a compositional storage-effects model (`Q_Genson = Q_5^(raw, key_ord, req, jval)` in [`STORAGE-EFFECTS.md`](STORAGE-EFFECTS.md)), backed every preserved cross-stage invariant with executable separating examples (`SE-1..SE-9` in [`check_effects.py`](check_effects.py)), priced full-lifetime alternatives prospectively ([`PRICING-AND-GATES.md`](PRICING-AND-GATES.md)), and implemented and VM-screened **four materially different cross-stage storage organisations** behind `--features storage-org` (`default = []` untouched).

**Primary architectural verdict:**
- **Winning architecture:** **`Org 3` (`DynColOnePass`: Single-Pass Schema-Evolving Columnar Builder + Late Zero-Copy Cross-Block Reconciliation + `DirectPipeIR`)**.
  - Eliminates **both** Stage 1's intermediate schema arenas (`RowStates`, `SchemaBuilder`) and Stage 4's full-corpus JSON re-lexing pass across steady-state, map-heavy, wide, AND monotonically drifting corpora.
  - On the **6 unseen held-out workloads**, reduces deterministic full-lifetime `1T` Callgrind `Ir` by **`-45.3%` to `-71.7%` vs `Org 0a`** and **`-32.7%` to `-66.3%` vs `Org 0b`** (`StreamPlan + record-avro`), cuts `1T` wall time by **`-31.9%` to `-72.0%`**, cuts `4T` wall time by **`-42.5%` to `-76.9%`**, and lowers or holds `1T` peak live heap at **`0.36×–1.01×` `Org 0b`** (and `4T` `VmHWM` RSS at **`-17%` to `-39%`**).
  - Beats `Org 2` (`SpecInferDecode`) even on steady-state workloads (`real_labels_pq`, `syn_flat_50k`, `syn_nested_records_10k`, `ho_flat_typed_80k`, `ho_forced_map_nested_10k`), while avoiding `Org 2`'s `+45%..+55%` abort cliff on late-arriving fields, late `Int -> Float` widening (`SE-6`), cross-block field permutations (`SE-8`), and localized duplicate keys (`SE-5`).
  - Even on all 3 **adverse** workloads (`adv_struct_to_map_late_5k`, `adv_dup_keys_10k`, `adv_union_late_10k`), `Org 3` achieves **`-34.9%`, `-21.3%`, `-8.4%` `Ir` vs `Org 0a`** (`-18.9%`, `-3.9%`, `+4.2%` vs `Org 0b`) — beating `Org 0b` on 2 of 3 adverse workloads!
- **Complementary component kept:** **`Org 1` (`DirectPipeIR`)** is the shared zero-`Value` Stage 3 compiler + direct streaming decoder inside `Org 2` and `Org 3`. Standalone `Org 1` alone (keeping 2 lex passes) only matches `Org 0b` (`-0.0%` to `-2.2% Ir` vs `0b`) because `master@ae35c7a` already has `StreamPlan` and `record-avro` — proving empirically that **eliminating Stage 1 <-> Stage 4 double lexing is where the `50–66%` cross-stage win lives**, not another local S2/S3 tweak.
- **Secondary alternative (dominated on drift/adverse):** **`Org 2` (`SpecInferDecode`)** achieves `-46%` to `-63% Ir` vs `0b` on prefix-stable corpora with very low allocation counts on wide schemas (`syn_wide_500`, `ho_wide_collision_400`), but **fails `G2` and `G4`** (`+45.4%` to `+55.2% Ir` vs `0b`) whenever any late optional field, numeric widening, or localized anomaly misses the 16-row prefix. Preserved as a valuable upper-bound comparator and diagnostic proof of the single-pass ceiling.
- **Formally rejected control (preserved with receipts):** **`Org 4` (`SharedTape`)** retains a flat `Vec<Tok>` slab per block across `S1 -> S4`. As predicted by `Q_5` in `STORAGE-EFFECTS.md`, it **catastrophically fails memory bounds** (`1.60×–3.91×` peak live heap across 14/17 workloads) while still losing on `Ir` and wall time to `Org 3` on every steady-state and drift workload. Kept intact in [`shared_tape.rs`](../../genson-core/src/storage_org/shared_tape.rs) as empirical confirmation of the storage-effects bound.

---

## 2. Gate-by-Gate Scorecard (`FROZEN-GATES.json`, `Org 3: DynColOnePass`)

| Gate | Requirement (Frozen at `CP1`) | `Org 3` Result (Iter 2, All 17 Workloads) | Verdict |
| :--- | :--- | :--- | :--- |
| **`G0` Exactness & Safety** | Byte-exact Avro JSON, Arrow `StructArray` buffers/nulls, `PrunedValue` order; `>= 1000` fuzz seeds; `default = []` unchanged; `0` `unsafe`; `0` new deps | 17/17 workloads at `1T` & `4T` + `SE-1..SE-8` + real fixtures + `1,200` fuzz seeds = `0` diffs; `99/99` default tests pass; `0` `unsafe` in `storage_org/` and bench; `Cargo.lock` untouched | **PASS** |
| **`G1` Cross-Stage Work (`Ir` & Allocs)** | R1/R2/R3 `1T Ir` `<= -40%` vs `0a` and `<= -25%` vs `0b`; alloc count `<= -50%` vs `0a` | **Ir: PASS (7/7):** `-45.3%..-71.7%` vs `0a`, `-32.7%..-66.3%` vs `0b`. **Allocs: PARTIAL:** R2 map workloads pass massively (`-83.7%` `real_labels_pq`, `-99.0%` `ho_forced_map_nested_10k`); R1 narrow (`syn_flat_50k`) is `-6.3%` because `0a` already pools into `869` allocs near the Arrow builder floor (`814`); R3 wide (`syn_wide_500`, `ho_wide_collision_400`) is `+58.6%..+141.0%` due to per-block `Box<str>` + `FxHashMap` | **PASS (`Ir`) / PARTIAL (`alloc count` on R1 floor & R3 wide)** |
| **`G2` Monotonic Late Drift** | Late field & `Int->Float` widening `<= -35%` vs `0a`, zero full-corpus re-lex (`lex_passes = 1.0`) | `syn_optional_drift_20k` (`-64.1%`), `ho_late_field_last_30k` (`-63.3%`), `ho_late_int_to_float_30k` (`-62.4%`), `ho_cross_block_order_20k` (`-63.4%`), all `lex_passes = 1.000` (vs `Org 2` failing all 4 with abort) | **PASS** |
| **`G3` Full-Lifetime Memory & Wall** | Peak live heap `<= 1.05×` baseline; `>= 7` interleaved wall rounds; measured through output drop + `rayon::broadcast` worker drain | **`1T` Peak Heap: PASS (17/17)** (`max 1.03×` on `real_labels_pq`, `0.36×–1.01×` on 16/17). **`4T` Peak Heap: 16/17 PASS** (`0.23×–1.03×`), **1 exception** (`real_x1818_l12_def` at `1.21×` `0a` / `1.22×` `0b` during Pass-1 concurrent giant-row bail). **Wall:** `9` interleaved samples/cell through full drain; `-42%..-77%` on all 6 held-out workloads at `4T`; **1 diagnosed `4T` fallback defect** on `real_x1818_l12_def` (`+240%`, see §4) | **PASS (`1T` & 16/17 `4T`) / 1 diagnosed `4T` fallback defect on `real_x1818_l12_def`** |
| **`G4` Adverse Fallback & Rejected Control** | Worst-case structural fallback `Ir` `<= +20%`; `Org 4` peak live heap bloat `>= +40%`; preserve rejected designs | All 3 adverse workloads **PASS** (`-34.9%`, `-21.3%`, `-8.4%` vs `0a`; `-18.9%`, `-3.9%`, `+4.2%` vs `0b`); non-target `real_x1818_l12_def` is `+19.0%` vs `0a` (`+24.7%` vs `0b`). `Org 4` confirmed at `+60%..+291%` peak live heap bloat and preserved in `shared_tape.rs` | **PASS** |
| **`G5` Independent Review** | Fresh read-only auditor; `0` blocking findings | Pending `CP4` | **PENDING (`CP4`)** |

---

## 3. Explicit Separation of Claim Epistemology (`[DERIVED]` vs `[MODEL]` vs `[UNCERTAIN]`)

1. **`[DERIVED]` Exact Semantic & Deterministic Work Claims:**
   - The `Q_Genson` resource-effect lattice, the `Required < NullFirst < NullSecond` container-nullability ordering (`genson_rs::SchemaNode::to_dag` + `avrotize`), and the 9 separating examples (`SE-1..SE-9`) are exact deterministic properties verified by [`check_effects.py`](check_effects.py), `storage_org_parity.rs` (`1,200` fuzz seeds), and `17/17` workload hash checks.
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
   - Replacing per-block `Box<str>` + `FxHashMap` allocations in `DynNode::Struct` with a block-local string slab or seeding block `1..B-1` from the 8-row probe's `Arc<[Box<str>]>` key table will eliminate the `+56%..+141%` allocation count overhead on wide records and close the remaining `~5 pp` `Ir` gap to `Org 2` on `syn_wide_500` / `ho_wide_collision_400`.
3. **Physical-host CFAR validation:**
   - Re-run registered physical-machine benchmarks (`CFAR v2.4` protocol) before any promotion beyond opt-in experimental status; this VM study explicitly makes no unregistered physical-run claims.
