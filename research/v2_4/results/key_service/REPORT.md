# CFAR 2.6.0 · split C

**The new key price improves the three intended endpoints. Promotion
fails.** Both 2.5 and 2.6 fall short at 4T scaling and abstain too
often on larger measured effects. A narrower point estimate can still
make the relative time between thread counts less accurate.

## Blind sequence

| Evidence | Commit |
|---|---|
| Review and pre-opening amendment | 0f210b8, 9c5ade6 |
| Code, prices, 970,452 exclusions and prospective roster fixed | b954772 |
| Actual logical and physical membership | 3b2d8f6 |
| Traces and both sets of forecasts | 6072982 |
| 5,544 bare calls, 4,032 retained and separate parity checks | 582ea03 |
| Complete scores and promotion decision | 8618772 |
| Independent post-score review | 809e99a |

[Protocol](protocol.md) · [Method](methods.md) · [Review](review.md) · [Scores](validation/score.json)

Seven public seaborn-data sources and seven generated streams contain
101,701 rows before interventions. The 56 workloads and 126 paired
cells share sources. Keep every object's values and row order fixed.
Change only field order, moving the starting position on every row
(rotate), every seven rows (burst), or by one on one row in 41 (rare).
The first row is unchanged. Output hashes match on all pairs at each
pool. The unchanged 2.5 model is evaluated on exactly the same files
and calls. This study targets the flat interned NDJSON route alone.

## Absolute predictions and scaling

Median absolute error in percent, with further percentiles, signed
median bias, interval hits and median width relative to the forecast
for 2.6. Scaling is the time ratio T(P)/T(1).

| Endpoint | 2.5 | 2.6 | P75 | P90 | Max | Bias | In bounds | Width |
|---|---:|---:|---:|---:|---:|---:|---:|---:|
| Wall 1T | 5.86 | 5.71 | 8.10 | 15.37 | 30.40 | −0.15 | 54/56 | 36.56 |
| Wall 2T | 9.44 | 8.61 | 16.66 | 24.81 | 40.78 | −7.99 | 45/56 | 41.60 |
| Wall 4T | 13.25 | 12.27 | 17.44 | 23.57 | 31.87 | −11.98 | 49/56 | 47.48 |
| Scale 2T | 8.52 | 8.92 | 17.25 | 22.63 | 43.35 | −8.92 | 43/56 | 26.16 |
| Scale 4T | 13.57 | 13.90 | 18.97 | 21.22 | 24.03 | −13.90 | 39/56 | 33.60 |

Public medians in table order are 4.96, 11.49, 15.85, 8.62 and
11.12%. Generated medians are 6.32, 5.92, 9.04, 9.51 and 16.29%.
Equal logical-source weighting gives 5.54, 8.67, 12.07, 9.20 and
14.82%. The prespecified rotate-only median over all 42 wall errors
improves from 9.77% to 7.51%. The improvement is larger at 1T than
at 4T. The new service charge pushes the forecast 4T/1T ratio lower
on all 43 affected inputs. It worsens 41 ratios. The other 13
workloads also underpredict the ratio. The 10% scaling limit fails
even after dropping any single process block.

## Decisions and magnitude

Negative deltas favor the candidate. A call requires parity and a
forecast interval wholly outside ±5%. Error is the absolute difference
between predicted and measured percent changes, in percentage points.

| Change | Cells | 2.5 median | 2.6 median | 2.6 P90 | Worst | Correct / decided | In bounds |
|---|---:|---:|---:|---:|---:|---:|---:|
| Rotate | 42 | 10.32 | 7.44 | 26.73 | 62.37 | 36 / 36 | 34 |
| Burst | 42 | 12.00 | 12.20 | 26.73 | 68.11 | 14 / 14 | 22 |
| Rare | 42 | 6.79 | 6.50 | 20.11 | 24.22 | 0 / 0 | 31 |
| All | 126 | 9.41 | 7.70 | 24.67 | 68.11 | 50 / 50 | 87 |

Absolute paired error improved on 90 cells and worsened on 36.
Public and generated medians moved from 10.22 and 9.40 to 7.49 and
8.19 points. Signed median bias was −5.32 points. Interval hits rose
from 79 to 87 out of 126, at median widths of 19.72 and 23.65 points.
For the worst miss, short/burst 2T, the forecast was +8.31% and the
measurement +76.42%. Raw signs were correct on 115/126 including
101/107 outside the band. Conditional calls were exclusively STOP.
This split gives no evidence on the correctness of GO calls.

Both versions abstained on all 19 near ties and 57 of 107 larger
effects. They decided 50/107 (46.73%, short of 54 required). The 2.6
public subset decided 26/54 and the generated subset 24/53. The two
changes are instructive. For seaice/rotate 4T, the lower bound moved
from +5.47% to +4.90%, withdrawing a correct STOP on a stable
+18.71% effect. For essay/burst 2T it moved from +3.91% to +5.13%,
issuing STOP on a pooled +9.01%. Separate blocks were +12.49%,
+9.18% and −30.41%.

There were 44 changes in measured sign and 45 changes in band across
blocks. Among the rare changes, 28/42 changed sign and 31/42 changed
band. Pooled results remain the official endpoints. The independent
[review](review.md) found 22 outside-band abstentions with stable
direction and band. Point estimates alone would act on four ties and
make two wrong outside calls. Relaxing the gate is unsupported.

## What remains unexplained

The key contrast only prices one source of worker demand. Predicted
task counts and total work leave the actual distribution of completions
and final join cost unresolved. The [additional same-file and task
clock controls](../noise/README.md) separate two consequences of
this limitation. No earlier inputs contribute new test evidence.
