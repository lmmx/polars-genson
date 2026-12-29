# CFAR 2.4.0 · split A

**The interface improves the pooled estimates but makes a false GO.**
Do not use it to authorize a production change. The false GO, near ties
and every extreme error remain in the [original score](results/score.json).

## Blind sequence

| Evidence | Commit |
|---|---|
| Contract and disjoint case definitions | f16622d, 04963d9 |
| Reconciliation, then integrated projector | e0595c5, a9c14a2 |
| Frozen model, sources, binaries and score rules | d307ac8 |
| Source membership, 55,918 distinct strings across 13 sources | 7f43c83 |
| Forecasts for both versions and every action, before timing | 1eb9a11 |
| Bare wall blocks and separate parity runs | 9e2dae2 |
| All signed errors, intervals, coverage and verdicts | 9bf1e79 |

The 27 workloads cover 7 public and 20 generated arms. They are not
27 independent draws. The reference uses the 2.3 equations, original
ladder, local prices and common 5% action rule on identical workloads.
It does not replace any frozen historical score. See the [independent
review](REVIEW.md), [method](methods.md) and [manifest](results/manifest.json).

## Relative error, all cells

Absolute errors in percent except signed median bias. Scaling compares
T(P)/T(1). Width is median interval width as a percentage of point estimate.

| Endpoint | 2.3 local median | 2.4 median | P75 | P90 | Max | Bias | In bounds | Width |
|---|---:|---:|---:|---:|---:|---:|---:|---:|
| Wall 1T | 14.52 | 8.95 | 14.64 | 28.43 | 46.56 | −1.65 | 20/27 | 26.73 |
| Wall 2T | 15.35 | 7.98 | 14.33 | 21.43 | 31.77 | +2.16 | 25/27 | 39.70 |
| Wall 4T | 14.90 | 9.07 | 12.66 | 19.01 | 24.70 | −2.75 | 25/27 | 38.08 |
| Scale 2T | 5.12 | 3.21 | 6.83 | 12.58 | 35.84 | −0.50 | 26/27 | 36.84 |
| Scale 4T | 12.86 | 9.18 | 14.24 | 19.67 | 26.00 | −4.51 | 21/27 | 30.49 |

All four pooled wall/scale targets pass. Heuristic intervals under-cover.
Generated median errors in table order are 8.43, 7.72, 9.51, 3.97 and
7.37%. Public errors are 27.18, 9.64, 4.11, 1.61 and 13.37%. Public
1T and 4T scaling regress from 26.10 and 10.67%. Stable fields and
variable value types deserve separate instruction and service probes.

## Decisions

All 36 pairs matched outputs. All four measured ties were abstentions.
All four also crossed the 5% band in at least one process block. Seven
cells changed bands and six changed sign across blocks. The 2.4 raw
sign was correct on 29/36. It decided 26/32 outside-band cells, 14 GO
and 12 STOP, with 25/26 correct. The local reference decided 21/32,
all correct. Coverage passes, ordering fails. The paired intervals
covered 26/36 against 18/36 for the reference. Median width was 15.75
percentage points. Absolute magnitude error fell from 12.10 to 9.75
points, P90 from 152.43 to 48.13 and maximum from 468.71 to 281.52.
The median passes but the large-effect tail is consequential.

| Mechanism | Correct / decided / total | Median absolute points | Worst | In bounds |
|---|---:|---:|---:|---:|
| Serial route | 6 / 6 / 6 | 53.41 | 281.52 | 5/6 |
| Force map | 6 / 6 / 6 | 21.62 | 43.82 | 6/6 |
| First occurrence ordering | 0 / 0 / 3 | 3.82 | 3.99 | 3/3 |
| Reverse order | 0 / 0 / 3 | 6.03 | 9.15 | 3/3 |
| Schema reuse | 9 / 9 / 9 | 3.97 | 10.35 | 8/9 |
| Row groups | 1 / 2 / 6 | 18.86 | 34.80 | 1/6 |
| Compression | 3 / 3 / 3 | 13.06 | 20.89 | 0/3 |

The 4T ledger row-group comparison predicted −22.83% [−29.74, −15.23]
and measured +11.97% (block deltas +12.09, 0.00 and +21.58). The read
forecast alone moved from 1.392 to 0.783 ms. The two pipeline forecasts
otherwise match. One constellation arm flagged saturation of the cleanup
estimate. No cases required forced coverage escalation.

## Diagnostics after scoring

[Full counts and seven independent stage observations](results/diagnostics/residuals.json)
were collected after the split was spent. Recompute with
`python results/diagnostics/residuals.py`. For ledger the physical read
Ir was correct in both layouts. At 4T the actual read spans in this new
session were 1.082 and 1.056 ms. Grouped aggregate worker time rose
from 1.434 to 3.364 ms. Extra partitions cost work and the two-way
read has an imbalanced tail. The rerun does not establish an actual
speedup or erase the original loss. Observed 1T uncompressed read cost
was 0.247 ms against 0.103 projected. A generic ns/Ir rate and task
count miss layout effects.

For flights and jobs row Ir was within 1.2% but projected 1T service
was 5.764 and 2.639 ms against 3.958 and 2.085. For movies row Ir was
20.6% high and stage time 4.329 vs 3.036 ms. Local table population
does not encode successful previous-position lookups or the width of
new objects. These observations motivate new controls. No correction
to the published score is permitted.
