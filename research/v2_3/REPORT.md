# CFAR 2.3 reserve readout

**Research verdict.** The recorder recovers merge and scheduling work on
matched routes. The new XL draw met the four numerical thresholds. The
21 real reserve workloads missed all four aggregate prediction targets.
The two paired controls were easy to order but difficult to price. Do not
use this checkpoint for a production decision.

## Evidence and scope

The [8c359c3 journal](https://github.com/lmmx/polars-genson/blob/8c359c3/docs/journal/2026-12-28-cfar-v2-2-projector-calibration-and-validation.md)
identified the XL failure. The executable baseline is its research T4
29822a6. The [diagnosis](diagnosis.md) and [28 route records](receipts/routes.json)
precede recalibration. In particular the switch at ten strings and the
task block divisor 4P are independent. On the four-row XL sample, switching
routes recovered 69.15M merge instructions with the same output hash.

| Checkpoint | Evidence |
|---|---|
| d7a6b54 | Three pinned CFAR reserves, extra seed, controls and gates |
| cfd8bd0 | Counterfactual runs and window accounting, before prices |
| 1f0f5ee | Pushed code, [independent component calibration](receipts/probes.json), [freeze](freeze.json), before reserve checkout |
| 9c83140 | Pushed [forecasts](results/predictions.json) before full timing |
| 28301bb | [Uninstrumented timings](results/actual.json) and [scorecard](results/report.json) |

The published data branch was cloned without checkout. Its README and
checksums supplied metadata. The only calibration chunk was c0. Generation
of the XL reserve used a distinct seed on the same underlying fixture pool.
The new data are now spent. There was no post-opening model change.
The independent AMD guest calibration uses native component service times
and simulated instruction counts. This differs from the historical
Haswell projector, so cross-machine error differences cannot isolate the
effect of the repair. [Build and replay instructions](README.md) include
the measurement limitations.

## Prediction errors

Each real chunk contributes seven workloads. The table uses absolute
percentage errors, with signed medians in the bias column. Scaling compares
predicted and actual T(p)/T(1), removing the absolute 1T error. The separate
XL row is excluded from these aggregates. Values use all observations,
including warm-run spikes. Raw nine-run vectors, wall medians and IQRs
are in the linked receipts.

| Real reserve, n=21 | Median | P75 | P90 | Max | Bias | Target |
|---|---:|---:|---:|---:|---:|---|
| 1T wall | 17.86 | 30.51 | 55.06 | 81.82 | +17.86 | ≤15 missed |
| 2T wall | 11.76 | 17.50 | 26.21 | 53.61 | −5.65 | descriptive |
| 4T wall | 19.44 | 30.06 | 38.35 | 97.69 | −11.93 | ≤15 missed |
| 2T scale | 16.98 | 26.80 | 34.22 | 40.41 | −16.98 | ≤10 missed |
| 4T scale | 22.98 | 33.49 | 42.29 | 67.87 | −22.98 | ≤10 missed |

| Chunk median absolute error (%) | Wall 1T | Wall 2T | Wall 4T | Scale 2T | Scale 4T |
|---|---:|---:|---:|---:|---:|
| s10 | 18.83 | 15.33 | 19.44 | 9.01 | 22.98 |
| s50 | 18.05 | 11.76 | 20.79 | 24.52 | 26.64 |
| r30 | 15.06 | 10.14 | 18.32 | 15.52 | 13.22 |

**Separate XL draw.** Seed 23091 yielded 120 rows and 148,298,600 JSON bytes.
The [trace](results/xl.json) used 16 and 32 strings with mean-byte skew
+0.026% and +0.199%, 16 row tasks at 4T on each slice, 193.50M and 224.27M
merge Ir, and a projected serial work share of 31.89%.

| Threads | Forecast ms | Observed ms | IQR ms | Wall error | Scale error |
|---|---:|---:|---:|---:|---:|
| 1 | 686.790 | 643.053 | 83.370 | +6.80% | — |
| 2 | 464.936 | 464.865 | 57.105 | +0.02% | −6.35% |
| 4 | 374.166 | 340.432 | 22.454 | +9.91% | +2.91% |

## Decision coverage and magnitude

The six cold-to-known schema comparisons were GO. The six comparisons
disabling parallel inference were STOP. Each measured delta was outside
5%. All twelve output hashes matched at equal thread counts. The bare and
instrumented drivers also agreed on all 66 workload/thread checks. Hash
checks do not establish formal equivalence.

| Evidence | Decided / eligible | Abstentions | Correct / decided | Raw signs |
|---|---:|---:|---:|---:|
| New controls, all and outside 5% | 12/12 | 0 | 12/12 | 12/12 |
| Frozen v2.2, all | 15/20 | 5 | 14/15 | 15/20 |
| Frozen v2.2, outside 5% | 13/17 | 4 | 13/13 | 14/17 |

**Magnitude error is separate.** Across all new controls, median absolute
delta error was 25.95 percentage points, P90 189.16 and maximum 452.92.
Median error was 4.92 points for schema reuse and 146.87 for disabling
parallel inference. Only 8/12 actual deltas fell inside the heuristic
paired intervals. The largest miss was s50 labels 4T at +1399.56% predicted
versus +946.64% measured. The test provides no near-tie evidence. Two
controls repeated over three chunks and two thread counts do not establish
generalization to M1, M5, fallback or purge decisions.

The [original v2.2 audit](../v2_2/results/audit_v2_2.md) remains failed.
Its 14 blind workloads had median absolute errors of 22.54% and 14.48%
at 1T and 4T, with 12.62% and 23.37% scaling error at 2T and 4T.
The original strict known-loser result stays 5/6. The historical pair
magnitude median is 7.395 points from the recorded rounded deltas.
No historical score was replaced with a replay.

## Full-count checks after scoring

These are post-hoc 1T simulations of the **whole** workload. They did not
enter calibration or decisions. Each full input has the same schema hash
as its native check. Ir denotes simulated instructions. The two r30
examples were selected to investigate large observed residuals.

| Source | Merge forecast M | Merge observed M | Merge error | Rows error | Total Ir error |
|---|---:|---:|---:|---:|---:|
| [Historical XL reconstruction](receipts/full_diagnostic.json) | 503.83 | 315.49 | +59.70% | +6.23% | +18.54% |
| [New XL](receipts/full_reserve.json) | 297.16 | 310.82 | −4.40% | +4.36% | +5.93% |
| [r30 claims](receipts/full_r30_claims.json) | 127.23 | 34.21 | +271.95% | +10.79% | +39.52% |
| [r30 sitelinks](receipts/full_r30_sites.json) | 22.33 | 21.24 | +5.13% | +3.00% | +4.68% |

[Holding the three v2.2 growth laws fixed](receipts/ablation.json) on the
reconstructed XL file, the mixed 4/12 route pair predicts 2.849B total Ir
(−38.14%), with 138.48M merge Ir. Switching only the four-string input to
parallel restores its row tasks and gives 6.264B (+35.98%), with 593.66M
merge Ir. Using the default path at 16/32 yields 5.457B (+18.48%), with
503.83M merge Ir. Full count is 4.606B. The stage-wise 2.3 projection
differs slightly because it grows each schema phase separately.
The original blind 1T wall miss and the simulated mixed-route Ir miss
measure different quantities.

The 16/32 ladder still extrapolates schema growth too far on the earlier
seed. On r30 claims it also overshoots total work, with the largest wall
errors at +81.82% 1T and +97.69% 4T. For r30 sitelinks, total Ir is close,
yet predicted 4T time is 1.365 ms versus 3.377 ms observed. A correct task
count does not imply that short tasks amortize dispatch or that all
workers are simultaneously productive. Observed 4T scaling error there
is −67.87%. These cases motivate separate future tests of schema growth
and scheduling on fresh data. No post-hoc correction was applied.
