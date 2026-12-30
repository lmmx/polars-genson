# Integration Handoff: `Org 3` (`DynColOnePass`) Cross-Stage Cold Pipeline

**Candidate branch:** `research/storage-org-prod-candidate`
**Exact base commit (`master` post-`polars-genson 1.7.0`):** `439ffb8dc39ecf7665226414f36f52ba47d9e323`
**Exact audited candidate commit (`CP8b`):** `a0a1c3934da00644cdc1f886ccea00dd0b9bba86`
**Immutable Phase 1 research checkpoint:** `origin/research/storage-organisations@94569515974d6015e0b4637ea5009d27c784c2d6`
**Scope isolation:** Strictly distinct from the JSON-brace bug fix and `1.7.x` release coordination.

---

## 1. Verdict

**`READY FOR REGISTERED PHYSICAL QUALIFICATION AS OPT-IN FEATURE (--features storage-org); DO NOT PROMOTE TO DEFAULT BEFORE BARE-METAL QUALIFICATION PASSES.`**

- Default runtime behavior (`default = ["dag-typed-ir"]`), `record-avro`, `Cargo.lock`, and all existing crates (`genson-cli`, `polars-genson-py`, `polars-jsonschema-bridge`) are **100% unchanged**.
- Zero `unsafe` blocks in `genson-core/src/storage_org/`.
- Zero new Cargo dependencies.
- **8 total independent read-only audit rounds** (5 Phase 1 + 3 Phase 2), concluding in **Phase 2 Round 3 `PASS` (`0` blocking findings)** on `a0a1c3934da00644cdc1f886ccea00dd0b9bba86`.

---

## 2. Summary of Parity, Performance & Memory vs Shipped `master@439ffb8`

Comparator: shipped `master@439ffb8` compiled with `--features storage-org,record-avro` (`Org 0a` = default `dag-typed-ir` + `record-avro` + `ArrowPlan` Tape; `Org 0b` = opt-in `StreamPlan` + `dag-typed-ir` + `record-avro`).

- **Exact Semantic Parity (`[DERIVED]`):**
  - `26/26` benchmark workloads (`train`, `heldout`, `p2_heldout`, `adverse`) × `6` organisations × `2` thread counts (`1T`, `4T`) = **`312/312` exact matches** on Avro schema JSON, Arrow `Fields`, Arrow `StructArray` buffers/nulls, and `PrunedValue` lists at `a0a1c39`.
  - `7/7` `storage_org_parity` suites (`SE-1..SE-9`, 28 Phase 1 audit counterexamples, Phase 2 Target A/B + Round 1–2 audit regression tests, `1,200` differential fuzz corpora) pass under both `--features storage-org,record-avro` and `--no-default-features --features storage-org`.
  - `124/124` `genson-core` unit tests and `cargo clippy --all-targets -- -D warnings` pass across all 4 CI feature combinations (`default`, `--no-default-features`, `--all-features`, `--no-default-features --features storage-org`).
- **Fresh Disjoint Phase 2 Held-Out (`p2_heldout`, 8 unseen workloads):**
  - **7 fast-path workloads** (flat, nested optional, 650-col stable wide, 550-col late-drift wide, forced 3-field map, unforced native map, combo late drift):
    - Deterministic `1T` Callgrind `Ir`: **`-54.7%` to `-63.9%` vs `Org 0a`**, **`-45.1%` to `-54.4%` vs `Org 0b`** (`lex_passes = 1.0`).
    - Heap allocations: **`0.01×` to `0.48×` `Org 0b`** (`1T`), **`0.01×` to `0.64×` `Org 0b`** (`4T`).
    - Peak live heap: **`0.38×` to `0.99×` `Org 0b`** (`1T`), **`0.14×` to `1.02×` `Org 0b`** (`4T`); `4T VmHWM` RSS **`-18.2%` to `-67.6%` vs `Org 0b`**.
    - Indicative VM wall (`[UNCERTAIN]`, not physical qualification): **`-42.6%` to `-55.1%`** (`1T`), **`-39.6%` to `-60.8%`** (`4T`) vs `Org 0b` (`-58.1%` to `-70.8%` `4T` vs `Org 0a`).
  - **Giant mixed-union fallback (`p2_ho_giant_mixed_union_16`):**
    - Deterministic `1T Ir`: **`+0.0%` vs `Org 0a` / `-0.0%` vs `Org 0b`**.
    - Indicative `4T` wall: **`-28.4%` vs `Org 0a` / `-4.3%` vs `Org 0b`**; `4T VmHWM`: `60.2 MB` vs `60.1 MB` `0a` / `62.2 MB` `0b`.
    - `4T` peak live heap: **`1.00×` vs `Org 0b`** (`18.57 MB` vs `18.57 MB`, both via `StreamPlan`), `1.36×` vs `Org 0a` (`13.63 MB` via `ArrowPlan` Tape).
- **Phase 1 Outstanding Defects Closed on `train`:**
  - `real_x1818_l12_def`: `1T Ir` `+19.5%` -> **`-1.7%` vs `0a`**; `4T` peak live heap `183.39 MB (1.44×)` -> **`125.68 MB (0.98×)` vs `0a`**; indicative `4T` wall `+140.0%` -> **`-6.9%` vs `0a`** (`97.09` vs `104.27 ms`).
  - `syn_wide_500`: `1T` allocs `1.51×` -> **`0.47×` vs `0b`**; `4T` peak heap `46.82 MB (1.02×)` -> **`5.05 MB (0.11×)`**; `4T VmHWM` `95.5 MB` -> **`35.9 MB (-62.4%)`**; `1T Ir` `-41.2%` -> **`-46.0%` vs `0b` (`-54.1%` vs `0a`)**.

---

## 3. Exact Files Touched (`439ffb8..a0a1c39`) & Minimal Extraction Scope

Full research branch diff in `genson-core/` (`12 files`, `+9,707 / -2` lines, all gated behind `#[cfg(feature = "storage-org")]` except a 2-line `#[cfg(feature = "storage-org")]` module export and 4-line visibility helper):

| File | LOC | Required for Opt-In Production PR? | Role |
| :--- | ---: | :---: | :--- |
| `genson-core/Cargo.toml` | `+6` | Yes | Opt-in `storage-org = ["avro", "parquet"]` feature (`default` unchanged) |
| `genson-core/src/lib.rs`, `dag_typed_ir.rs`, `phase.rs`, `schema.rs` | `+123 / -2` | Yes | `#[cfg(feature = "storage-org")]` exports & `infer_to_rewritten_dag` / `infer_to_builder` hooks |
| `genson-core/src/storage_org/mod.rs` | `373` | Yes (trim to `Org 3` + `Org 1` fallback) | Entrypoint (`run_cold_pipe` / `run_direct_pipe_with_mode`), parallel fallback, giant scout |
| `genson-core/src/storage_org/direct_pipe.rs` | `1,924` | Yes | Zero-`Value` `Dag -> (Avro JSON, Arrow Fields, DirectRecord)` compiler + streaming decoder |
| `genson-core/src/storage_org/dyn_col.rs` | `2,824` | Yes | `Org 3` (`DynColOnePass`): `KeyTable`, zero-throwaway `DynNode` prefix probe, single-pass builder, late zero-copy reconciliation, hybrid merge |
| `genson-core/src/storage_org/spec_decode.rs` | `1,056` | **No** (research comparator `Org 2`) | Omit from production PR; keep in research branch |
| `genson-core/src/storage_org/shared_tape.rs` | `1,039` | **No** (rejected control `Org 4`) | Omit from production PR; keep in research branch |
| `genson-core/tests/storage_org_parity.rs` | `1,288` | Yes (parity & audit suite) | Differential parity, `SE-1..SE-9`, audit counterexamples, fuzz suite |
| `genson-core/examples/storage_org_bench.rs` | `1,076` | Optional (bench harness) | Used for physical qualification replay |

**Minimal opt-in production extraction:** ~5.1k LOC (`mod.rs` + `direct_pipe.rs` + `dyn_col.rs` + thin `schema.rs` hooks) + parity tests, wired strictly behind an explicit opt-in flag (`--features storage-org` / caller-selected option in `polars-genson-py/src/parquet_io.rs`) while keeping `default = ["dag-typed-ir"]` unchanged until registered bare-metal qualification passes.

---

## 4. Open Risks & Pre-Default Requirements

1. **Physical qualification required before any default flip:** All wall timings to date are from a 4-vCPU KVM VM (`[UNCERTAIN]`). Bare-metal `1T/2T/4T/8T` scaling, L1/L2/LLC miss behavior, and allocator contention must be confirmed via the registered packet in [`PHYSICAL-QUALIFICATION-REGISTRATION.md`](PHYSICAL-QUALIFICATION-REGISTRATION.md).
2. **`p2_ho_giant_mixed_union_16` `StreamPlan` vs `ArrowPlan` Tape heap tradeoff:** When `Org 3` falls back on giant mixed-union rows, it delegates to `StreamPlan` (`1.00×` `0b` heap, `-28.4%` `4T` wall vs `0a`, `1.36×` `0a` live heap, `1.00×` `0a` `VmHWM`). Confirm on bare metal whether `StreamPlan` fallback is preferred over `ArrowPlan` Tape fallback on giant mixed unions (which is a 1-boolean policy choice in `FallbackDecoder` if ever needed, not an architectural limitation).
3. **Cold-path `real_prune_sensors` (`prune` non-empty):** `Org 3` currently delegates immediately to `Org 1` (`+0.2% Ir` vs `0b`, `+2.9%` vs `0a`) when `prune` is non-empty; acceptable for opt-in production use since pruning is rare and stays at baseline parity.
4. **Python / Parquet caller wiring (`polars-genson-py/src/parquet_io.rs`):** Out of scope for this research branch; when wiring opt-in `Org 3` into `polars-genson-py`, preserve `panic::catch_unwind` boundaries and exact `ColdPipeOutput` (`avro_schema_json`, `fields`, `batches`, `pruned`) semantics.
