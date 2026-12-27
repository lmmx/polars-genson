# Stage 2 Independent Validation Audit (`v2.1.0-cfar`)

Freeze integrity: **5/5 SHA-256 checks passed** (`frozen_physics_sha256=6f5fdbb7fcb0ec39…`, `manifest_sha256=e0a3c1fa1cc72ec3…`). Zero refitting performed.

## 1. Original vs Corrected Calibration Scores (Stale 50-Row `cal_syn_wide_infer` Cache Fix)

C2a's calibration run reused a stale 50-row `cg.iface.cal_syn_wide_infer.out` after `manifest.json` raised `cg_limit` to `200`. Fixing ONLY cache provenance hygiene (zero model or constant edits):

| Workload | Orig 1T Err | Corr 1T Err | Orig 4T HW Err | Corr 4T HW Err | Orig 4T Scale Err | Corr 4T Scale Err |
|---|---:|---:|---:|---:|---:|---:|
| `cal_c0_claims_pipe` | +17.01% | +15.71% | +33.74% | +25.74% | +14.30% | +8.68% |
| `cal_c0_claims_nonstrict` | +4.57% | +8.42% | +17.71% | +16.89% | +12.57% | +7.82% |
| `cal_c0_claims_infer` | +17.06% | +27.45% | +30.27% | +14.34% | +11.28% | -10.29% |
| `cal_c0_sitelinks_infer` | -13.75% | -15.48% | -24.25% | -29.61% | -12.18% | -16.72% |
| `cal_c0_labels_infer` | -12.46% | -8.76% | -53.64% | -52.97% | -47.04% | -48.46% |
| `cal_c0_labels_pipe` | -13.21% | -2.40% | +4.44% | -32.79% | +20.32% | -31.14% |
| `cal_syn_narrow_infer` | +20.77% | +23.10% | -22.17% | +9.32% | -35.55% | -11.18% |
| `cal_syn_wide_infer` | -81.50% | -27.50% | -88.68% | -39.49% | -38.97% | -16.56% |

| Calibration Summary | P50 Abs | P75 Abs | Max Abs | Median Signed | Worst |
|---|---:|---:|---:|---:|---|
| Orig (stale 50-row) `err_1t_hw` | 15.38% | 17.99% | 81.50% | -3.95% | `cal_syn_wide_infer` (-81.50%) |
| Orig (stale 50-row) `err_4t_hw` | 27.26% | 38.72% | 88.68% | -8.87% | `cal_syn_wide_infer` (-88.68%) |
| Orig (stale 50-row) `err_2t_scale` | 7.13% | 10.40% | 11.91% | -4.43% | `cal_syn_narrow_infer` (-11.91%) |
| Orig (stale 50-row) `err_4t_scale` | 17.31% | 36.41% | 47.04% | -0.45% | `cal_c0_labels_infer` (-47.04%) |
| Corrected (200-row) `err_1t_hw` | 15.60% | 24.19% | 27.50% | +3.01% | `cal_syn_wide_infer` (-27.50%) |
| Corrected (200-row) `err_4t_hw` | 27.67% | 34.47% | 52.97% | -10.14% | `cal_c0_labels_infer` (-52.97%) |
| Corrected (200-row) `err_2t_scale` | 7.95% | 14.70% | 14.92% | -7.95% | `cal_c0_claims_pipe` (-14.92%) |
| Corrected (200-row) `err_4t_scale` | 13.87% | 20.32% | 48.46% | -13.87% | `cal_c0_labels_infer` (-48.46%) |

## 2. Full Per-Workload Blind Unseen Validation (All 8 Workloads)

| Workload | Family | 1T Act (ms) | 1T Pred HW | 1T Err (ms / %) | 2T Act | 2T Pred Sc | 2T Err | 4T Act | 4T Pred HW (Err) | 4T Pred Sc (Err) | Speedup Act/Pred | `f_ser` | `imb_4t` | Alloc MB (Peak / Ratio) |
|---|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| `val_s30_claims_pipe` | pipe | 2000.2 | 3374.0 | +1373.7 / +68.7% | 1178.1 | 1140.7 | -3.2% | 555.2 | 1010.1 (+81.9%) | 598.9 (+7.9%) | 3.60x / 3.34x | 0.039 | 1.061 | 1640.9 (829.5 / 8.1x) |
| `val_s30_claims_infer` | infer | 861.6 | 1348.8 | +487.2 / +56.5% | 466.4 | 446.5 | -4.3% | 247.1 | 392.0 (+58.6%) | 250.4 (+1.3%) | 3.49x / 3.44x | 0.010 | 1.110 | 34.8 (212.9 / 0.2x) |
| `val_r50_desc_infer` | infer | 9.9 | 38.1 | +28.2 / +284.8% | 5.9 | 5.8 | -2.1% | 5.1 | 12.1 (+135.3%) | 3.1 (-38.6%) | 1.93x / 3.15x | 0.071 | 1.033 | 5.0 (3.8 / 2.6x) |
| `val_r50_desc_pipe` | pipe | 11.3 | 56.1 | +44.8 / +395.0% | 6.5 | 7.2 | +10.1% | 5.1 | 27.4 (+434.3%) | 5.6 (+8.4%) | 2.21x / 2.04x | 0.194 | 1.424 | 14.9 (6.5 / 7.7x) |
| `val_r90_sitelinks_infer` | infer | 3.5 | 4.2 | +0.7 / +19.0% | 2.8 | 1.9 | -31.3% | 2.0 | 1.4 (-28.6%) | 1.2 (-39.7%) | 1.76x / 2.91x | 0.046 | 1.181 | 4.2 (0.5 / 113.1x) |
| `val_pp_claims_infer` | infer | 854.0 | 603.8 | -250.2 / -29.3% | 675.6 | 669.4 | -0.9% | 492.6 | 426.0 (-13.5%) | 602.6 (+22.3%) | 1.73x / 1.42x | 0.566 | 1.259 | 540.0 (324.8 / 5.8x) |
| `val_b1_compact_pipe` | pipe | 54.1 | 72.4 | +18.3 / +33.8% | 27.5 | 33.3 | +21.0% | 22.3 | 21.9 (-1.6%) | 16.4 (-26.4%) | 2.43x / 3.30x | 0.008 | 1.160 | 15.1 (7.0 / 5.2x) |
| `val_b1_nested_infer` | infer | 33.8 | 36.1 | +2.3 / +6.9% | 18.3 | 17.0 | -6.8% | 9.8 | 10.1 (+2.8%) | 9.4 (-3.9%) | 3.44x / 3.58x | 0.003 | 1.082 | 0.7 (5.7 / 0.1x) |

## 3. Stratified Blind Validation Distributions

| Stratum | Metric | `n` | P50 Abs | P75 Abs | P90 Abs | Max Abs | Median Signed | Mean Signed | Worst |
|---|---|---:|---:|---:|---:|---:|---:|---:|---|
| `all_8` | `err_1t_hw` | 8 | 45.19% | 122.72% | 317.88% | 394.98% | +45.19% | +104.44% | `val_r50_desc_pipe` (+394.98%) |
| `all_8` | `err_4t_hw` | 8 | 43.60% | 95.27% | 224.98% | 434.29% | +30.70% | +83.65% | `val_r50_desc_pipe` (+434.29%) |
| `all_8` | `err_2t_scale` | 8 | 5.55% | 12.86% | 24.12% | 31.34% | -2.66% | -2.19% | `val_r90_sitelinks_infer` (-31.34%) |
| `all_8` | `err_4t_scale` | 8 | 15.38% | 29.50% | 38.96% | 39.72% | -1.27% | -8.59% | `val_r90_sitelinks_infer` (-39.72%) |
| `nontrivial_ge_50ms` | `err_1t_hw` | 4 | 45.19% | 59.58% | 65.04% | 68.68% | +45.19% | +32.44% | `val_s30_claims_pipe` (+68.68%) |
| `nontrivial_ge_50ms` | `err_4t_hw` | 4 | 36.08% | 64.46% | 74.94% | 81.93% | +28.50% | +31.35% | `val_s30_claims_pipe` (+81.93%) |
| `nontrivial_ge_50ms` | `err_2t_scale` | 4 | 3.72% | 8.46% | 16.00% | 21.02% | -2.04% | +3.17% | `val_b1_compact_pipe` (+21.02%) |
| `nontrivial_ge_50ms` | `err_4t_scale` | 4 | 15.09% | 23.35% | 25.21% | 26.45% | +4.60% | +1.27% | `val_b1_compact_pipe` (-26.45%) |
| `pipe` | `err_1t_hw` | 3 | 68.68% | 231.83% | 329.72% | 394.98% | +68.68% | +165.83% | `val_r50_desc_pipe` (+394.98%) |
| `pipe` | `err_4t_hw` | 3 | 81.93% | 258.11% | 363.82% | 434.29% | +81.93% | +171.53% | `val_r50_desc_pipe` (+434.29%) |
| `pipe` | `err_2t_scale` | 3 | 10.14% | 15.58% | 18.84% | 21.02% | +10.14% | +9.33% | `val_b1_compact_pipe` (+21.02%) |
| `pipe` | `err_4t_scale` | 3 | 8.44% | 17.45% | 22.85% | 26.45% | +7.86% | -3.38% | `val_b1_compact_pipe` (-26.45%) |
| `infer` | `err_1t_hw` | 5 | 29.30% | 56.55% | 193.52% | 284.84% | +19.01% | +67.61% | `val_r50_desc_infer` (+284.84%) |
| `infer` | `err_4t_hw` | 5 | 28.57% | 58.63% | 104.61% | 135.27% | +2.76% | +30.91% | `val_r50_desc_infer` (+135.27%) |
| `infer` | `err_2t_scale` | 5 | 4.27% | 6.83% | 21.54% | 31.34% | -4.27% | -9.10% | `val_r90_sitelinks_infer` (-31.34%) |
| `infer` | `err_4t_scale` | 5 | 22.32% | 38.64% | 39.29% | 39.72% | -3.89% | -11.72% | `val_r90_sitelinks_infer` (-39.72%) |

## 4. Mechanism-Level Diagnostic Audit (Read-Only, Zero Refitting)

| Workload | `cg` B/row | `full` B/row | Ratio | `br_cond` ms | `br_ind` ms | `br/core` | Err Core-Only | Err Core+Cond | Err Core+All | Unattr 4T ms | Primary Root Cause(s) |
|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---|
| `val_s30_claims_pipe` | 24644 | 29101 | 0.85x | 893.0 | 227.0 | 50% | +12.7% | +57.3% | +68.7% | +26.59 | Callgrind toy BTB/predictor over-penalty: br=1120.0ms (cond=893.0, ind=227.0) = 50% of core; core-only err=+12.7% vs core+br=+68.7% |
| `val_s30_claims_infer` | 24178 | 29101 | 0.83x | 454.2 | 26.6 | 55% | +0.8% | +53.5% | +56.5% | -30.44 | Callgrind toy BTB/predictor over-penalty: br=480.8ms (cond=454.2, ind=26.6) = 55% of core; core-only err=+0.7% vs core+br=+56.5% |
| `val_r50_desc_infer` | 138 | 290 | 0.47x | 17.0 | 2.0 | 99% | +93.0% | +264.9% | +284.8% | +1.31 | sub-15ms fixed Rayon/startup floor (act_1t=9.9ms, unattr_4t=+1.31ms); slice skew: cg_bytes/row=138 vs full_bytes/row=290 (0.48x); Callgrind toy BTB/predictor over-penalty: br=19.0ms (cond=17.0, ind=2.0) = 99% of core; core-only err=+93.0% vs core+br=+284.8% |
| `val_r50_desc_pipe` | 138 | 290 | 0.47x | 19.9 | 6.1 | 86% | +165.8% | +341.3% | +395.0% | -0.24 | sub-15ms fixed Rayon/startup floor (act_1t=11.3ms, unattr_4t=-0.24ms); slice skew: cg_bytes/row=138 vs full_bytes/row=290 (0.48x); Callgrind toy BTB/predictor over-penalty: br=26.0ms (cond=19.9, ind=6.1) = 86% of core; core-only err=+165.8% vs core+br=+395.0% |
| `val_r90_sitelinks_infer` | 111 | 36 | 3.10x | 1.5 | 0.3 | 71% | -30.3% | +11.3% | +19.0% | +0.09 | sub-15ms fixed Rayon/startup floor (act_1t=3.5ms, unattr_4t=+0.09ms); slice skew: cg_bytes/row=111 vs full_bytes/row=36 (3.10x); Callgrind toy BTB/predictor over-penalty: br=1.7ms (cond=1.5, ind=0.3) = 71% of core; core-only err=-30.3% vs core+br=+19.0% |
| `val_pp_claims_infer` | 2553051 | 3229291 | 0.79x | 117.3 | 9.0 | 26% | -44.1% | -30.4% | -29.3% | -124.94 | slice skew: cg_bytes/row=2553051 vs full_bytes/row=3229291 (0.79x); working set >45 MiB L3 (324.8 MiB peak live, 540.0 MiB alloc churn): unloaded L3/DRAM underestimation |
| `val_b1_compact_pipe` | 56 | 61 | 0.92x | 15.8 | 9.0 | 52% | -12.1% | +17.1% | +33.8% | -4.94 | Callgrind toy BTB/predictor over-penalty: br=24.8ms (cond=15.8, ind=9.0) = 52% of core; core-only err=-12.1% vs core+br=+33.8%; 4T scaling residual: actual speedup 2.43x vs pred 3.30x (f_ser=0.008, imb_4t=1.160) |
| `val_b1_nested_infer` | 657 | 643 | 1.02x | 11.7 | 1.1 | 55% | -31.1% | +3.5% | +6.9% | +1.23 | within ±25% |
