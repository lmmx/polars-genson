# CFAR 2.5.0 · split B

**Both diagnosed failures improved and all predeclared gates passed.**
The strongest result is the public 1T improvement. The largest remaining
risks are 4T bias, uncertain effects on short calls and the magnitude
of very large slowdowns.

## Prospective sequence

| Step | Commit |
|---|---|
| New roster, interventions and test contract | a19b945 |
| Independent review, corrected boundaries and fixtures | 28dc653, a747eed, 1f4c0e7 |
| Complete source, binary, price and method lock | 9f41e8d |
| Disjoint membership, 110,414 input rows before paired variants | 47806b3 |
| All 42 traces and 216 conditional decision forecasts | a451059 |
| All 4,158 bare calls and independent parity checks | c90543c |
| Scores for the three models | 6959c15 |

[Methods](methods.md) · [Independent review](review.md) · [Full scores](validation/score.json)

The 16 logical sources comprise six public CSVs and ten generated
streams. The 42 arms and 72 paired comparisons are correlated. The
controls apply the 2.3 equations with local prices and the frozen 2.4.0
without changing any earlier result. Every version used the same fresh
inputs and bare timings. All 126 arm and 72 pair checks passed. No
saturation, unpriced path flag or full high slice occurred. Ten arms
changed only row pricing and 19 only physical read pricing. The other
13 retained their earlier projections.

## Wall and scaling

Values are percent absolute errors except signed bias. The first three
columns are medians. Intervals refer to 2.5, with median width
normalized to the forecast. Scaling uses time relative to 1T.

| Endpoint | 2.3 local | 2.4 | 2.5 | P75 | P90 | Max | Bias | In bounds | Width |
|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| Wall 1T | 16.34 | 9.00 | 6.03 | 9.60 | 13.16 | 17.89 | −2.50 | 35/42 | 26.64 |
| Wall 2T | 17.25 | 9.53 | 7.67 | 12.04 | 16.70 | 36.23 | −6.05 | 39/42 | 43.33 |
| Wall 4T | 21.19 | 12.55 | 11.37 | 15.34 | 20.65 | 25.74 | −11.37 | 38/42 | 46.22 |
| Scale 2T | 8.96 | 6.94 | 4.67 | 8.24 | 13.74 | 39.76 | −2.57 | 36/42 | 31.10 |
| Scale 4T | 16.46 | 9.19 | 7.30 | 14.02 | 17.12 | 21.20 | −7.30 | 34/42 | 34.90 |

Public medians in table order were 5.85, 3.14, 3.94, 4.86 and
3.70%. Generated medians were 6.63, 8.30, 12.56, 4.62 and 7.52%.
The first prespecified quantity, public 1T, improved from 37.24 to
5.85%. Public 2T scale regressed from 1.47%. Against 2.4, individual
absolute errors improved on 18, 18, 14, 13 and 23 arms respectively.
Thirteen arms were identical on every metric. At 4T, 15 regressions
accompany the 14 improvements. The median improves without uniform
dominance. 37/42 wall errors and 38/42 scale errors at 4T are low.

Equal source weighting gives 2.5 medians of 5.65, 8.15, 10.39, 4.43
and 9.38% versus 13.77, 13.83, 12.08, 4.84 and 12.47% for 2.4.
[Leaving out one source](../followup/stability.json) puts pooled 4T
wall error between 10.29 and 11.77%, and 4T scaling between 6.92
and 7.87%. Neither summary estimates a population confidence interval.

## Paired decisions

Deltas are 100 × (candidate/base − 1). Negative favors the candidate.
A decision requires an entire interval outside ±5% and matching outputs.
All errors retain abstentions, failed directions and large slowdowns.

| Mechanism | Cells | Correct / decided | 2.4 median pp | 2.5 median pp | Worst pp | In bounds |
|---|---:|---:|---:|---:|---:|---:|
| Serial route | 9 | 9 / 9 | 282.55 | 90.06 | 378.90 | 9 |
| Key order | 3 | 3 / 3 | 29.74 | 24.43 | 38.14 | 1 |
| Reverse order | 6 | 0 / 0 | 2.10 | 2.14 | 10.20 | 5 |
| Fork locality | 3 | 0 / 0 | 5.37 | 5.37 | 8.38 | 3 |
| Force map | 6 | 6 / 6 | 24.30 | 24.30 | 90.02 | 6 |
| Schema reuse | 12 | 12 / 12 | 3.77 | 3.04 | 4.41 | 12 |
| Row groups | 15 | 4 / 4 | 9.92 | 5.80 | 12.54 | 15 |
| Compression | 12 | 12 / 12 | 5.84 | 2.73 | 5.86 | 12 |
| Page size | 6 | 0 / 0 | 4.56 | 4.94 | 8.06 | 6 |

The second prespecified quantity, row-group error, improved from
9.92 to 5.80 points. Overall magnitude error improved on 43/72 cells,
worsened on 17 and stayed unchanged on 12. Its median fell from 7.11
to 4.57 points, P90 from 163.49 to 68.48 and maximum from 459.62
to 378.90. Signed median error was +0.65 points. Giving each mechanism
equal weight, the median fell from 5.84 to 5.37 points. The locally
priced 2.3 median was 16.90 points.

The new projection decided 46/59 outside-band cells (78.0%), 25 GO
and 21 STOP, all correct. It abstained on 13 further large effects
and all 13 measured ties. Its unconditional sign was correct on 64/72,
including 58/59 outside the band. 2.4 decided 46/59 outside correctly
and made one GO on a tie. The 2.3 reference decided 33/59 with 32
correct, and acted on three ties. The 2.5 intervals covered 69/72
against 43/72 for 2.4, at a cost of wider intervals, median 38.02
versus 14.84 points. The intervals are heuristic. Absolute endpoint
coverage is lower. The three misses concern key rotation at 1/2T and
site reversal at 2T. No page-size decision was supported.

Across process blocks 18/72 pairs changed sign and 23 changed bands.
Four decisions moved into the band on at least one block. Two of
these reversed direction within the band. In the original retained
calls, median IQR/median was 5.73%, 18.19% and 14.65% at 1/2/4T.
The official endpoint uses all 24 retained runs per arm and pool.

## Residuals

Airports at 4T illustrates the percentage-point tail. Estimated base
and serial times were 0.580 and 11.328 ms versus 0.691 and 10.870
measured. The forecast slowdown was 1,853.19%, actual 1,474.29%.
Changing the denominator first explains 299.94 points of the 378.90
point difference. Changing the numerator adds 78.96 points. Block
slowdowns spanned 1,259.48 to 1,865.85%. Across all serial pairs,
median relative time-ratio error was 6.41%. It remains important to
retain the 90.06-point primary magnitude error.

The [post-score study](../followup/README.md) checks structural work
and scheduling separately. Its observations are development evidence.
No earlier forecast, timing or gate may be replaced. The 4T bias and
the unsupported near-tie actions limit extrapolation beyond this
guest. This research result does not authorize production dispatch.
