# M5 Experimental Schema-Guided Streaming Decoder — Discriminating Experiment Report

- **Date:** 2026-12-26
- **Branch:** `research/m5-streaming-typed-decode` (isolated, opt-in `m5-stream` feature; **zero production default changes**)
- **Verdict under frozen stop rule:** **GO** (clears `>= 15%` decode-stage user CPU saving and `<= +5%` peak RSS across all 8 dataset × thread × purge conditions)

> [!IMPORTANT]
> **Cloud wall time is indicative only and is NOT release evidence.** The verdict rests on deterministic callgrind instruction counts (`Ir`), controlled solo ABBA user CPU time, and fresh-process peak RSS. Production defaults remain unchanged; no merge, tag, release, PR, or heavy CI was triggered. **The production integration decision and fallback admission strategy are left to the Genson Claude Project.**

---

## 1. Executive Verdict

Replacing stock `typed.rs` two-pass decoding (lex → `Vec<Tok>` → `Decoder::put` + `fits` + numeric re-parse) with a single-pass, schema-guided, zero-`unsafe` streaming lexer writing directly to Arrow `Column` builders (`genson-core/src/normalise/stream.rs::StreamPlan`) delivers:

- **Decode `Ir` (`c0_200`):** `1,301,500,751` → `692,635,834` (**`-46.78%`**, `-608.86M Ir`; `Bcm` `-51.4%`, `Bim` `-56.3%`, `DLm` `-6.9%`)
- **Decode `Ir` (`s30_200`):** `310,110,717` → `160,903,132` (**`-48.11%`**, `-149.21M Ir`)
- **Full-pipeline `Ir` (`c0_200` / `s30_200`):** `-42.83%` / `-43.66%`
- **Decode-stage user CPU (`c0_full` & `s30_full`, 1T/4T, default & `MIMALLOC_PURGE_DELAY=-1`):**
  - Isolated decode: **`-42.18%` to `-45.48%`** (gate: `<= -15.0%`)
  - In-pipeline `stage_decode`: **`-41.98%` to `-45.04%`** (gate: `<= -15.0%`)
  - Full-pipeline user CPU: **`-33.45%` to `-37.32%`**
- **Fresh-process peak RSS (6 fresh `--runs 1` processes/arm):**
  - Isolated decode: **`-0.46%` to `+0.74%`** (gate: `<= +5.0%`)
  - Full pipeline: **`-0.05%` to `+0.93%`** (gate: `<= +5.0%`)
- **Semantic parity:** **`exact_match: true`** across all 8 parity checks (including `c0_full` 10,000 rows, `s30_full` 7,301 rows, `pp_claims_30`, `labels`, `descriptions`, `aliases`) and all fallback perturbation cases.
- **Cost-model baseline crosscheck vs `0468d61e`:** `c0_200` `stage_decode` `+0.749%` (`1,301,390,438` vs `1,291,714,884`), `s30_200` `+0.674%` (`310,098,271` vs `308,020,833`) — well inside `±2%`.

---

## 2. Provenance & Pinned Inputs

| Artifact | Reference / SHA-256 |
|---|---|
| Shipped baseline (`genson-core` 1.4.1) | `lmmx/polars-genson @ 7b97888a734f96d6ccd568a9b6c2d59821e59be3` |
| Cost-model campaign (`docs/journal/2026-12-26-cost-model.md`) | `research/perf-swarm-5-cost-model @ 0468d61ef538aa02f0508814564f4e63ee026140` |
| Frozen model v2.0.0 (unmodified) | `bf2a0b00e5e59e002824cbf7bb9fb4029a796480` |
| Lean 4 foundation (final 39-op interface & held-out census) | `research/genson-lean-foundation @ 69993b0e5fd0709099bc516da7bea94d6b5db0e0` |
| Pinned Wikidata Avro schemas | `lmmx/wikidata-pq @ c757354af3335f385431c64e7ef586d222eb90b6:src/wikidata/schemas/` |
| Pinned Wikidata Parquet bench-data | `lmmx/wikidata-pq @ e8c97e1d2b5f66c296e1b880deb66d31b4aeb006` |
| `c0.parquet` | `14f67c2486093db159152ff9e4becaa561ce9f7814b2701ff30a7fafc6f2271e` |
| `s30.parquet` | `e728e6f54adff688d3ec24c8e456aed57ac7062539dc8d90e181941838825d30` |
| `c0_200.parquet` (200 rows, `26,459,935` claims bytes) | `ad79bd63e942d9274f913db8fe1bede87b36eead131c746d4dfcb56a30132a72` |
| `s30_200.parquet` (200 rows, `6,153,788` claims bytes) | `15e4dbbadd349554e3a2e9ace042068b0a570f19ac8107de24280485f2c24846` |
| `claims.avsc` | `c64d3b514130dea29bcdb67e2594ac3b282fbfb76de52d9c3c3e393e05d15a64` |
| `labels.avsc` | `45440f85f58f16368cd034cf8c8b53254e179dcb84b6e8a30c34cebe83bb4438` |
| `descriptions.avsc` | `456d332f2dbfd3c35b4ce97c84ee334594d9eb8676e7a60a1bd1f17a04147947` |
| `aliases.avsc` | `d8577c6dbbed89182e9361627336e5c0c2d81cc6a41644c81690176eb705d360` |
| `bin_release` (`parity`, `callgrind`, `allocs`, `abba`, `rss`) | SHA-256 prefix `67d6f39ed2653f54` |
| `bin_release` (`ctor_fallback` after `run_fallback`-only fix) | SHA-256 prefix `3fd7255fbc8e8cef` (zero diff in `genson-core/src/`) |
| `bin_cg` (`DEBUG=true STRIP=none`) | SHA-256 prefix `831158a7dcc5aa1a` |
| `bin_alloc` (`alloc-stats`) | SHA-256 prefix `02b07a4911160514` |

**Exact settings:** `wrap_root="claims"` (or column name for labels/descriptions/aliases), `empty_as_null=true`, `coerce_string=false`, `MapEncoding::KeyValueEntries`, `extract_invariants` `Scan::Keyed` on `[("labels","id"), ("property-labels","property"), ("unit-labels","unit")]`, `prune=["mainsnak__string","value__string","value","error"]`.

**Machine:** 4-vCPU x86_64 Intel Xeon @ 2.30GHz (Haswell KVM, AVX2), `rustc`/`cargo` 1.100.0, `valgrind-3.22.0`.

---

## 3. Parity Verification (`data/parity.json`)

| Check | Rows | Input Bytes | Strict All Fit | Fallback (S / NS) | Pre-Conform Hash | Post-Conform Hash | Nonstrict Hash | Exact |
|---|---:|---:|:---:|:---:|:---:|:---:|:---:|:---:|
| `c0_200_claims` | 200 | 26,459,935 | yes | 0 / 0 | `24e1d2b67be47441` | `c617a97b3decbcd2` | `24e1d2b67be47441` | true |
| `s30_200_claims` | 200 | 6,153,788 | yes | 0 / 0 | `98314c0f609c67f9` | `8a43a8ea77a52431` | `98314c0f609c67f9` | true |
| `c0_full_claims` | 10,000 | 374,833,386 | yes | 0 / 0 | `81ca09b894f283a8` | `39338079496f74d5` | `81ca09b894f283a8` | true |
| `s30_full_claims` | 7,301 | 212,464,414 | yes | 0 / 0 | `cfcc55a494a55c4a` | `61e74bf195b831fa` | `cfcc55a494a55c4a` | true |
| `pp_claims_30` | 30 | 96,878,734 | no | 15 / 0 | `ef46db3751d8e999` | `ef46db3751d8e999` | `09a5e4ca827d72fc` | true |
| `c0_labels` | 10,000 | 13,236,753 | yes | 0 / 0 | `85e0ef5a39279d7b` | `90a07a7476d5425e` | `85e0ef5a39279d7b` | true |
| `c0_descriptions` | 10,000 | 12,557,677 | yes | 0 / 0 | `a6b6f55e49447903` | `fe730aa44435d956` | `a6b6f55e49447903` | true |
| `c0_aliases` | 10,000 | 4,252,550 | yes | 0 / 0 | `9f6c873e4e157353` | `dfcf7ea6aafe8793` | `9f6c873e4e157353` | true |

On `pp_claims_30`, strict mode legitimately falls back on all 15 batches (input values do not fit pinned `claims.avsc`), while non-strict streams with `0` fallbacks and exact Arrow hash `09a5e4ca827d72fc`.

---

## 4. Eight-Way Control Ladder & Decomposition

### 4.1 `c0_200` (callgrind + allocs) & `c0_full` (1T user CPU, allocs)

| Control | `c0_200` `Ir` | `% of C4` | `DLm` | `Bcm` | `Bim` | `c0_full` Allocs | `c0_full` Alloc Bytes | `c0_full` 1T User (s) |
|---|---:|---:|---:|---:|---:|---:|---:|---:|
| `C0` `lex_noop_sink` | 346,296,846 | 26.61% | 72,918 | 2,443,843 | 229,518 | 0 | 0 | 0.5948 |
| `C1` `lex_vec_tape` | 402,594,241 | 30.93% | 233,452 | 2,467,635 | 229,525 | 62 | 11,796,288 | 0.6937 |
| `C2` `stream_schema_noop_builder` | 558,958,442 | 42.95% | 77,979 | 3,420,846 | 406,406 | 226 | 206,896 | 1.0767 |
| `C3` `stock_nonstrict` | 1,182,407,717 | 90.85% | 1,020,441 | 7,576,500 | 1,696,939 | 9,643 | 1,079,253,276 | 2.6526 |
| `C4` `stock_strict` | 1,301,500,751 | 100.00% | 1,026,844 | 10,545,261 | 2,492,218 | 9,643 | 1,079,253,276 | 2.8854 |
| `C5a` `m5_stream_strict_reparse` | 711,481,187 | 54.67% | 957,795 | 5,197,604 | 1,090,190 | 9,480 | 1,055,936,992 | 1.6925 |
| `C6` `m5_stream_strict` | 692,635,834 | 53.22% | 955,579 | 5,124,367 | 1,090,164 | 9,480 | 1,055,936,992 | 1.6631 |
| `C7` `m5_stream_nonstrict` | 692,550,862 | 53.21% | 953,059 | 5,124,860 | 1,090,160 | 9,480 | 1,055,936,992 | 1.6895 |

### 4.2 `s30_200` (callgrind) & `s30_full` (1T user CPU, allocs)

| Control | `s30_200` `Ir` | `% of C4` | `DLm` | `Bcm` | `Bim` | `s30_full` Allocs | `s30_full` Alloc Bytes | `s30_full` 1T User (s) |
|---|---:|---:|---:|---:|---:|---:|---:|---:|
| `C0` `lex_noop_sink` | 80,940,057 | 26.10% | 4 | 564,418 | 63,257 | 0 | 0 | 0.3403 |
| `C1` `lex_vec_tape` | 94,211,948 | 30.38% | 14,778 | 570,214 | 63,264 | 55 | 2,752,320 | 0.3897 |
| `C2` `stream_schema_noop_builder` | 131,215,237 | 42.31% | 630 | 821,355 | 109,023 | 208 | 59,408 | 0.6109 |
| `C3` `stock_nonstrict` | 278,967,838 | 89.96% | 155,980 | 1,839,151 | 449,033 | 7,520 | 563,837,140 | 1.4515 |
| `C4` `stock_strict` | 310,110,717 | 100.00% | 155,585 | 2,589,698 | 656,340 | 7,520 | 563,837,140 | 1.6022 |
| `C5a` `m5_stream_strict_reparse` | 166,416,177 | 53.66% | 136,091 | 1,224,158 | 283,255 | 7,388 | 558,347,832 | 0.9148 |
| `C6` `m5_stream_strict` | 160,903,132 | 51.89% | 135,629 | 1,177,981 | 283,231 | 7,388 | 558,347,832 | 0.8906 |
| `C7` `m5_stream_nonstrict` | 160,871,374 | 51.88% | 136,806 | 1,178,294 | 283,225 | 7,388 | 558,347,832 | 0.8983 |

*(Full `C0`–`C7` `s30` rows in `data/residuals_and_revised_prices.json`.)*

### 4.3 Exact Subtractive Component Isolation & Instruction-Level Proof

| Component | `c0_200` `Ir` (`% of C4`) | `c0_full` 1T User (s) | `s30_200` `Ir` (`% of C4`) | `s30_full` 1T User (s) |
|---|---:|---:|---:|---:|
| Pure lex+validate (`C0`) | 346,296,846 (26.61%) | 0.5948 | 80,940,057 (26.10%) | 0.3403 |
| `Vec<Tok>` tape write (`C1 − C0`) | 56,297,395 (4.33%) | 0.0989 | 13,271,891 (4.28%) | 0.0494 |
| Stock strict check total (`C4 − C3`) | 119,093,034 (9.15%) | 0.2328 | 31,142,879 (10.04%) | 0.1507 |
| Numeric re-parse upper bound (`C5a − C6`)* | 18,845,353 (1.45%) | 0.0294 | 5,513,045 (1.78%) | 0.0242 |
| Strict structural fit est. (`(C4−C3)−(C5a−C6)`) | 100,247,681 (7.70%) | — | 25,629,834 (8.26%) | — |
| Schema-guided routing overhead (`C2 − C0`) | 212,661,596 (16.34%) | 0.4819 | 50,275,180 (16.21%) | 0.2706 |
| Arrow builder writes (`C6 − C2`) | 133,677,392 (10.27%) | 0.5864 | 29,687,895 (9.57%) | 0.2797 |
| **Net M5 strict vs stock strict (`C6 − C4`)** | **−608,864,917 (−46.78%)** | **−1.2223 (−42.36%)** | **−149,207,585 (−48.11%)** | **−0.7116 (−44.41%)** |
| Net M5 non-strict vs stock non-strict (`C7 − C3`) | −489,856,855 (−41.43%) | −0.9630 (−36.31%) | −118,096,464 (−42.33%) | −0.5532 (−38.11%) |

*\*`REPARSE_NUM = true` (`C5a`) calls `serde_json::Number::from_str` twice, whereas `typed.rs::Decoder::number` uses a `<= 18`-digit `i64` fast path. Thus `C5a − C6` (`1.45%` of `C4`) slightly overstates stock's actual re-parse overhead and `strict_fits_node_structural` slightly understates structural fit; either way, **~433.5M `Ir` (`33.3%` of `C4`)** is saved by eliminating the intermediate tape walk, slot-array sweep, and `Nullable` dispatch — on top of `Vec<Tok>` (`56.3M`, `4.33%`), numeric re-parse (`18.8M`, `1.45%`), and strict structural fit (`100.2M`, `7.70%`).*

**Proof that Arrow-builder work is identical (not elided):** Exclusive callgrind hotspot counts match **to the single instruction** between `stock_strict` and `m5_stream_strict`:
- `c0_200`: `generic_bytes_builder` alloc `10,028,108`, `Column::append_nulls` `7,250,306`, `generic_bytes_builder` ptr copy `2,793,860`, `hashbrown` lookup `1,151,222`.
- `s30_200`: `2,852,441`, `2,338,686`, `648,232` (all identical).
- `allocs.json` non-decode stages (`stage_parquet_read`, `stage_extract`, `stage_conform`) are identical on both `c0_full` and `s30_full`.
- Strict checking in streaming mode (`C6 − C7`) costs only **`+84,972 Ir` (`+0.01%`)** on `c0_200` and **`+31,758 Ir` (`+0.01%`)** on `s30_200`.

---

## 5. Stop-Rule Matrix: 1T/4T ABBA, Purge Control & Isolated RSS

`phase_abba`: `["A","B","B","A"] × 2`, `--runs 4` dropping warmup run 0 (**12 warm samples/arm**).
`phase_rss`: `["A","B","B","A"] × 3`, fresh `--runs 1` processes (**6 fresh processes/arm**).

| Dataset | Config | Decode Iso User `Δ%` | Decode-in-Pipe User `Δ%` | Pipe User `Δ%` | Pipe Wall `Δ%` *(indicative)* | RSS Decode (MB, `Δ%`) | RSS Pipe (MB, `Δ%`) | Pass |
|---|---|---:|---:|---:|---:|---:|---:|:---:|
| `c0_full` | `1t_default` | **−43.45%** | **−42.09%** | −33.71% | −33.78% | 1442.36 → 1445.32 (**+0.20%**) | 1565.20 → 1572.43 (**+0.46%**) | PASS |
| `c0_full` | `4t_default` | **−43.11%** | **−42.83%** | −33.45% | −29.28% | 1456.35 → 1467.14 (**+0.74%**) | 1604.64 → 1609.54 (**+0.30%**) | PASS |
| `c0_full` | `1t_nopurge` | **−42.18%** | **−42.24%** | −34.64% | −31.54% | 1501.69 → 1499.75 (**−0.13%**) | 1614.51 → 1614.51 (**0.00%**) | PASS |
| `c0_full` | `4t_nopurge` | **−43.20%** | **−41.98%** | −33.47% | −40.64% | 1479.41 → 1473.99 (**−0.37%**) | 1615.66 → 1621.68 (**+0.37%**) | PASS |
| `s30_full` | `1t_default` | **−44.77%** | **−43.91%** | −36.51% | −28.18% | 803.61 → 799.96 (**−0.45%**) | 875.57 → 883.74 (**+0.93%**) | PASS |
| `s30_full` | `4t_default` | **−44.61%** | **−45.04%** | −36.96% | −37.89% | 858.75 → 860.37 (**+0.19%**) | 929.24 → 928.81 (**−0.05%**) | PASS |
| `s30_full` | `1t_nopurge` | **−43.78%** | **−44.29%** | −37.32% | −36.35% | 819.87 → 819.80 (**−0.01%**) | 889.46 → 889.49 (**0.00%**) | PASS |
| `s30_full` | `4t_nopurge` | **−45.48%** | **−44.75%** | −36.75% | −44.36% | 862.84 → 858.84 (**−0.46%**) | 931.64 → 932.66 (**+0.11%**) | PASS |

**Allocator purge control (`MIMALLOC_PURGE_DELAY=-1`):**
- On `c0_full` 4T, disabling mimalloc purging cuts `minflt` from `30,099 → 414` (stock) and `22,876 → 146` (M5), eliminating **`0.3290s`** of `sys` time on stock (`0.7377s → 0.4087s`) and **`0.5205s`** on M5 (`0.5987s → 0.0783s`).
- On `s30_full` 4T, `sys` time drops `0.1855s → 0.0962s` (`0.0894s` tax) on stock and `0.1048s → 0.0501s` (`0.0547s` tax) on M5.
- Crucially, the decode-stage user CPU saving holds identically with purging disabled (**`-41.98%` to `-45.48%`**), proving the gain is algorithmic, not an allocator-purge artifact.

---

## 6. Constructor & Fallback Accounting (`data/ctor_and_fallback.json`)

### 6.1 Plan Constructor Cost (`claims.avsc`, per compiled plan)

| Metric | Stock `ArrowPlan` | M5 `StreamPlan` (incl. precompiled `fallback: ArrowPlan`) | Delta |
|---|---:|---:|---:|
| Callgrind `Ir` / plan | 82,463.1 | 155,272.7 | +72,809.5 (+88.3%) |
| Allocs / plan | 188 | 296 | +108 |
| Alloc bytes / plan | 17,048 | 31,392 | +14,344 |
| 1T user time / plan (500 iters med) | 13.28 µs | 27.34 µs | +14.06 µs |

Amortized over `c0_full` (1.66s decode), the `+14 µs` constructor cost is **0.0008%** of decode time (and is already included inside `stage_decode` in `run_pipe`).

### 6.2 Fallback Cost (`c0_full`, 10,000 rows, 1T, `exact_match: true` on all cases)

For `kind == "pruned"`, `run_fallback` injects an optional `"error": ["null","string"]` field into `claims.values.items.mainsnak` in `known` before `prune_schema`, preserving Arrow `fields` identically while triggering true `Abort::Fallback` returning `Some((arr, pruned_values))`.

| Case (`c0_full`) | Pos | Fallback Batches | `ok` Batches | Pruned | Stock User (s) | M5 User (s) | Delta |
|---|:---:|:---:|:---:|---:|---:|---:|---:|
| `pruned_1of16_first` | `first` | 1 / 16 | 16 / 16 | 1 | 2.9679 | 1.8617 | −37.27% |
| `pruned_1of16_last` | `last` | 1 / 16 | 16 / 16 | 1 | 3.0330 | 2.0608 | −32.05% |
| `pruned_2of16_last` | `last` | 2 / 16 | 16 / 16 | 2 | 2.9787 | 2.2302 | −25.13% |
| `dup_key_1of16_first` | `first` | 1 / 16 | 16 / 16 | 0 | 2.9404 | 1.8601 | −36.74% |
| `dup_key_1of16_last` | `last` | 1 / 16 | 16 / 16 | 0 | 2.9617 | 2.0992 | −29.12% |
| `dup_key_2of16_last` *(raw, noisy)* | `last` | 2 / 16 | 16 / 16 | 0 | 3.5510 | 2.3001 | −35.23%* |
| `dup_key_2of16_last` *(clean confirm)* | `last` | 2 / 16 | 16 / 16 | 0 | 2.9505 | 2.2193 | **−24.78%** |
| `dup_key_all16_last` (100% ceiling) | `last` | 16 / 16 | 16 / 16 | 0 | 3.0035 | 4.6902 | **+56.16%** |
| `pruned_1pct` (row-rate, 100 rows) | `last` | 4 / 4 | 4 / 4 | 100 | 2.9667 | 3.1878 | +7.45% |
| `pruned_5pct` (row-rate, 500 rows) | `last` | 4 / 4 | 4 / 4 | 500 | 2.9602 | 2.9948 | +1.17% |
| `dup_key_1pct` (row-rate, 100 rows) | `last` | 4 / 4 | 4 / 4 | 0 | 2.9398 | 3.0620 | +4.16% |
| `malformed_1pct` (row-rate, 100 rows) | `last` | 4 / 4 | 4 / 4 | 0 | 2.9823 | 3.0657 | +2.80% |
| `misfit_1pct` (`None` early exit) | `last` | 4 / 4 | 0 / 0 | 0 | 0.2208 | 0.3308 | +49.85% |

*\*Raw `ctor_and_fallback.json` recorded a transient host CPU spike on `stock` during the non-ABBA `dup_key_2of16_last` run; a clean solo confirmation run measured `-24.78%`, matching `pruned_2of16_last` (`-25.13%`). See [adversarial_review.md](2026-12-26-m5-streaming-decode/adversarial_review.md).*

**Takeaway:** Batch-level fallback double-work is completely real (`+56.16%` ceiling when every batch aborts on its last row; row-level 1% rate hits 4/4 batches and adds `+2.8%` to `+7.5%`). For clean or low-fallback strict Wikidata batches (0/16 fallbacks on `c0`/`s30`), M5 dominates; for high-fallback streams (>~45–50% of batches hitting late-row aborts), streaming would lose unless fallback is finer-grained (per-row or checkpointed). The production integration decision and fallback admission strategy are left to the Genson Claude Project.

---

## 7. Frozen v2.0.0 Residuals & De-Collinearized `v2.1.0-m5` Prices

`frozen_model.json` v2.0.0 (`bf2a0b00`) was kept **strictly unmodified** (`model_modified: false`). Byte-scale factor `c0_full / c0_200 = 374,833,386 / 26,459,935 = 14.1661`.

| Metric (`c0_full` claims strict) | Frozen v2.0.0 Prediction | Measured / Byte-Scaled Actual | Residual `(pred − actual)/actual` |
|---|---:|---:|---:|
| Stock `ref` pipe `Ir` | 22,753,392,738 | 20,133,928,520 | +13.01% |
| M5 pipe `Ir` | 20,511,522,786 (−9.85% vs ref) | 11,510,569,972 (**−42.83% vs ref**) | **+78.20%** |
| Stock `ref` pipe 1T user (s) | 3.8545 | 3.4695 | +11.10% |
| M5 pipe 1T user (s) | 3.4809 (−9.69% vs ref) | 2.2999 (**−33.71% vs ref**) | **+51.35%** |

Why v2.0.0 under-predicted M5 savings by ~33pp: it had `tape_write_tok = 0.0` (collinear with `tape_lex_token`) and only priced removing `tape_write_tok` + `strict_num_reparse`, without crediting the eliminated tape-walk, slot-array sweep, and `Nullable` dispatch overhead (~`433.5M Ir` on `c0_200`) or the halved branch/icache misses.

**Appended de-collinearized `v2.1.0-m5` primitive prices** (`data/residuals_and_revised_prices.json`):

| Primitive | `Ir` | Frozen v2.0.0 `Ir` | Est. 1T ns | Basis |
|---|---:|---:|---:|---|
| `tape_lex_pure_per_byte` | 13.0876 | — | 2.1813 | `C0 / c0_200 bytes` |
| `tape_lex_pure_per_tok` | 138.4640 | — | 23.0778 | `C0 / c0_200 tokens` |
| `tape_write_tok` | 22.5101 | 0.0000 | 3.7518 | `(C1 − C0) / c0_200 tape_lex_token` (`0.3289 B/tok`) |
| `strict_num_reparse` | 81.8658 | — | 13.6446 | `(C5a − C6) / strict_num_reparse` *(slight upper bound)* |
| `strict_fits_node_structural` | 30.7850 | 49.4569 *(combined)* | 5.1309 | `((C4−C3)−(C5a−C6)) / strict_fits_node` |
| `stream_schema_guide_per_tok` | 85.0310 | — | 14.1721 | `(C2 − C0) / tokens` |
| `arrow_builder_write_per_tok` | 53.4498 | — | 8.9085 | `(C6 − C2) / tokens` (`29.4366 B/tok`) |

---

## 8. Final 39-Op Lean 4 `CostVocab` Reconciliation (`69993b0`)

All **39 operations** from `research/OP-VOCABULARY.json` (`69993b0e5fd0709099bc516da7bea94d6b5db0e0`) are mapped in `data/lean_costvocab_v39_map.json`, updating `scanKey`, `classifyScalar`, `normParseRow`, `normPruneField`, and `dupKeyMerge` with de-collinearized `v2.1.0-m5` prices (`scanKey` and `classifyScalar` share the C0 `tape_lex_pure_per_tok` upper bound, disclosed in `source` and `note`).

### 8.1 Held-Out Census Pricing (`data/lean_v39_heldout_pricing.json`, additive Layer-1 upper bounds)

| Dataset | Rows | Unique | Bytes | `left_fold` `Ir` est. | `balanced_tree` `Ir` est. | `dedup_first` `Ir` est. |
|---|---:|---:|---:|---:|---:|---:|
| `claims_parquet` | 4 | 4 | 1,174,826 | 11,498,056 | 11,498,696 | 11,498,066 |
| `labels_parquet` | 1,000 | 996 | 6,124,488 | 670,114,143 | 671,707,295 | 670,087,860 |
| `claims_fixture_json` | 1 | 1 | 6,065 | 311,032 | 311,032 | 311,035 |
| `claims_fixture_x4_jsonl` | 4 | 4 | 1,174,826 | 11,498,056 | 11,498,696 | 11,498,066 |
| `prune_sensors_jsonl` | 3 | 3 | 258 | 64,365 | 64,365 | 64,372 |
| `chunk_ddminv2_reduced_jsonl` | 3 | 3 | 8,308 | 231,700 | 231,700 | 231,708 |
| `chunk_x750_t30_rewritten_jsonl` | 1 | 1 | 588 | 125,205 | 125,205 | 125,207 |
| `x1818_L12_jsonl` | 1 | 1 | 1,419,022 | 13,087,202 | 13,087,202 | 13,087,205 |

### 8.2 Explicit Scope Boundaries, Layer-2 Gaps & Live Divergences

Optimization equivalence claims are **strictly restricted** to the verified `ArrowPlan` ↔ `StreamPlan` domain (normalisation into Arrow given an already-inferred Avro schema, with all `Abort`s delegating to `ArrowPlan`). No claim of full end-to-end equivalence is made over incomplete Layer-2 schema-inference steps. The following remain explicitly preserved outside `ReferenceTracedEngine` (and are kept separate from performance comparisons):

1. **Layer-2 gap:** Anonymous scalar promotion on array items (`prune_sensors_jsonl` default config).
2. **Layer-2 gap:** All-array map-value unification via `check_unifiable_item_schemas` (`wikidata_claims` `P813`/`P31`/`P500`/`P248`).
3. **Layer-2 gap:** `map_threshold == 0` empty-object map conversion on `"labels": {}`.
4. **Live divergence (CE8):** `force_field_types={"m":"map"}` with `no_unify={"b"}` on `[{"m":{"a":1}},{"m":{"b":1.5}}]` emits `additionalProperties: {type: "string"}` at `GENSON_PARALLEL=0` vs `{type: "number"}` at `GENSON_PARALLEL=1`.
5. **Live divergence (CE1):** `infer_json_schema_from_strings` keyword order reorders `properties`/`required` before `type` even at `GENSON_PARALLEL=0` due to `absorb`.

---

## 9. Independent Adversarial Review

Audited by an independent `research` subagent — verdict: **PASS WITH MINOR NOTES** (zero `CRITICAL` / `HIGH` defects). All findings, recomputed checks, and resolutions are recorded in [adversarial_review.md](2026-12-26-m5-streaming-decode/adversarial_review.md).

---

## 10. Reproducible Commands

```bash
# 1. Build the three distinct release binaries
CARGO_TARGET_DIR=/tmp/m5-target-release cargo build --release -p genson-core --example m5_bench --features avro,parquet,m5-stream
CARGO_TARGET_DIR=/tmp/m5-target-cg CARGO_PROFILE_RELEASE_DEBUG=true CARGO_PROFILE_RELEASE_STRIP=none cargo build --release -p genson-core --example m5_bench --features avro,parquet,m5-stream
CARGO_TARGET_DIR=/tmp/m5-target-alloc cargo build --release -p genson-core --example m5_bench --features avro,parquet,m5-stream,alloc-stats

# 2. Run parity + solo measurements
python3 docs/journal/2026-12-26-m5-streaming-decode/scripts/run_m5_experiment.py --phase parity
python3 docs/journal/2026-12-26-m5-streaming-decode/scripts/run_m5_experiment.py --phase callgrind
python3 docs/journal/2026-12-26-m5-streaming-decode/scripts/run_m5_experiment.py --phase allocs
for part in c0_abba c0_ladder s30_abba s30_ladder; do
  python3 docs/journal/2026-12-26-m5-streaming-decode/scripts/run_m5_experiment.py --phase abba --abba-part "$part"
done
python3 docs/journal/2026-12-26-m5-streaming-decode/scripts/run_m5_experiment.py --phase rss
python3 docs/journal/2026-12-26-m5-streaming-decode/scripts/run_m5_experiment.py --phase ctor_fallback

# 3. Analyze receipts vs frozen v2.0.0 and 39-op Lean CostVocab
python3 docs/journal/2026-12-26-m5-streaming-decode/scripts/analyze_m5.py

# 4. Unit tests & safety/isolation checks
! grep -n "unsafe" genson-core/src/normalise/stream.rs
cargo test -p genson-core --features avro,parquet --lib
cargo test -p genson-core --features avro,parquet,m5-stream --lib
git diff 7b97888a734f96d6ccd568a9b6c2d59821e59be3 -- polars-genson-py genson-cli Cargo.lock .github
```
