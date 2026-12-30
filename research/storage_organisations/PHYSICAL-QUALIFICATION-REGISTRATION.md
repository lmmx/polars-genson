# Physical Qualification Registration Packet: `Org 3` (`DynColOnePass`)

**Registration status:** `REGISTERED — NOT YET DISPATCHED` (zero unregistered physical hardware runs have been dispatched).
**Target architecture:** `Org 3` (`DynColOnePass`) vs current shipped `master` (`Org 0a` default `dag-typed-ir` + `record-avro` + `ArrowPlan` Tape; `Org 0b` opt-in `StreamPlan` + `dag-typed-ir` + `record-avro`).

---

## 1. Pinned Commits & Immutable Artifact Digests

| Artifact | Commit / Path | SHA-1 / SHA-256 Digest |
| :--- | :--- | :--- |
| **Shipped `master` base (post-`1.7.0`)** | `origin/master` | `439ffb8dc39ecf7665226414f36f52ba47d9e323` |
| **Phase 1 immutable checkpoint** | `origin/research/storage-organisations` | `94569515974d6015e0b4637ea5009d27c784c2d6` |
| **Audited Phase 2 candidate code (`CP8b`)** | `research/storage-org-prod-candidate` | `a0a1c3934da00644cdc1f886ccea00dd0b9bba86` |
| **Phase 1 frozen gates (untouched)** | `research/storage_organisations/FROZEN-GATES.json` | `ee5ea08249c487fd54df96fa2b6146e1242faf9e49fc20c28183ebc8f35d9136` |
| **Phase 2 frozen gates (untouched)** | `research/storage_organisations/PHASE2-FROZEN-GATES.json` | `fb4223a36eb24d675717e98788d069f2da6f83e168297a0c3ef12d30af2ac9b4` |
| **VM screening receipt (`p2_heldout`)** | `research/storage_organisations/data/phase2_heldout_results.json` | `3f09ed743630232babb701a73e2bbf923ae0b2aeb07ec07dfa7b05d5dd130df2` |
| **VM screening receipt (`train` + `adverse`)** | `research/storage_organisations/data/phase2_train_adverse_results.json` | `810c72d91fd1039b0d46c669ccd6d0417f414ea0b15a113f30d890f650e6b9be` |

---

## 2. Exact Build & Verification Commands (Bare-Metal Host)

Checkout exact audited candidate `a0a1c3934da00644cdc1f886ccea00dd0b9bba86` (or the doc-only tip `CP9` whose `genson-core/` tree is byte-identical to `a0a1c39`):

```bash
# 1. Verify frozen-gate integrity and clean tree
sha256sum research/storage_organisations/FROZEN-GATES.json \
          research/storage_organisations/PHASE2-FROZEN-GATES.json
git diff --exit-code 439ffb8dc39ecf7665226414f36f52ba47d9e323..HEAD -- Cargo.lock

# 2. Build release binaries (standard + alloc-stats)
cargo build --release --locked -p genson-core --example storage_org_bench \
  --features storage-org,record-avro
cp target/release/examples/storage_org_bench /tmp/phys_bench_rel

cargo build --release --locked -p genson-core --example storage_org_bench \
  --features storage-org,record-avro,alloc-stats
cp target/release/examples/storage_org_bench /tmp/phys_bench_alloc

# 3. Build unstripped release binary for Callgrind / perf symbol resolution (optional)
CARGO_PROFILE_RELEASE_STRIP=none CARGO_PROFILE_RELEASE_DEBUG=1 \
  cargo build --release --locked -p genson-core --example storage_org_bench \
  --features storage-org,record-avro
cp target/release/examples/storage_org_bench /tmp/phys_bench_sym
```

---

## 3. Registered Physical Replay Protocol

Run on an idle bare-metal host with CPU frequency governor pinned, SMT/core topology recorded (`lscpu`, `uname -a`, `rustc --version`), and zero background load:

```bash
# Step A: Exact 26/26 x 6 orgs semantic parity at 1T, 4T, and 8T
/tmp/phys_bench_rel --mode verify --workload all --threads 1
/tmp/phys_bench_rel --mode verify --workload all --threads 4
/tmp/phys_bench_rel --mode verify --workload all --threads 8

# Step B: Fresh disjoint Phase 2 held-out panel (8 workloads) — full-lifetime interleaved wall,
# VmHWM, alloc-stats (1T/4T), and 1T Callgrind Ir (7 outer processes x 3 inner rounds = 21 samples/cell)
python3 research/storage_organisations/run_bench.py \
  --bin /tmp/phys_bench_rel \
  --alloc-bin /tmp/phys_bench_alloc \
  --callgrind-bin /tmp/phys_bench_sym \
  --split p2_heldout \
  --orgs org0a,org0b,org1,org3 \
  --outer-iters 7 --inner-rounds 3 \
  --out /tmp/phys_p2_heldout.json

# Step C: Full train + adverse panel (12 workloads, including real_labels_pq, real_claims_pq,
# real_x1818_l12_def, syn_wide_500, syn_giant_homog_16, and all 3 adverse workloads)
python3 research/storage_organisations/run_bench.py \
  --bin /tmp/phys_bench_rel \
  --alloc-bin /tmp/phys_bench_alloc \
  --callgrind-bin /tmp/phys_bench_sym \
  --split train,adverse \
  --orgs org0a,org0b,org1,org3 \
  --outer-iters 7 --inner-rounds 3 \
  --out /tmp/phys_p2_train_adverse.json

# Step D: Thread-count scaling sweep (1T, 2T, 4T, 8T) + hardware PMU counters (perf stat)
# on key real & disjoint held-out workloads (interleaved across org0a, org0b, org3)
for T in 1 2 4 8; do
  for W in real_labels_pq real_x1818_l12_def syn_wide_500 syn_giant_homog_16 \
           p2_ho_flat_events_60k p2_ho_wide_650_stable p2_ho_wide_550_late_drift \
           p2_ho_forced_map_3field_12k p2_ho_giant_mixed_union_16 p2_ho_combo_drift_25k; do
    for ORG in org0a org0b org3; do
      perf stat -e cycles,instructions,branches,branch-misses,L1-dcache-load-misses,LLC-load-misses \
        /tmp/phys_bench_rel --mode wall --workload "$W" --org "$ORG" --threads "$T" --rounds 5
    done
  done
done
```

Also run a secondary baseline check **without** `--features record-avro` (default `dag-typed-ir` only) on `p2_ho_wide_650_stable`, `real_labels_pq`, and `real_x1818_l12_def` to confirm gains against unfeatured `master` default (`avrotize`) are strictly equal or larger.

---

## 4. Physical Qualification Pass/Fail Promotion Criteria

All five criteria must pass on bare metal before considering any promotion beyond opt-in `--features storage-org`:

1. **Exact Parity (`100%`):** Zero hash or buffer mismatches on all `26/26` workloads at `1T`, `4T`, and `8T`, plus `cargo test --locked -p genson-core --test storage_org_parity --features storage-org,record-avro` passing cleanly.
2. **Disjoint `p2_heldout` Fast-Path Wall & Work (`7/7` fast-path workloads):**
   - Bare-metal median wall time improves by `>= 25%` vs `Org 0b` and `>= 35%` vs `Org 0a` at `1T`, and `>= 25%` vs `Org 0b` at `4T` and `8T` (tight `IQR <= 5%` of median).
   - `1T` `instructions` (`perf stat` / Callgrind `Ir`) improves by `>= 20%` vs `Org 0b` and `>= 30%` vs `Org 0a` on all 7 workloads.
3. **Wide-Schema Allocation & Memory (`syn_wide_500`, `p2_ho_wide_650_stable`, `p2_ho_wide_550_late_drift`):**
   - `1T` allocations `<= 0.80×` `Org 0b` on stable wide and `<= 1.00×` `Org 0b` on late-drift wide.
   - `4T`/`8T` `VmHWM` RSS strictly below `Org 0b` (`<= 0.80×`).
4. **Giant Mixed-Union Fallback (`real_x1818_l12_def`, `p2_ho_giant_mixed_union_16`) & Giant Control (`syn_giant_homog_16`):**
   - `1T` `instructions` overhead `<= +2.0%` vs `Org 0a`.
   - Bare-metal `4T` and `8T` median wall time `<= +5.0%` vs `Org 0a` (no regression vs shipped default) and `VmHWM` `<= 1.10×` `Org 0a`.
   - `syn_giant_homog_16` retains `>= 25%` wall and instruction reduction vs `Org 0b`.
   - Explicitly record bare-metal `StreamPlan` vs `ArrowPlan` Tape peak live heap on `p2_ho_giant_mixed_union_16` and confirm whether `StreamPlan` fallback (`-28%` wall, `1.00×` `0b` heap, `1.00×` `0a` `VmHWM`) is acceptable or should switch fallback decoder for giant rows.
5. **Adverse Workloads (`adv_struct_to_map_late_5k`, `adv_dup_keys_10k`, `adv_union_late_10k`) & Pruning (`real_prune_sensors`):**
   - Zero bare-metal `4T`/`8T` wall regression exceeding `+10%` vs `Org 0b` (and `<= +5%` vs `Org 0a`), and peak live heap `<= 1.05×` `Org 0b`.
