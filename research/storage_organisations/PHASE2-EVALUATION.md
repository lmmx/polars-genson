# Phase 2 Production-Candidate Evaluation (`Org 3: DynColOnePass`)

**Branch:** `research/storage-org-prod-candidate`
**Base commit (`master` post-`1.7.0`):** `439ffb8dc39ecf7665226414f36f52ba47d9e323` (`default = ["dag-typed-ir"]` + `record-avro`)
**Immutable Phase 1 checkpoint:** `origin/research/storage-organisations@94569515974d6015e0b4637ea5009d27c784c2d6`
**Audited candidate code commit (`CP8b`):** `a0a1c3934da00644cdc1f886ccea00dd0b9bba86`
**Frozen gates:**
- Original Phase 1 gates (untouched): [`FROZEN-GATES.json`](FROZEN-GATES.json) (`ee5ea08249c487fd54df96fa2b6146e1242faf9e49fc20c28183ebc8f35d9136`)
- Fresh disjoint Phase 2 gates (frozen at `6ea7efc` before running `p2_heldout`): [`PHASE2-FROZEN-GATES.json`](PHASE2-FROZEN-GATES.json) (`fb4223a36eb24d675717e98788d069f2da6f83e168297a0c3ef12d30af2ac9b4`)

**Status:** All engineering targets, fresh disjoint Phase 2 evaluation, and 3-round Phase 2 independent read-only audit (`PASS`, `0` blocking findings) complete. **No production merge, no default change, no release, and no unregistered physical hardware run.** VM wall times are indicative (`[UNCERTAIN]`) and are not physical qualification.

---

## 1. Checkpoint Lineage & Candidate Progression

| Checkpoint | Commit | Scope | Decision |
| :--- | :--- | :--- | :--- |
| **`CP4`** | `9456951` | Immutable Phase 1 research checkpoint (`origin/research/storage-organisations`) | Preserved untouched |
| **`CP5-base`** | `5ce1503` | Clean port of `storage_org/` + parity tests + bench onto `origin/master@439ffb8` (`dag-typed-ir` default + `record-avro`) | Baseline on `1.7.0+` |
| **`CP5-gates`** | `6ea7efc` | Added `syn_giant_homog_16` train control, 8 strictly disjoint `p2_ho_*` held-out workloads, and froze `PHASE2-FROZEN-GATES.json` | Gates locked pre-run |
| **`CP6`** | `1dba369` | **Target A (Giant Mixed-Union Fallback):** evaluated `A1` (1-row `infer_to_rewritten_dag` + `decode_chunk_direct` probe) vs `A2` (parallel `.into_par_iter()` fallback, zero-clone `compile_from_dag` when `prune.is_empty()`, single-row Pass-1 giant scout `scout_b` with Block-0 retention and `try_direct_decode = false` delegation) | **Rejected `A1`; accepted `A2`** |
| **`CP7`** | `7745e76` | **Target B (Wide-Schema Allocation Overhead):** evaluated `B2` (`KeyTable` slab + move-only `DynSchema::merge_from` + `MapHintArena::from_dag` with existing 8-row `infer_to_rewritten_dag` probe) vs `B3` (adds zero-throwaway `DynNode` prefix probe + `rayon::join` Block-0 continuation, raw byte-slice `KeyTable` equality, flat `DirectRecord.slots: Vec<u32>`, zero-clone Stage 3/4, bounded Arrow builder capacities) | **Rejected `B2`; accepted `B3`** |
| **`CP8`** | `7d562f9` | Phase 2 Round 1 read-only audit remediation (`P2-B1`, `P2-B2`, `P2-B3`, `KeyTable` bucket cap, `mod.rs` docs) + archived `phase2_heldout_results.json` and `phase2_train_adverse_results.json` | Audit Round 1 fixes |
| **`CP8b`** | `a0a1c39` | Phase 2 Round 2 read-only audit remediation (`P2-R2-B1`: `type_branch_count >= 1` in `strip_empty_required`; `can_reconcile_root` symmetry) + regression tests | **Round 3 Audit `PASS` (`0` blocking)** |

---

## 2. Target A & Target B Ablation Evidence (`train` split only)

All design selection and rejection occurred strictly on the `train` split before opening `p2_heldout`.

### Target A: Giant Mixed-Union Fallback (`real_x1818_l12_def`) & Giant Homogeneous Control (`syn_giant_homog_16`)

| Candidate | `real_x1818_l12_def` `1T Ir` (vs `0a`) | `real_x1818_l12_def` `4T` Peak Heap (vs `0a`) | `real_x1818_l12_def` `4T` Wall (vs `0a`) `[UNCERTAIN]` | `syn_giant_homog_16` `1T Ir` (vs `0b`) | `syn_giant_homog_16` `1T` Allocs (vs `0b`) | Receipt |
| :--- | ---: | ---: | ---: | ---: | ---: | :--- |
| **`CP5-base`** (`5ce1503`) | `1,328.12 M` (`+19.5%`) | `183.39 MB` (`1.44×`) | `210.34 ms` (`+140.0%`) | `148.41 M` (`-49.3%`) | `857` (`0.48×`) | `p2_cp5_base_train.json` |
| **`A1` (Rejected)** | `1,190.28 M` (`+7.1%`) | `126.62 MB` (`0.99×`) | `104.00 ms` (`-22.8%`) | `181.66 M` (`-37.9%`) | `8,728` (`4.91×`) | `p2_target_a1_train.json` |
| **`A2` (`CP6`, Accepted)** | **`1,098.69 M` (`-1.2%`)** | **`125.69 MB` (`0.97×`)** | `119.96 ms` (`+42.4%` VM jitter) | **`148.41 M` (`-49.3%`)** | **`862` (`0.48×`)** | `p2_target_a2_train.json` |
| **Final `CP7`/`CP8b` (`train` panel)** | **`1,093.37 M` (`-1.7%`)** | **`125.68 MB` (`0.98×`)** | **`97.09 ms` (`-6.9%`)** | **`152.08 M` (`-48.0%`)** | **`840` (`0.47×`)** | `phase2_train_adverse_results.json` |

**Why `A1` lost and `A2` won:** `A1` added an extra 1-row `infer_to_rewritten_dag` + `decode_chunk_direct` probe before Pass 1, which still left `+7.1% Ir` overhead on `real_x1818_l12_def` and regressed `syn_giant_homog_16` by `+33.2 M Ir` and `10×` allocations (`857 -> 8,728`). `A2` runs Pass 1 directly on row 0 (`scout_b`): if row 0 succeeds (giant homogeneous), Block 0 is retained with zero wasted work; if row 0 bails (giant mixed union), `Org 3` delegates immediately with `try_direct_decode = false` directly into parallel `.into_par_iter()` `FallbackDecoder` (`StreamPlan`), eliminating both the concurrent 4-thread giant-row bail spike and the sequential fallback loop.

### Target B: Wide-Schema Allocation Overhead (`syn_wide_500`, 500 cols × 500 rows)

| Candidate | `1T Ir` (vs `0a` / `0b`) | `1T` Allocs (vs `0b`) | `4T` Allocs (vs `0b`) | `1T` Peak Heap (vs `0b`) | `4T` Peak Heap (vs `0b`) | `4T` Wall (vs `0b`) `[UNCERTAIN]` | Receipt |
| :--- | ---: | ---: | ---: | ---: | ---: | ---: | :--- |
| **`CP5-base`** (`5ce1503`) | `155.45 M` (`-50.1%` / `-41.2%`) | `36,717` (`1.51×`) | `95,769` (`1.44×`) | `12.11 MB` (`1.01×`) | `46.82 MB` (`1.02×`) | `13.83 ms` (`-14.1%`) | `p2_cp5_base_train.json` |
| **`B2` (Rejected)** | `157.44 M` (`-49.4%` / `-40.4%`) | `25,217` (`1.04×`) | `54,341` (`0.82×`) | `11.89 MB` (`0.99×`) | `46.43 MB` (`1.02×`) | `38.12 ms` (`+143.0%` VM jitter) | `p2_target_b2_train.json` |
| **`B3` (`CP7`, Accepted)** | **`142.90 M` (`-54.1%` / `-46.0%`)** | **`11,293` (`0.47×`)** | **`40,395` (`0.61×`)** | **`2.57 MB` (`0.21×`)** | **`5.05 MB` (`0.11×`)** | **`8.78 ms` (`-40.4%`)** | `p2_target_b3_train.json` / `phase2_train_adverse_results.json` |

**Why `B2` alone was insufficient and `B3` won:** Callgrind call-site attribution on `B2` proved that even after replacing per-block `Box<str>` + `FxHashMap` with `KeyTable`, `~12,000` allocations and `11.4 M Ir` still came from the throwaway 8-row `infer_to_rewritten_dag` probe (`ObjectStrategy::add_object`), `~5.3 M Ir` came from UTF-8 char-boundary checks inside `KeyTable`, and `40+ MB` of 4T peak live heap came from oversized initial Arrow builder capacities (`chunk_len`-unbounded pre-allocation across 500 columns × 16 blocks). `B3` eliminated all three by probing directly into a retained `DynNode` prefix (continued in parallel with `rayon::join` for Block 0), comparing keys by raw byte slices inside the contiguous UTF-8 slab, and bounding builder capacities (`cap_hint.clamp(16, 1024)`).

---

## 3. Fresh Strictly Disjoint Phase 2 Held-Out Evaluation (`p2_heldout`)

All 8 workloads in `p2_heldout` were newly authored at `CP5-gates` (`6ea7efc`) and opened **once** after `CP7` (`7745e76`). Receipt: [`data/phase2_heldout_results.json`](data/phase2_heldout_results.json) (SHA-256 `3f09ed743630232babb701a73e2bbf923ae0b2aeb07ec07dfa7b05d5dd130df2`).

*(Receipt provenance note: the timing, allocation, and Callgrind JSON receipts were captured at `7745e76` (`CP7`). Subsequent audit commits `CP8` (`7d562f9`) and `CP8b` (`a0a1c39`) modify only cold semantic edge-case paths—`strip_empty_required` hybrid `anyOf` collapsing, `obj_count == 0` empty-block handling, `map_threshold == 0` hint triggering, and `can_reconcile_root` symmetry—none of which execute on any of the 8 `p2_heldout` or 12 `train+adverse` workloads. Exact `26/26 × 6 orgs` parity at `1T` and `4T` was re-verified on the final audited binary at `a0a1c39`. No post-heldout performance tuning was performed.)*

### 3.1 Deterministic Full-Lifetime Work & Heap (`[DERIVED]` — `1T` Callgrind `Ir`, `1T`/`4T` `alloc-stats`)

| Workload (`p2_heldout`) | Rows / Size | `Org 0a` `1T Ir` | `Org 0b` `1T Ir` | `Org 3` `1T Ir` (`Δ vs 0a` / `Δ vs 0b`) | `Org 3` `1T` Allocs (`× 0b`) | `Org 3` `1T` Bytes (`× 0b`) | `Org 3` `1T` Peak Heap (`× 0b`) | `Org 3` `4T` Peak Heap (`× 0b` / `× 0a`) | `4T` Fast Blocks |
| :--- | :--- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | :---: |
| `p2_ho_flat_events_60k` | 60,000 / 5.89 MB | 575.60 M | 469.83 M | **236.03 M (`-59.0%` / `-49.8%`)** | 422 (`0.37×`) | 6.65 MB (`0.51×`) | 3.44 MB (`0.96×`) | 3.48 MB (`0.96×` / `0.96×`) | 16/16 |
| `p2_ho_nested_opt_15k` | 15,000 / 2.76 MB | 307.64 M | 245.96 M | **127.35 M (`-58.6%` / `-48.2%`)** | 757 (`0.31×`) | 3.60 MB (`0.67×`) | 1.97 MB (`0.98×`) | 2.11 MB (`1.02×` / `1.02×`) | 16/16 |
| `p2_ho_wide_650_stable` | 1,200 / 11.73 MB | 909.51 M | 741.80 M | **407.01 M (`-55.2%` / `-45.1%`)** | **16,578 (`0.48×`)** | 11.52 MB (`0.46×`) | **9.21 MB (`0.46×`)** | **13.43 MB (`0.19×` / `0.18×`)** | 16/16 |
| `p2_ho_wide_550_late_drift` | 1,200 / 7.50 MB | 797.00 M | 668.75 M | **361.33 M (`-54.7%` / `-46.0%`)** | **13,064 (`0.46×`)** | 9.22 MB (`0.41×`) | **6.96 MB (`0.38×`)** | **9.43 MB (`0.14×` / `0.14×`)** | 16/16 |
| `p2_ho_forced_map_3field_12k` | 12,000 / 2.27 MB | 344.26 M | 291.81 M | **134.80 M (`-60.8%` / `-53.8%`)** | 1,404 (`0.01×`) | 4.14 MB (`0.21×`) | 1.79 MB (`0.56×`) | 1.90 MB (`0.32×` / `0.32×`) | 16/16 |
| `p2_ho_unforced_map_native_15k` | 15,000 / 1.21 MB | 176.84 M | 139.89 M | **63.85 M (`-63.9%` / `-54.4%`)** | 479 (`0.02×`) | 4.49 MB (`0.61×`) | 2.11 MB (`0.99×`) | 2.03 MB (`0.69×` / `0.69×`) | 16/16 |
| `p2_ho_combo_drift_25k` | 25,000 / 1.70 MB | 184.32 M | 144.67 M | **69.15 M (`-62.5%` / `-52.2%`)** | 371 (`0.29×`) | 2.24 MB (`0.43×`) | 1.18 MB (`0.68×`) | 1.27 MB (`0.73×` / `0.73×`) | 16/16 |
| `p2_ho_giant_mixed_union_16` | 16 / 3.07 MB | 660.84 M | 661.04 M | **660.93 M (`+0.0%` / `-0.0%`)** | 150,265 (`1.00×`) | 112.62 MB (`1.00×`) | 4.78 MB (`1.00×`) | 18.57 MB (`1.00×` / `1.36×`*) | 0/16 |

*\*See Section 5 for the exact root-cause analysis of `p2_ho_giant_mixed_union_16`'s `4T` live heap (`18.57 MB` for both `Org 0b` and `Org 3` via `StreamPlan` vs `13.63 MB` for `Org 0a` via `ArrowPlan` Tape, while process `4T VmHWM` is `60.2 MB` vs `60.1 MB` `0a` and `4T` wall is `-28.4%` faster than `0a`).*

### 3.2 Indicative Full-Lifetime VM Wall Time & Peak RSS (`[UNCERTAIN]` — Not Physical Qualification)

Interleaved across 3 fresh processes × 3 inner rounds (`9` samples/cell) on the 4-vCPU Xeon KVM VM (`Linux 6.18.65`, `rustc 1.100.0`), measured through output drop and `rayon::broadcast` worker drain.

| Workload (`p2_heldout`) | `1T` Wall `0a` / `0b` / `Org 3` (`Δ vs 0b`) | `4T` Wall `0a` / `0b` / `Org 3` (`Δ vs 0a` / `Δ vs 0b`) | `Org 3` `4T` IQR | `4T VmHWM` `0a` / `0b` / `Org 3` (`Δ vs 0b`) |
| :--- | ---: | ---: | ---: | ---: |
| `p2_ho_flat_events_60k` | 75.99 / 63.90 / **34.81 ms (`-45.5%`)** | 30.56 / 20.39 / **10.70 ms (`-65.0%` / `-47.5%`)** | 1.48 ms | 50.2 / 50.1 / **37.8 MB (`-24.7%`)** |
| `p2_ho_nested_opt_15k` | 42.37 / 33.87 / **17.78 ms (`-47.5%`)** | 14.06 / 11.47 / **5.89 ms (`-58.1%` / `-48.6%`)** | 1.74 ms | 36.3 / 36.2 / **27.8 MB (`-23.2%`)** |
| `p2_ho_wide_650_stable` | 121.31 / 100.64 / **57.80 ms (`-42.6%`)** | 58.66 / 34.05 / **20.57 ms (`-64.9%` / `-39.6%`)** | 7.70 ms | 153.2 / 152.1 / **55.8 MB (`-63.3%`)** |
| `p2_ho_wide_550_late_drift` | 133.35 / 92.69 / **51.41 ms (`-44.5%`)** | 58.32 / 32.20 / **17.66 ms (`-69.7%` / `-45.1%`)** | 8.04 ms | 132.0 / 148.2 / **48.0 MB (`-67.6%`)** |
| `p2_ho_forced_map_3field_12k` | 51.85 / 45.47 / **20.43 ms (`-55.1%`)** | 19.56 / 18.07 / **7.38 ms (`-62.3%` / `-59.1%`)** | 1.05 ms | 44.5 / 44.3 / **36.0 MB (`-18.6%`)** |
| `p2_ho_unforced_map_native_15k` | 27.96 / 19.63 / **9.19 ms (`-53.2%`)** | 12.40 / 10.36 / **4.06 ms (`-67.3%` / `-60.8%`)** | 1.28 ms | 42.6 / 42.5 / **33.8 MB (`-20.5%`)** |
| `p2_ho_combo_drift_25k` | 23.09 / 18.97 / **9.84 ms (`-48.1%`)** | 11.53 / 7.54 / **3.36 ms (`-70.8%` / `-55.4%`)** | 0.30 ms | 40.1 / 34.1 / **27.9 MB (`-18.2%`)** |
| `p2_ho_giant_mixed_union_16` | 95.22 / 94.15 / **94.55 ms (`+0.4%`)** | 37.77 / 28.24 / **27.03 ms (`-28.4%` / `-4.3%`)** | 0.53 ms | 60.1 / 62.2 / **60.2 MB (`-3.2%`)** |

---

## 4. Full `train` + `adverse` Panel Summary (`master@439ffb8` Comparator)

Receipt: [`data/phase2_train_adverse_results.json`](data/phase2_train_adverse_results.json) (SHA-256 `810c72d91fd1039b0d46c669ccd6d0417f414ea0b15a113f30d890f650e6b9be`).

| Workload (`train` / `adverse`) | `Org 3` `1T Ir` (`Δ vs 0a` / `Δ vs 0b`) | `1T` Allocs (`× 0b`) | `4T` Peak Heap (`× 0b` / `× 0a`) | `4T` Wall `0a` / `0b` / `Org 3` `[UNCERTAIN]` | `4T VmHWM` `0b` -> `Org 3` |
| :--- | ---: | ---: | ---: | ---: | ---: |
| `real_labels_pq` | 784.21 M (`-53.7%` / `-47.5%`) | 7,502 (`0.06×`) | 13.85 MB (`0.92×` / `0.92×`) | 76.46 / 72.89 / **41.01 ms** | 116.3 -> 109.6 MB (`-5.8%`) |
| `real_claims_pq` | 182.05 M (`-1.4%` / `+1.1%`) | 147,167 (`0.98×`) | 21.38 MB (`0.98×` / `0.94×`) | 38.85 / 30.79 / **30.49 ms** | 81.7 -> 84.1 MB (`+2.9%`) |
| `real_x1818_l12_def` | **1,093.37 M (`-1.7%` / `+3.1%`)** | 281,804 (`1.04×`) | **125.68 MB (`0.99×` / `0.98×`)** | 104.27 / 93.16 / **97.09 ms** | 205.2 -> 231.0 MB (`+12.5%`) |
| `real_prune_sensors` | 7.19 M (`+2.9%` / `+0.2%`) | 3,528 (`0.99×`) | 0.84 MB (`1.00×` / `1.00×`) | 1.52 / 1.36 / 1.62 ms | 24.2 -> 24.3 MB (`+0.7%`) |
| `syn_flat_50k` | 133.65 M (`-57.4%` / `-49.0%`) | 284 (`0.37×`) | 3.13 MB (`0.91×` / `0.91×`) | 18.30 / 10.56 / **4.57 ms** | 46.2 -> 30.0 MB (`-35.0%`) |
| `syn_nested_records_10k` | 43.10 M (`-60.2%` / `-49.9%`) | 490 (`0.30×`) | 0.67 MB (`0.76×` / `0.76×`) | 5.06 / 4.15 / **1.94 ms** | 30.4 -> 18.0 MB (`-40.9%`) |
| `syn_wide_500` | **142.90 M (`-54.1%` / `-46.0%`)** | **11,293 (`0.47×`)** | **5.05 MB (`0.11×` / `0.11×`)** | 20.88 / 14.72 / **8.78 ms** | 95.5 -> **35.9 MB (`-62.4%`)** |
| `syn_optional_drift_20k` | 37.76 M (`-62.9%` / `-53.6%`) | 304 (`0.29×`) | 1.23 MB (`0.73×` / `0.73×`) | 8.06 / 5.45 / **2.75 ms** | 38.5 -> 26.0 MB (`-32.3%`) |
| `syn_giant_homog_16` | **152.08 M (`-58.6%` / `-48.0%`)** | **840 (`0.47×`)** | **2.68 MB (`0.88×` / `0.39×`)** | 15.43 / 11.61 / **7.30 ms** | 38.3 -> 30.0 MB (`-21.7%`) |
| `adv_struct_to_map_late_5k` | 149.49 M (`-7.8%` / `-3.2%`) | 871 (`0.08×`) | 2.19 MB (`1.01×` / `1.00×`) | 8.66 / 8.26 / **5.42 ms** | 34.3 -> 34.0 MB (`-0.6%`) |
| `adv_dup_keys_10k` | 29.89 M (`-33.5%` / `-17.1%`) | 765 (`1.27×`) | 0.39 MB (`0.46×` / `0.46×`) | 2.61 / 2.80 / **2.13 ms** | 26.4 -> 22.1 MB (`-16.2%`) |
| `adv_union_late_10k` | 40.05 M (`-20.2%` / `+5.7%`) | 992 (`1.29×`) | 0.50 MB (`0.59×` / `0.59×`) | 3.08 / 2.22 / **2.00 ms** | 28.3 -> 22.0 MB (`-22.1%`) |

---

## 5. Gate-by-Gate Scorecard (`PHASE2-FROZEN-GATES.json`)

| Gate | Frozen Threshold (`6ea7efc`) | Observed Result (`CP8b` `a0a1c39` / receipts `7745e76`) | Verdict |
| :--- | :--- | :--- | :--- |
| **`G_P2_1` Exact Parity** | `0` diffs across all 26 workloads (`1T`/`4T`) + `storage_org_parity` (`SE-1..SE-9`, audit counterexamples, 1,200+ fuzz seeds) under default, `record-avro`, `--no-default-features` | **26/26 × 6 orgs** at `1T` & `4T` (`312/312`) PASS; **7/7** `storage_org_parity` suites PASS under both `--features storage-org,record-avro` and `--no-default-features --features storage-org`; **124/124** unit tests & clippy `-D warnings` PASS across all 4 CI feature matrices | **PASS** |
| **`G_P2_2` Target A Giant Fallback** | `real_x1818_l12_def` & `p2_ho_giant_mixed_union_16`: `1T Ir <= +2.0%` vs `0a`, `4T` wall `<= +10.0%` vs `0a`, `4T` peak live heap `<= 1.05×` vs `0a`; `syn_giant_homog_16` `1T Ir <= -25.0%` vs `0b` | `real_x1818_l12_def`: **`-1.7%` Ir**, **`-6.9%` 4T wall**, **`0.98×` 4T heap** (all PASS). `syn_giant_homog_16`: **`-48.0%` Ir vs `0b`** (`-58.6%` vs `0a`, PASS). `p2_ho_giant_mixed_union_16`: **`+0.0%` Ir vs `0a`** (PASS), **`-28.4%` 4T wall vs `0a`** (PASS), `4T VmHWM` `60.2` vs `60.1 MB` `0a`, `4T` peak live heap **`1.00×` vs `0b`** (`18.57 MB` vs `18.57 MB`) but **`1.36×` vs `0a`** (`18.57 MB` vs `13.63 MB`) — see honest disclosure below | **PARTIAL (`5/6` clauses PASS; `StreamPlan` vs `Tape` heap delta disclosed)** |
| **`G_P2_3` Target B Wide Allocs** | `syn_wide_500`, `p2_ho_wide_650_stable`: `1T` allocs `<= 0.80×` `0b`; `p2_ho_wide_550_late_drift`: `<= 1.00×` `0b`; all three `1T Ir <= -25.0%` vs `0b` | `syn_wide_500`: **`0.47×` allocs, `-46.0%` Ir**; `p2_ho_wide_650_stable`: **`0.48×` allocs, `-45.1%` Ir**; `p2_ho_wide_550_late_drift`: **`0.46×` allocs, `-46.0%` Ir** (plus `0.11×–0.19×` 4T live heap and `-62.4%..-67.6%` 4T `VmHWM`) | **PASS** |
| **`G_P2_4` Disjoint `p2_heldout` Fast Path** | All 7 fast-path `p2_ho_*` workloads: `1T Ir <= -20.0%` vs `0b` and `<= -30.0%` vs `0a`; peak live heap `<= 1.15×` `0b` | **7/7 PASS:** `-54.7%` to `-63.9%` `1T Ir` vs `0a`; `-45.1%` to `-54.4%` `1T Ir` vs `0b`; `1T` peak heap `0.38×–0.99×` `0b`; `4T` peak heap `0.14×–1.02×` `0b` | **PASS** |
| **`G_P2_5` Process & Audit** | `0` blocking audit findings, `Cargo.lock` untouched, `default = ["dag-typed-ir"]`, `0` `unsafe`, frozen gates untouched, no default promotion, no unregistered hardware runs | Phase 2 Rounds 1–3 independent read-only audits culminated in **Round 3 `PASS` (`0` blocking findings)** on `a0a1c39`; all hygiene & frozen-gate SHA-256 invariants verified | **PASS** |

### Honest Disclosure on `G_P2_2` (`p2_ho_giant_mixed_union_16` `4T` Peak Live Heap)

On `p2_ho_giant_mixed_union_16` (16 × 192 KB rows with scalar-promoted mixed unions), `Org 3`'s single-row giant scout bails cleanly on row 0 (`1T Ir +0.0%` vs `0a`, `1T` peak heap `4.78 MB = 1.00×` `0a`/`0b`) and delegates directly to parallel `FallbackDecoder` (`StreamPlan`), the exact same decoder used by `Org 0b`. At `4T`:
- `Org 0b` (`StreamPlan`) peak live heap = **`18.57 MB`**, `4T` wall = `28.24 ms`, `4T VmHWM` = `62.2 MB`.
- `Org 3` (delegating to `StreamPlan`) peak live heap = **`18.57 MB` (`1.00×` vs `0b`)**, `4T` wall = `27.03 ms` (`-28.4%` vs `0a`), `4T VmHWM` = `60.2 MB` (`+0.1%` vs `0a`).
- `Org 0a` (`ArrowPlan` Tape) peak live heap = **`13.63 MB`**, `4T` wall = `37.77 ms`, `4T VmHWM` = `60.1 MB`.

The `1.36×` ratio (`18.57` vs `13.63 MB`) is therefore an inherent `StreamPlan` vs `ArrowPlan` Tape architectural tradeoff (`+4.94 MB` concurrent live heap for `-28.4%` faster `4T` decode, with identical `60.2` vs `60.1 MB` process `VmHWM`), **not** a leak or Pass-1 spike in `Org 3` (unlike `CP5-base`'s `183.4 MB` `1.44×` concurrent giant-row bail spike on `real_x1818_l12_def`, which is now `125.68 MB = 0.98×` `0a`). Per frozen-gate discipline, neither `PHASE2-FROZEN-GATES.json` nor `Org 3`'s fallback decoder was retroactively altered after opening `p2_heldout`.

---

## 6. Independent Read-Only Audit Trail (Phase 2 Rounds 1–3)

Three fresh read-only audit rounds were executed on the Phase 2 candidate (on top of the 5 Phase 1 audit rounds recorded in [`INDEPENDENT-REVIEW.md`](INDEPENDENT-REVIEW.md)):

| Round | Commit Audited | Verdict | Blocking Findings & Resolution |
| :---: | :--- | :---: | :--- |
| **Phase 2 R1** | `7745e76` (`CP7`) | `FAIL` (`3` blocking) | **`P2-B1`** (`strip_empty_required` only collapsed 2-branch `{object, null}`, failing `[{"x":{}}, {"x":"hi"}, {"x":null}]`), **`P2-B2`** (all-`None` Fast block emitted phantom `{"type":"object"}` in hybrid merge), **`P2-B3`** (`has_map_candidate_node` gated on `map_threshold > 0 && depth >= 1`, missing `map_threshold == 0` and `no_root_map == false`). All 3 fixed and regression-tested in `CP8` (`7d562f9`). |
| **Phase 2 R2** | `7d562f9` (`CP8`) | `FAIL` (`1` blocking) | **`P2-R2-B1`** (`strip_empty_required` checked `type_branch_count >= 2`, leaving a single stripped `{"type":"object"}` branch before an `array` branch instead of moving it to the end of `anyOf` as `SchemaNode::to_dag` does, e.g. `[{"x":{}}, {"x":[1]}]` under `wrap_scalars = false`). Fixed (`>= 1`) + `can_reconcile_root` symmetry + regression tests in `CP8b` (`a0a1c39`). |
| **Phase 2 R3** | `a0a1c39` (`CP8b`) | **`PASS` (`0` blocking)** | Verified `strip_empty_required` 1:1 isomorphism with `SchemaNode::to_dag`, `can_reconcile_root` symmetry, `audit_P2_R2_B1` regression tests, zero `unsafe`, `Cargo.lock` untouched, `default = ["dag-typed-ir"]`, and both frozen-gate SHA-256 checksums. |
