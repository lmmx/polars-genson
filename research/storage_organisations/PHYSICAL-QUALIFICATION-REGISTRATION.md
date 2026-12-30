# Physical Qualification Registration Packet: `Org 3` (`DynColOnePass`)

**Registration status:** `REGISTERED — NOT YET DISPATCHED` (zero unregistered physical hardware runs have been dispatched; harness verified via off-i9 smoke test and fail-closed mutation suite).
**Target architecture:** `Org 3` (`DynColOnePass`) vs current shipped `master` (`Org 0a` default `dag-typed-ir` + `record-avro` + `ArrowPlan` Tape; `Org 0b` opt-in `StreamPlan` + `dag-typed-ir` + `record-avro`; plus unfeatured `dag-typed-ir` without `record-avro`).

---

## 1. Pinned Commits & Immutable Artifact Digests

| Artifact | Commit / Path | SHA-1 / SHA-256 Digest |
| :--- | :--- | :--- |
| **Shipped `master` base (post-`1.7.0`)** | `origin/master` | `439ffb8dc39ecf7665226414f36f52ba47d9e323` |
| **Phase 1 immutable checkpoint** | `origin/research/storage-organisations` | `94569515974d6015e0b4637ea5009d27c784c2d6` |
| **Audited Phase 2 candidate code (`CP8b`)** | `research/storage-org-prod-candidate` | `a0a1c3934da00644cdc1f886ccea00dd0b9bba86` |
| **Audited `genson-core/` tree SHA** | `a0a1c39:genson-core` | `9c206f44f73b0bbea91a9e86e7304d6d3eb37bda` |
| **`Cargo.lock` (untouched vs `master`)** | `Cargo.lock` | `ef44e8a12a97f8b79bec371300dff97424721899665aa426ad3853893033e283` |
| **Phase 1 frozen gates (untouched)** | `research/storage_organisations/FROZEN-GATES.json` | `ee5ea08249c487fd54df96fa2b6146e1242faf9e49fc20c28183ebc8f35d9136` |
| **Phase 2 frozen gates (untouched)** | `research/storage_organisations/PHASE2-FROZEN-GATES.json` | `fb4223a36eb24d675717e98788d069f2da6f83e168297a0c3ef12d30af2ac9b4` |
| **VM screening receipt (`p2_heldout`)** | `research/storage_organisations/data/phase2_heldout_results.json` | `3f09ed743630232babb701a73e2bbf923ae0b2aeb07ec07dfa7b05d5dd130df2` |
| **VM screening receipt (`train` + `adverse`)** | `research/storage_organisations/data/phase2_train_adverse_results.json` | `810c72d91fd1039b0d46c669ccd6d0417f414ea0b15a113f30d890f650e6b9be` |

---

## 2. Exact Build & Preflight Commands (Bare-Metal Host)

Checkout the clean `research/storage-org-prod-candidate` tip whose `genson-core/` tree is byte-identical to audited `a0a1c39` (`git rev-parse HEAD:genson-core == 9c206f44f73b0bbea91a9e86e7304d6d3eb37bda`):

```bash
set -euo pipefail

# 1. Verify frozen-gate integrity, Cargo.lock, and exact audited genson-core tree
sha256sum research/storage_organisations/FROZEN-GATES.json \
          research/storage_organisations/PHASE2-FROZEN-GATES.json \
          Cargo.lock
test "$(git rev-parse HEAD:genson-core)" = "9c206f44f73b0bbea91a9e86e7304d6d3eb37bda"
git diff --exit-code a0a1c3934da00644cdc1f886ccea00dd0b9bba86 -- genson-core/ Cargo.lock
test -z "$(git status --porcelain)"

mkdir -p /tmp/phys_bins /tmp/phys_out /tmp/phys_cg

# 2. Build primary (storage-org,record-avro) binaries: release, alloc-stats, and unstripped Callgrind
cargo build --release --locked -p genson-core --example storage_org_bench \
  --features storage-org,record-avro
cp target/release/examples/storage_org_bench /tmp/phys_bins/bench_rel

cargo build --release --locked -p genson-core --example storage_org_bench \
  --features storage-org,record-avro,alloc-stats
cp target/release/examples/storage_org_bench /tmp/phys_bins/bench_alloc

CARGO_PROFILE_RELEASE_STRIP=none CARGO_PROFILE_RELEASE_DEBUG=1 \
  cargo build --release --locked -p genson-core --example storage_org_bench \
  --features storage-org,record-avro
cp target/release/examples/storage_org_bench /tmp/phys_bins/bench_cg

# 3. Build secondary unfeatured comparator (storage-org only, NO record-avro) binaries
cargo build --release --locked -p genson-core --example storage_org_bench \
  --features storage-org
cp target/release/examples/storage_org_bench /tmp/phys_bins/unfeat_rel

cargo build --release --locked -p genson-core --example storage_org_bench \
  --features storage-org,alloc-stats
cp target/release/examples/storage_org_bench /tmp/phys_bins/unfeat_alloc

CARGO_PROFILE_RELEASE_STRIP=none CARGO_PROFILE_RELEASE_DEBUG=1 \
  cargo build --release --locked -p genson-core --example storage_org_bench \
  --features storage-org
cp target/release/examples/storage_org_bench /tmp/phys_bins/unfeat_cg

sha256sum /tmp/phys_bins/*
```

---

## 3. Registered Physical Replay Protocol

Run on an idle bare-metal host with CPU frequency governor pinned (`performance`), SMT/core topology recorded automatically in `meta`, and zero background load.

**Hybrid Intel Core i9 guidance:** On hybrid P-core / E-core CPUs (e.g., 12th–14th gen Core i9), pass `--taskset-cpus <p_core_cpus>` (e.g., `--taskset-cpus 0-15` for 8 physical P-cores / 16 threads, or 8 single-SMT P-cores for clean 1T/2T/4T/8T scaling) to every `run_bench.py` call below so threads stay on homogeneous P-cores. `run_bench.py` automatically aggregates hybrid `perf stat -x ,` slices (`cpu_core/<event>/u` + `cpu_atom/<event>/u`) with `LC_ALL=C` while failing closed if any required event is unsupported/uncounted across all PMU domains.

Every `wall` and `pmu` cell uses a **Williams Latin-square schedule** (`--outer-iters 8` for 4 orgs = 2 full 4-row Williams squares; `--outer-iters 6` for 3 orgs = 1 full 6-row Williams square; `--pmu-outer-iters 4` for 4 orgs = 1 full 4-row Williams square), guaranteeing exact position balance and exact first-order carryover balance across orgs at every thread count (`1T`, `2T`, `4T`, `8T`).

```bash
set -euo pipefail
# Optional on hybrid Intel i9: set TASKSET_ARG=(--taskset-cpus 0,2,4,6,8,10,12,14)
TASKSET_ARG=()

# Step A: Exact 26/26 x 6 orgs parity at 1T, 2T, 4T, and 8T (104/104) + full feature-matrix parity suite
cargo test --locked -p genson-core --test storage_org_parity --features storage-org,record-avro
cargo test --locked -p genson-core --test storage_org_parity --features storage-org
cargo test --locked -p genson-core --test storage_org_parity --no-default-features --features storage-org
python3 research/storage_organisations/run_bench.py \
  --bench-rel /tmp/phys_bins/bench_rel \
  --splits train,heldout,p2_heldout,adverse \
  --threads 1,2,4,8 \
  --verify-only \
  --feature-label storage-org,record-avro \
  "${TASKSET_ARG[@]}" \
  --out /tmp/phys_out/verify_26x4t.json

# Step B: Fresh disjoint Phase 2 held-out panel (all 8 p2_ho_* workloads)
# Balanced 1T/2T/4T/8T alloc, wall+VmHWM (8x3 = 24 samples/cell), 1T Callgrind Ir,
# and Williams-balanced 1T/2T/4T/8T perf stat PMU counters (4x5 rounds/cell)
python3 research/storage_organisations/run_bench.py \
  --bench-rel /tmp/phys_bins/bench_rel \
  --bench-alloc /tmp/phys_bins/bench_alloc \
  --bench-cg /tmp/phys_bins/bench_cg \
  --splits p2_heldout \
  --orgs org0a,org0b,org1,org3 \
  --threads 1,2,4,8 \
  --outer-iters 8 --inner-rounds 3 \
  --skip-verify \
  --pmu-mode required --pmu-outer-iters 4 --pmu-rounds 5 \
  --feature-label storage-org,record-avro \
  "${TASKSET_ARG[@]}" \
  --cg-dir /tmp/phys_cg/p2_heldout \
  --out /tmp/phys_out/p2_heldout.json

# Step C: Full train + adverse panel (all 12 workloads: real_labels_pq, real_claims_pq,
# real_x1818_l12_def, real_prune_sensors, syn_*, syn_giant_homog_16, adv_*)
# Balanced 1T/2T/4T/8T alloc, wall+VmHWM (24 samples/cell), 1T Callgrind Ir, and PMU
python3 research/storage_organisations/run_bench.py \
  --bench-rel /tmp/phys_bins/bench_rel \
  --bench-alloc /tmp/phys_bins/bench_alloc \
  --bench-cg /tmp/phys_bins/bench_cg \
  --splits train,adverse \
  --orgs org0a,org0b,org1,org3 \
  --threads 1,2,4,8 \
  --outer-iters 8 --inner-rounds 3 \
  --skip-verify \
  --pmu-mode required --pmu-outer-iters 4 --pmu-rounds 5 \
  --feature-label storage-org,record-avro \
  "${TASKSET_ARG[@]}" \
  --cg-dir /tmp/phys_cg/train_adverse \
  --out /tmp/phys_out/train_adverse.json

# Step D: Secondary unfeatured comparator (default dag-typed-ir WITHOUT record-avro)
# Balanced 1T/2T/4T/8T alloc, wall+VmHWM (6x4 = 24 samples/cell), and 1T Callgrind Ir
python3 research/storage_organisations/run_bench.py \
  --bench-rel /tmp/phys_bins/unfeat_rel \
  --bench-alloc /tmp/phys_bins/unfeat_alloc \
  --bench-cg /tmp/phys_bins/unfeat_cg \
  --workloads p2_ho_wide_650_stable,real_labels_pq,real_x1818_l12_def \
  --orgs org0a,org0b,org3 \
  --threads 1,2,4,8 \
  --outer-iters 6 --inner-rounds 4 \
  --skip-verify \
  --pmu-mode skip \
  --feature-label storage-org \
  "${TASKSET_ARG[@]}" \
  --cg-dir /tmp/phys_cg/unfeatured \
  --out /tmp/phys_out/unfeatured.json

# Step E: Fail-closed completeness, Williams balance, provenance, and promotion-gate verification
python3 research/storage_organisations/check_phys_qual.py \
  --mode physical \
  --verify /tmp/phys_out/verify_26x4t.json \
  --p2-heldout /tmp/phys_out/p2_heldout.json \
  --train-adverse /tmp/phys_out/train_adverse.json \
  --unfeatured /tmp/phys_out/unfeatured.json \
  --out-json /tmp/phys_out/physical_verdict.json
```

---

## 4. Physical Qualification Pass/Fail Promotion Criteria (Frozen)

All five criteria (enforced automatically by `check_phys_qual.py --mode physical`, exiting non-zero on any missing datum, unbalanced schedule, hash mismatch, provenance drift, or gate failure) must pass on bare metal before considering any promotion beyond opt-in `--features storage-org`:

1. **Exact Parity (`100%`):** Zero hash or buffer mismatches on all `26/26` workloads at `1T`, `2T`, `4T`, and `8T` (`104/104` PASS), plus `cargo test --locked -p genson-core --test storage_org_parity --features storage-org,record-avro` passing cleanly.
2. **Disjoint `p2_heldout` Fast-Path Wall, Work & Heap (`7/7` fast-path workloads):**
   - Bare-metal median wall time improves by `>= 25%` vs `Org 0b` and `>= 35%` vs `Org 0a` at `1T`, and `>= 25%` vs `Org 0b` at `4T` and `8T` (`IQR / median <= 5%` on `Org 3` across `1T/2T/4T/8T`).
   - `1T` Callgrind `Ir` and `1T` PMU `instructions` improve by `>= 20%` vs `Org 0b` and `>= 30%` vs `Org 0a` on all 7 workloads.
   - Peak live heap `<= 1.15×` `Org 0b` across `1T/2T/4T/8T`.
3. **Wide-Schema Allocation & Memory (`syn_wide_500`, `p2_ho_wide_650_stable`, `p2_ho_wide_550_late_drift`):**
   - `1T` allocations `<= 0.80×` `Org 0b` on stable wide and `<= 1.00×` `Org 0b` on late-drift wide; `1T` Callgrind `Ir` `<= -25.0%` vs `Org 0b`.
   - `4T` and `8T` `VmHWM` RSS strictly below `Org 0b` (`<= 0.80×`).
4. **Giant Mixed-Union Fallback (`real_x1818_l12_def`, `p2_ho_giant_mixed_union_16`) & Giant Control (`syn_giant_homog_16`):**
   - `1T` Callgrind `Ir` and `1T` PMU `instructions` overhead `<= +2.0%` vs `Org 0a`.
   - Bare-metal `4T` and `8T` median wall time `<= +5.0%` vs `Org 0a` and `VmHWM` `<= 1.10×` `Org 0a`.
   - `real_x1818_l12_def` `4T` peak live heap `<= 1.05×` `Org 0a`; `p2_ho_giant_mixed_union_16` `4T` peak live heap `<= 1.05×` `Org 0b` (with `StreamPlan`-vs-`ArrowPlan` Tape ratio vs `Org 0a` explicitly logged for bare-metal policy confirmation).
   - `syn_giant_homog_16` retains `>= 25%` `1T`/`4T`/`8T` wall and `1T` `Ir`/PMU instruction reduction vs `Org 0b`.
5. **Adverse Workloads (`adv_struct_to_map_late_5k`, `adv_dup_keys_10k`, `adv_union_late_10k`), Pruning (`real_prune_sensors`), and Unfeatured Comparator (`--no-record-avro`):**
   - Adverse + pruning: zero bare-metal `4T`/`8T` wall regression exceeding `+10%` vs `Org 0b` (and `<= +5%` vs `Org 0a`), and peak live heap `<= 1.05×` `Org 0b` across `1T/4T/8T`.
   - Secondary unfeatured (`storage-org` only): `Org 3` beats unfeatured `Org 0a` (`avrotize`) by `>= 30%` `1T Ir` and `>= 25%` `1T`/`4T`/`8T` wall on `p2_ho_wide_650_stable` and `real_labels_pq`, and stays within `<= +2.0%` `1T Ir` and `<= +5.0%` `4T`/`8T` wall on `real_x1818_l12_def`.

---

## 5. Off-i9 Smoke Test & Fail-Closed Verification Record (Pre-Dispatch)

Prior to publishing this registration packet (with **zero** physical i9 dispatch), the complete harness was exercised end-to-end on the off-i9 4-vCPU Xeon KVM VM (`Linux 6.18.65`, `rustc 1.100.0`) against byte-identical `a0a1c39:genson-core` (`9c206f44...`):

- **End-to-end smoke execution (Steps A–D at smoke scale `--outer-iters 4/6 --inner-rounds 1`, full `1T/2T/4T/8T` + real `alloc-stats` + real `1T` Callgrind + separate unfeatured binaries):**
  - `verify_26x4t.json`: **`104/104` PASS** (`26` workloads × `1T/2T/4T/8T`).
  - `check_phys_qual.py --mode smoke --allow-missing-pmu --allow-dirty`: **`PASS_SMOKE_COMPLETENESS_NOT_PHYSICAL_QUALIFICATION`** (`completeness_errors = 0`, `deterministic_failures = 0` across all `165` evaluated checks; `1T Ir` on `a0a1c39` matched `7745e76` identically; wide `8T` peak live heap measured `0.09×–0.13×` `Org 0b`).
  - Unfeatured (`storage-org` only) smoke comparator confirmed larger gains vs unfeatured `Org 0a`: `real_x1818_l12_def` `-4.1%` `1T Ir`, `p2_ho_wide_650_stable` `-55.7%` `1T Ir`, `real_labels_pq` `-53.7%` `1T Ir`.
- **Fail-closed verification:**
  - `check_phys_qual.py --mode physical` rejected the off-i9 smoke receipts (`FAIL_CLOSED`, exit `1`).
  - `run_bench.py --pmu-mode required` failed closed at preflight when `perf` was absent (exit `1`).
  - Hybrid Intel i9 PMU mock test verified `cpu_core/<event>/u` + `cpu_atom/<event>/u` slice aggregation, `<not counted>` domain tolerance when another PMU domain reports valid counts, `<not supported>` fail-closed rejection, and Williams `1T/2T/4T/8T` PMU scheduling.
  - **19/19 adversarial mutations** against `check_phys_qual.py --mode physical` (reused `bench_cg_sha256` / missing `bench_alloc_sha256` / reused `bench_rel_sha256`, cross-receipt unfeatured hash drift, wall/PMU sample-vs-schedule desynchronization, forged `median_ms`, inconsistent `git_head`, missing `t8` wall, missing `8T` PMU workload, fixed-order schedule, non-Williams cyclic schedule, drifted `genson_core_tree_sha`, output hash mismatch, missing PMU event, insufficient wall samples, `8T` adverse wall regression, missing `8T` verify workload, dirty git tree, plus CLI `--min-wall-samples < 24` / `--min-pmu-samples < 4` rejection) **failed closed (`exit 1`)**, while a clean complete synthetic physical packet passed (`PASS_PHYSICAL_QUALIFICATION`, `182/182` checks, `exit 0`).
