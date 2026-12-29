# Recovered C1 Typed-DAG Claims Results from `c2560f0`

- **Campaign branch:** `research/claims-typed-dag`
- **Base (`master`):** `ae35c7a083bca502cd70203b94f80daa5fc5581a` (includes PR #335 streaming typed decode and PR #337 `record-avro` writer; both `record_avro.rs` and `DirectSlot` on PR #336 remain untouched)
- **Recovered sources:**
  - Direct-compile audit (`CP4`, `PASS WITH NOTES`): `research/finalization-direct-compile@7658539082610715368cf4d2c6f4cfaf1ad03fdc` (`docs/journal/2026-12-28-finalization-direct-compile.md`)
  - Finalization decision journal & lifetime receipts: `research/finalization-direct-compile@c2560f01bfa745ff1f7bf50b954157a3c8f9bdd9` (`docs/journal/2026-12-29-finalization-direct-compile.md`)

## 1. Recovered C1 Stage Ladder (`F1 + F2 + drop_dag`, 1T Callgrind `Ir` & `alloc-stats`, `7658539`)

| Corpus | `F0` floor | Base `F1` | C1 `F1` (`Δ%`) | Base `F2+dd` | C1 `F2+dd` (`Δ%`) | Base `F1+F2+dd` | C1 `F1+F2+dd` (`Δ%`) | Allocs `Δ%` | Bytes `Δ%` | Remaining `F1/F0` |
|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| `real_pp_claims_30` | 22.0M | 410.5M | 316.7M (-22.83%) | 1,122.0M | 548.9M (-51.08%) | 1,532.4M | **865.7M (-43.51%)** | -54.56% | -12.04% | 14.4× |
| `syn_sc_claims` | 13.9M | 180.1M | 184.8M (**+2.63%**) | 685.1M | 221.4M (-67.69%) | 865.2M | **406.2M (-53.05%)** | -77.59% | -52.18% | 13.3× |
| `real_x1818_l26_wiki` | 5.3M | 90.7M | 73.0M (-19.49%) | 300.3M | 148.9M (-50.42%) | 390.9M | **221.9M (-43.24%)** | -52.90% | -14.86% | 13.9× |
| `real_x1818_l12_wiki` | 1.4M | 24.6M | 20.2M (-17.84%) | 91.6M | 45.5M (-50.32%) | 116.2M | **65.7M (-43.45%)** | -62.61% | -24.74% | 14.9× |
| `real_claims_pq` | 1.2M | 22.8M | 18.5M (-18.86%) | 86.1M | 44.6M (-48.24%) | 108.9M | **63.1M (-42.09%)** | -52.53% | -15.17% | 15.0× |
| `real_x1818_l26_def` | 5.3M | 90.7M | 73.0M (-19.50%) | 7.2M | 5.9M (-18.03%) | 97.9M | **78.9M (-19.39%)** | -72.86% | **+60.96%** | 13.9× |

Key audit observations preserved from `7658539`:
- C1 missed 5/6 frozen stage prediction bands (`in_band = false` on all except `syn_sc_claims`) because `F1` retained 77–102.6% of baseline `Ir` (`syn_sc_claims` regressed `F1` by `+2.63%`) and `F2+dd` retained 49–52% of baseline `Ir` on the four real claims corpora.
- `real_x1818_l26_def` `F1` cumulative bytes jumped from 2.64 MB to 4.93 MB (`+60.96%` total DAG bytes) from eager arena doubling, though `peak_live` dropped slightly (`104.48 MB → 103.91 MB`).

## 2. Recovered C1 Full-Lifetime Decision Journal Results (`c2560f0`)

Full lifetime includes rows, merge, DAG construction (`F1`), rewrite (`F2`), materialisation/conversion, decode (where applicable), and complete destruction through the last deferred `SchemaBuilder` drop (16 fresh runs per arm and width, 1T and 4T):

### Claims workloads (C1 vs base)

| Corpus | Consumer | 1T `Ir` `Δ%` | 1T Wall `Δ%` (wins) | 4T Wall `Δ%` (wins) | 1T / 4T RSS `Δ%` | 1T / 4T Bytes `Δ%` |
|---|---|---:|---:|---:|---:|---:|
| `real_pp_claims_30` | Avro | -14.45% | -17.60% (16/16) | -11.16% (14/16) | -0.12% / +0.25% | -3.46% / -3.25% |
| `real_claims_pq` | Avro | -20.55% | -15.81% (13/16) | -18.74% (14/16) | -10.50% / -4.26% | -4.18% / -4.18% |
| `real_claims_pq` | JSON | -20.66% | -16.16% (15/16) | -14.44% (14/16) | -10.16% / -4.38% | -4.20% / -4.20% |
| `real_claims_pq` | Pipe | -16.56% | -11.36% (13/16) | -12.44% (14/16) | -5.56% / -3.66% | -3.74% / -3.74% |
| `real_claims_pq` | Metadata | -16.55% | -14.85% (13/16) | -12.16% (15/16) | -5.52% / -3.73% | -3.73% / -3.73% |
| `real_x1818_l12_wiki` | Avro | -22.83% | -16.29% (16/16) | -15.15% (14/16) | -6.57% / -0.03% | -8.22% / -8.22% |
| `real_x1818_l12_wiki` | Pipe | -17.92% | -21.22% (14/16) | -8.49% (13/16) | -0.03% / -0.29% | -7.33% / -7.33% |
| `syn_sc_claims` | Avro | -20.57% | -17.79% (14/16) | -34.41% (16/16) | -0.06% / +0.81% | -14.01% / -13.79% |
| `syn_sc_claims` | Pipe | -15.03% | -15.21% (16/16) | -16.22% (16/16) | -0.81% / +0.27% | -12.39% / -12.32% |
| `syn_sc_claims` | Metadata | -15.10% | -16.80% (15/16) | -25.10% (16/16) | -0.83% / +0.98% | -12.39% / -12.32% |

### Ordinary small-schema and non-claims guards (C1 regressions & cautions)

| Corpus | Consumer | 1T `Ir` `Δ%` | 1T Wall `Δ%` (wins) | 4T Wall `Δ%` (wins) | Rotated 1T / 4T Wall `Δ%` | 1T / 4T Bytes `Δ%` | Notes |
|---|---|---:|---:|---:|---:|---:|---|
| `real_prune_sensors` | Pipe | -7.74% | **+71.75%** (1/16) | **+25.76%** (6/16) | **+49.72% / +71.48%** | **+5.08% / +5.06%** | Real caution: ~13 KB extra prealloc bytes and persistent latency jump |
| `real_prune_sensors` | Metadata | -7.49% | **+85.01%** (1/16) | -8.38% (9/16) | **+64.92% / +118.57%** | **+5.03% / +5.02%** | Persistent small-schema regression |
| `real_x1818_l26_def` | Avro | -1.93% | +4.31% (7/16) | -0.06% (10/16) | — | +0.88% / +6.60% (repeat: +0.99%) | Local `F1` bytes +60.96% |
| `syn_wide_norewrite_2000` | Pipe | -0.85% | -4.33% (9/16) | **+12.64%** (4/16) | — | -0.07% / -0.03% | 4T variance/regression watch |
| `syn_sc_narrow` | Avro | +0.46% | +1.80% (7/16) | +9.29% (6/16) | — | +0.24% / +0.21% | Regime 3 guard |
| `syn_sc_narrow` | Pipe | +0.24% | -3.60% (12/16) | -0.01% (8/16) | — | +0.08% / +0.07% | Regime 3 guard |
| `syn_sc_events` | Avro | +0.21% | +4.17% (9/16) | -9.55% (9/16) | — | +0.19% / +0.13% | Regime 3 guard |
| `real_labels_pq_map` | Pipe | -0.10% | -2.12% (9/16) | -0.98% (7/16) | — | -0.11% / -0.11% | Regime 3 guard |
| `real_labels_pq_forced` | Avro | +0.02% | +3.43% (7/16) | +3.76% (7/16) | — | +0.00% / +0.00% | Regime 3 guard |

### Rejected C1 diagnostic trial preserved from `c2560f0`

- **`required-scratch.patch` (REJECTED):** Reusing a `Vec<Sym>` scratch buffer in `required_to_dag_fast` cut `real_x1818_l26_def` `F1` bytes `4.93 → 3.12 MB`, but raised `F1` instructions `74.91M → 81.84M` (`+9.25%`) and `real_claims_pq` lifetime instructions by `+0.99%` while leaving `syn_sc_claims` `F1` (`186.30M`) still worse than base (`182.60M`). Rejected as a net instruction regression.

## 3. Why C1 Was Not Shipped in #337 — And What Remains on the Table

1. **Huge remaining claims-specific compilation wall:** Even after C1, `F1 + F2 + drop_dag` still accounts for **865.7M Ir** on `real_pp_claims_30` (~23% of full lifetime), **406.2M Ir** on `syn_sc_claims` (~23%), **221.9M Ir** on `real_x1818_l26_wiki`, **65.7M Ir** on `real_x1818_l12_wiki` (**40.0%** of full lifetime), and **63.1M Ir** on `real_claims_pq` (**36.8%** of full lifetime).
2. **`F1` remains 13–15× above the `F0` walk floor** (and actually regressed `+2.63%` on `syn_sc_claims`), while **`F2 + drop_dag` still consumes 45M–549M Ir**.
3. **Small-schema guard regression:** C1's eager `Dag::new()` preallocation (`term_pool(2048)`, `term_buckets(512)`, `meta(256)` × 40B, `sym_buf(1024)`, etc. ≈ 27+ KB plus eager pre-interning) caused `+5.08%` bytes and `+49.7% / +71.5%` rotated wall regressions on `real_prune_sensors`.
4. **C2 (`record-avro`) is now merged on `master`:** Any claims-specific typed-DAG candidate must leave `record_avro.rs` and `DirectSlot` untouched, preserve 100% compatibility when `record-avro` is enabled, clear prospectively frozen full-lifetime 1T/4T + exactness + small-schema guard gates, and justify itself strictly on its own merits.
