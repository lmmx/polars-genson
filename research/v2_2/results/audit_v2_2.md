# CFAR v2.2 Independent Adversarial Audit

**Overall PASS:** `False`

## Integrity Checks
- v2.1.0-cfar `freeze_receipt.json` hashes intact: `True` (5 checked)
- v2.2 `freeze_receipt_v2_2.json` hashes intact: `True` (12 checked)
- Protected paths untouched vs `c23c66a`: `True`
- Zero calibration leakage into forbidden corpora: `True`
- Commit order (`T0 -> T3 -> T4`, split unmodified after T0): `True` (T0=`9748048e7885`, T3=`50c8aae95d79`, T4=`None`)

## Gate Scorecards
- Gate 1 Distillate Fidelity: `True` (5 anchors)
- Gate 2 Core+Branch: `True` (HSW all18=7.17%, ho16=8.41%)
- Gate 2 Mem/Alloc/Purge: `True` (all=2.45%, cache=1.17%)
- Gate 2 Size Ladders Ir Scale-Inv: `True` (med=4.73%)

### Gate 3: Composed Unseen (`val_v2_2`, 14 workloads)
- Pass: `False`
- 1T abs err: med=`22.54%` (<=15%), P75=`29.46%`, P90=`35.85%`, max=`51.06%`, bias=`+11.11%`, CI95 cov=`50.0%`
- 4T abs err: med=`14.48%` (<=15%), P75=`25.08%`, P90=`35.33%`, max=`41.06%`, bias=`-10.3%`, CI95 cov=`57.1%`
- 2T scaling err: med=`12.62%` (<=10%), P90=`26.98%`, max=`43.71%`, bias=`-11.47%`
- 4T scaling err: med=`23.37%` (<=10%), P90=`54.43%`, max=`85.17%`, bias=`-19.09%`

### Gate 4: Paired Mechanism Deltas (`pair_01..pair_10`)
- Pass: `False`
- Raw scorecard: `{"pass": false, "noise_band_pct": 5.0, "n_pairs": 10, "outside_noise_band_ordering_acc_pct": 100.0, "non_abstained_outside_noise_total": 13, "non_abstained_outside_noise_ok": 13, "all_outside_noise_sign_acc_pct": 82.35, "all_outside_noise_total": 17, "known_losers_sign_loss_pct": 83.33, "known_losers_outside_noise_stop_pct": 66.67, "known_losers_detail": [{"id": "pair_04_m1_early_strict_fallback_r10_desc_infer", "threads": "1t", "pred_delta_pct": 0.02, "act_delta_pct": -5.99, "decision": "INCONCLUSIVE: MEASURE", "no_go_and_pos": true}, {"id": "pair_04_m1_early_strict_fallback_r10_desc_infer", "threads": "4t", "pred_delta_pct": 0.0, "act_delta_pct": -25.18, "decision": "INCONCLUSIVE: MEASURE", "no_go_and_pos": false}, {"id": "pair_05_m1_early_late_incompat_fallback_infer", "threads": "1t", "pred_delta_pct": 1.99, "act_delta_pct": 6.71, "decision": "INCONCLUSIVE: MEASURE", "no_go_and_pos": true}, {"id": "pair_05_m1_early_late_incompat_fallback_infer", "threads": "4t", "pred_delta_pct": 2.35, "act_delta_pct": -18.73, "decision": "INCONCLUSIVE: MEASURE", "no_go_and_pos": true}, {"id": "pair_07_m5_stream_fallback_r10_claims_pipe", "threads": "1t", "pred_delta_pct": 30.07, "act_delta_pct": 8.13, "decision": "STOP (PREDICTED LOSS)", "no_go_and_pos": true}, {"id": "pair_07_m5_stream_fallback_r10_claims_pipe", "threads": "4t", "pred_delta_pct": 30.06, "act_delta_pct": 33.41, "decision": "STOP (PREDICTED LOSS)", "no_go_and_pos": true}], "pair_10_purge_contrast_pass": true, "abstention_count": 5, "hash_parity_all_pass": true}`

## Measurement Limitation
- KVM guest returns ENOENT on perf_event_open hardware events; rdtscp/wall/getrusage used instead.
