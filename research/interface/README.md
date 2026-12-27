# Stage 2: Compiled-Core Audit, Frozen `v2.1.0-cfar` Interface & Blind Validation Audit

Independent CFAR performance interface for unmodified `genson-core 1.4.1` (`7b97888a734f96d6ccd568a9b6c2d59821e59be3`). **Zero wall-time regression fits and zero corpus-dependent coefficients**: every constant comes strictly from standalone VM hardware probes, `llvm-mca-18` compiled-core analysis, Haswell architectural constants, or the `kernel_trace` dependency model.

## 1. Frozen `v2.1.0-cfar` Constants & Integrity (`freeze_receipt.json`)

All 5 SHA-256 hashes in [`freeze_receipt.json`](freeze_receipt.json) remained bit-for-bit intact across both the blind validation run and the corrected calibration re-run:

| Constant | Value | Provenance |
|---|---:|---|
| `ghz` | `2.4587` | Quiet-CPU `distillate probe` (`research/distillate/results/probe-vm.json`) |
| `l1_cyc` / `l2_cyc` / `l3_cyc` / `dram_cyc` | `4.91` / `14.56` / `18.69` / `286.6` | Quiet-CPU random 4 KiB-page chase (1T) |
| `branch_mispredict_cyc` | `16.0` | Haswell architectural constant (`research/projectors/src/core_model.rs`) |
| `mlp_kernel` | `3.38` | `research/distillate/results/kernel_c0_claims.latency.txt` |
| `rayon_barrier_us` | `16.0` | `probe-vm.tsv:rayon.S=0MB` |
| `smt_eff_2t` / `smt_eff_4t` | `1.0020` / `0.9781` | `probe-smt-alloc.json` (pure ALU scales 3.91x at 4T; cache/BW contends, ALU does not) |
| `alloc_ns_1t` / `alloc_ns_4t` | `17.55` / `19.24` | `probe-smt-alloc.json` (`MiMalloc` 64B/256B mean) |
| `drop_ns_per_mb` / `minflt_us` | `118.2` / `182.43` | Quiet-CPU `probe-vm.json` (`64MB` THP 2 MiB faults) |
| `ipc_comp_pipe` (`f_audit`, `ipc_mca`) | `3.2097` (`0.3107`, `2.2314`) | `results/core_audit.json` (`llvm-mca-18` + 4-wide dispatch) |
| `ipc_comp_infer` (`f_audit`, `ipc_mca`) | `3.8113` (`0.0437`, `1.8760`) | `results/core_audit.json` (10-row interned trace + 4-wide dispatch) |

Prediction equations (`evaluate_interface.py`, **no double-counting** of branch or allocator instructions):
- `t_core = (Ir / ipc_comp) / (ghz * 1e6)`
- `t_branch = ((Bcm + Bim) * 16.0) / (ghz * 1e6)`
- `t_cache = (max(0, D1m - DLm) * l2_cyc + DLm * l3_cyc) / (mlp_kernel * ghz * 1e6)`
- `pred_1t_ms = max(t_core + t_branch, t_cache) + t_fault` (OoO roofline overlap)
- `pred_4t_hw_ms = pred_1t_ms * (f_ser + f_par * imb_4t / (4 * smt_eff_4t)) + n_par * 0.016`
- `pred_{2,4}t_scale_ms = actual_1t_ms * (f_ser + f_par * imb_{2,4}t / ({2,4} * smt_eff_{2,4}t)) + n_par * 0.016`
- `t_alloc_attr_ms` (`allocs * alloc_ns / 1e6`) is reported strictly as an attribution column, never added on top of `t_core`.

## 2. Compiled-Core Hot-Loop Audit (`results/core_audit.{tsv,txt,json}`)

Audited via `projectors core --cpu haswell --branch-probs bp.{pipe,infer}.txt` on unmodified `7b97888` `cost_bench`:

- **`Decoder::put` loop 0**: `20.8 insns/iter`, `mca=5.58 cyc`, **`branch=5.76 cyc` (0.35 mispredicts/iter)**, `est=10.96 cyc` (`IPC=1.90`); **branch-mispredict bound**. Accounts for `90,806` `Bim` (`83.3%` of all `c0_claims_pipe` indirect mispredicts).
- **`Decoder::slots_of` loop 0**: `77.1 insns/iter`, `mca=46.77 cyc` (`mca_alias=121.14 cyc`), **`30 rsp loads, 5 rsp stores` (heavy register spilling)**, `2 cross / 3 same reloads`, `branch=11.52 cyc`.
- **`Lexer<Tape>::string` loop 0**: `18.0 insns/iter`, `mca=4.52 cyc`, **`branch=5.76 cyc` (0.36 mispredicts/iter)**, `est=10.26 cyc`.
- **`SchemaNode::to_schema` loop 0**: `29.8 insns/iter`, `mca=21.37 cyc`, **`18 rsp loads, 3 rsp stores`**, `2 cross reloads`.
- **`prepare_json_bytes` loop 0**: `18.0 insns/iter`, `mca=4.52 cyc`, `IPC=3.98` (front-end dispatch bound).

## 3. Original vs Corrected Calibration Scores (Zero Refitting)

Preserved C2a calibration (`results/cal_results_original_stale_cache.{tsv,json}`) accidentally reused a stale `--limit 50` `cg.iface.cal_syn_wide_infer.out` after `manifest.json` raised `cg_limit` to `200`. Adding [`cg_cache_valid`](evaluate_interface.py) (provenance hygiene only) and regenerating ONLY that cache without touching frozen constants:

| Metric (`n=8` cal) | Orig (stale 50-row) P50 / Max | Corrected (200-row) P50 / Max | Corrected Median Signed |
|---|---:|---:|---:|
| `err_1t_hw` | `15.38%` / `81.50%` | **`15.60%` / `27.50%`** | `+3.01%` |
| `err_4t_hw` | `27.26%` / `88.68%` | **`27.67%` / `52.97%`** | `-10.14%` |
| `err_2t_scale` | `7.13%` / `11.91%` | **`7.95%` / `14.92%`** | `-7.95%` |
| `err_4t_scale` | `17.31%` / `47.04%` | **`13.87%` / `48.46%`** | `-13.87%` |

`cal_syn_wide_infer` alone moved from **`-81.50% → -27.50%`** (1T HW), **`-88.68% → -39.49%`** (4T HW), and **`-38.97% → -16.56%`** (4T scale). `cal_c0_labels_infer` (`-52.97%` 4T HW, `-48.46%` 4T scale) reflects a transient KVM wall spike (`actual 4T = 147.1 ms > 2T = 130.8 ms`; `purge_default` ran in `94.2 ms`).

## 4. Blind Unseen Validation (`results/val_results.{tsv,json}` & `results/validation_audit.md`)

Run completely **blind** against untouched `v2.1.0-cfar` across 8 genuinely unseen workloads (`s30`, `r50`, `r90`, `pp_claims_200`, `b1_syn_*`):

| Stratum | Metric | `n` | P50 Abs | P75 Abs | P90 Abs | Max Abs | Median Signed | Worst Outlier |
|---|---|---:|---:|---:|---:|---:|---:|---|
| `all_8` | `err_1t_hw` | 8 | `45.19%` | `122.72%` | `317.88%` | `394.98%` | `+45.19%` | `val_r50_desc_pipe` (`+394.98%`) |
| `all_8` | `err_4t_hw` | 8 | `43.60%` | `95.27%` | `224.98%` | `434.29%` | `+30.70%` | `val_r50_desc_pipe` (`+434.29%`) |
| `all_8` | `err_2t_scale` | 8 | **`5.55%`** | `12.86%` | `24.12%` | `31.34%` | `-2.66%` | `val_r90_sitelinks_infer` (`-31.34%`) |
| `all_8` | `err_4t_scale` | 8 | **`15.38%`** | `29.50%` | `38.96%` | `39.72%` | `-1.27%` | `val_r90_sitelinks_infer` (`-39.72%`) |
| `nontrivial_ge_50ms` | `err_1t_hw` | 4 | `45.19%` | `59.58%` | `65.04%` | `68.68%` | `+45.19%` | `val_s30_claims_pipe` (`+68.68%`) |
| `nontrivial_ge_50ms` | `err_4t_hw` | 4 | `36.08%` | `64.46%` | `74.94%` | `81.93%` | `+28.50%` | `val_s30_claims_pipe` (`+81.93%`) |
| `nontrivial_ge_50ms` | `err_2t_scale` | 4 | **`3.72%`** | `8.46%` | `16.00%` | `21.02%` | `-2.04%` | `val_b1_compact_pipe` (`+21.02%`) |
| `nontrivial_ge_50ms` | `err_4t_scale` | 4 | **`15.09%`** | `23.35%` | `25.21%` | `26.45%` | `+4.60%` | `val_b1_compact_pipe` (`-26.45%`) |

See [`results/validation_audit.md`](results/validation_audit.md) for the complete 8-row per-workload table (absolute ms, speedups, `f_ser`, `imb_4t`, allocation churn, and read-only diagnostics).

## 5. Honest Residual Diagnosis & Intermediate Charges

1. **Callgrind toy branch predictor over-penalty (`Bcm + Bim`)**: Across `s30_claims_*` and `b1_compact_pipe`, `t_branch` equals **50–55% of `t_core`**, whereas real Haswell TAGE/ITTAGE predicts much better. Read-only diagnostic (zero refitting):
   - `val_s30_claims_pipe`: core-only `+12.7%` vs core+br **`+68.7%`**
   - `val_s30_claims_infer`: core-only `+0.8%` vs core+br **`+56.5%`**
   - `val_b1_compact_pipe`: core-only `-12.1%` vs core+br **`+33.8%`**
2. **Small-slice skew & fixed-cost scaling**:
   - `val_r50_desc_{infer,pipe}` (`+285%`/`+395%`): 20-row slice averaged `138 B/row` vs full `290 B/row` (`0.48x`), amplifying fixed per-call Parquet/setup instructions by ~20x.
   - `val_r90_sitelinks_infer` (`+19.0%` 1T, `-39.7%` 4T sc): `111 B/row` vs full `36 B/row` (`3.10x`), sitting at the sub-4 ms Rayon/process floor (`actual 4T = 2.0 ms`).
3. **Working sets >45 MiB L3 (`val_pp_claims_infer`)**: Only large negative outlier (`-29.3%` 1T, `-44.1%` core-only); `324.8 MiB` peak live (`540.0 MiB` alloc churn) spills 7x past the 45 MiB L3, confirming unloaded L3/DRAM underestimation.
4. **Massive allocator churn & `mimalloc` purge tax (`results/stage_attribution.tsv`, `results/purge_delta.tsv`)**:
   - `cal_c0_sitelinks_infer`: `3,938.7 MiB` alloc churn (`143.8x` raw JSON, `55.6 MiB` peak live).
   - `val_r90_sitelinks_infer`: `4.2 MiB` alloc churn (`113.1x` raw JSON, `0.5 MiB` peak live).
   - `cal_c0_claims_pipe`: `3,049.1 MiB` alloc churn (`8.5x` raw JSON, `1,489.6 MiB` peak live).
   - Default `MIMALLOC_PURGE_DELAY` vs `-1` adds **`+267.6 ms (+48.2%)`** on `val_s30_claims_pipe`, **`+320.8 ms (+27.7%)`** on `cal_c0_claims_pipe`, **`+264.6 ms (+25.7%)`** on `cal_c0_claims_nonstrict`, and **`+40.3 ms (+8.2%)`** on `val_pp_claims_infer` (vs `-3.4%` to `+1.2%` on `c0`/`s30` `infer`).

## 6. Reproducible Commands

```bash
python3 research/interface/core_audit.py --from-tsv
python3 research/interface/evaluate_interface.py --split cal
python3 research/interface/evaluate_interface.py --split val
python3 research/interface/audit_validation.py
```

Note: `evaluate_interface.py` verifies `freeze_receipt.json` SHA-256 on startup and enforces [`cg_cache_valid`](evaluate_interface.py) before reusing any Callgrind trace. Raw binary traces live under `/tmp/genson-cfar-logs/` and are excluded from git.
