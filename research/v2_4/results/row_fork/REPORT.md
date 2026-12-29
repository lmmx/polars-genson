# CFAR 2.7.0 · split D

**A narrower scheduling improvement, with a failed ordering gate.**
The 4T wall and scaling endpoints improve against 2.5. Scaling also
improves against the duration control. Fewer decisions are supported
and the same false STOP occurs at 2T in all three models. Keep the
negative promotion verdict.

[Full score](validation/score.json) · [Protocol](protocol.md) · [Independent review](review.md) · [Diagnostic crossover](../paired_pool/README.md)

## Prospective sequence

| Step | Commit |
|---|---|
| Matched scalar scanner and transfer criteria | 355d48e, d97c65b |
| Measured prices and schedules before separate parser checks | 9606867 |
| Conditional checks and review | 22ae16b, 2c076d0 |
| New sources and 1,848,353 excluded hashes | 16accf9 |
| Independent review and corrections | 8c6decf |
| Code, price, roster, binary and method lock | 8f9bc5a |
| Membership and ordered physical identities | e1dc0e0 |
| Traces and all 360 pair forecasts, three methods | 72e6d7e |
| Bare timings and output witnesses | 1bcefea |
| Score | f4b77e0 |

Eight public and twelve generated sources give 107,911 input rows
before variants. All 60 arms preserve ordered logical objects within
a source. There are 5,940 bare observations, 4,320 retained by rule.
All 180 same-P implementation checks and all 120 comparison parity
checks pass. The candidate replaces 54 row forks. The six arms of
disasters and penguins exceed the nonfinal uniformity tolerance.
The duration control additionally falls back on fragments/escape.
Nothing changes at 1T or 2T. Every fallback counts.

## Wall and scaling

Values are median absolute percent errors, followed by 2.7 percentiles,
signed bias and heuristic interval hits and widths. Scaling compares
T(P)/T(1). Width is relative to the point estimate.

| Endpoint | 2.5 | Duration | 2.7 | P75 | P90 | Max | Bias | In bounds | Width |
|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| Wall 1T | 7.13 | 7.13 | 7.13 | 11.16 | 13.72 | 18.74 | +2.28 | 59/60 | 37.72 |
| Wall 2T | 8.49 | 8.49 | 8.49 | 13.55 | 20.67 | 36.83 | −5.71 | 53/60 | 43.25 |
| Wall 4T | 8.52 | 7.23 | 7.33 | 10.58 | 15.26 | 32.44 | −4.24 | 60/60 | 50.15 |
| Scale 2T | 8.10 | 8.10 | 8.10 | 11.38 | 22.37 | 40.32 | −7.88 | 51/60 | 27.02 |
| Scale 4T | 7.97 | 7.99 | 6.58 | 14.91 | 20.70 | 31.41 | −3.13 | 53/60 | 39.55 |

Compared with 2.5, 4T wall improved on 32 arms and worsened on 22.
Scaling improved on 31 and worsened on 23. The duration ablation has
the lowest overall median wall error by 0.10 points. Among the 53
arms covered by both independent tables the fixed-work approach has
the lowest wall and scaling medians. Equal logical-source weighting
gives 7.02% and 6.91% versus 8.52% and 8.00% for 2.5.

| Subset | Arms | 2.5 wall 4T | 2.7 wall 4T | 2.5 scale 4T | 2.7 scale 4T |
|---|---:|---:|---:|---:|---:|
| Public | 24 | 7.54 | 8.58 | 9.99 | 10.86 |
| Generated | 36 | 9.07 | 6.95 | 7.38 | 5.78 |
| Eligible, mean above 64 µs | 35 | 9.49 | 7.28 | 7.48 | 4.89 |
| Eligible, mean at most 64 µs | 19 | 6.06 | 8.75 | 10.30 | 10.79 |

The length split is a post-score diagnostic based on the old primitive
ceiling. Fifteen short arms are public and 32 long ones generated.
Source, size and task duration are confounded. A short-task cutoff
chosen from these results would be another untested intervention.
[Leave-one-out checks](review.md) show dependence on the source set
and timing block. Recompute via [check_transfer.py](../inspection/check_transfer.py).

## Conditional decisions

Pooled median absolute change error is 6.13 pp, versus 6.07 for 2.5
and 6.00 for duration. Its P90 is 25.30 pp and maximum 223.63 pp
for session key escaping at 2T (+431.46% predicted and +655.10%
measured). Signed median bias is −1.33 pp. Only 83/120 intervals
cover, with 19.93 pp median width. Raw sign is right on 101/120
including 94/106 outside the band. The 2.7 model made 28 GO and
33 STOP calls. Of these 60/61 are correct. It abstained on the
other 45 larger effects and all 14 ties. The 41 sign reversals and
36 crossings of the tie band overlap. Their union covers 53 cells.

| Pool | Cells | Larger called | Correct | Ties held | Raw sign | Median pp | In bounds | Width pp |
|---|---:|---:|---:|---:|---:|---:|---:|---:|
| 1T | 40 | 28 | 28 | 5 | 36 | 3.99 | 29 | 13.99 |
| 2T | 40 | 21 | 20 | 3 | 32 | 9.86 | 17 | 18.74 |
| 4T | 40 | 12 | 12 | 6 | 33 | 6.41 | 37 | 48.62 |

At 4T all twelve decisions were correct in every block. There were
five GO and seven STOP calls. Coverage was just **12/34** outside
the band, below half if the gate were evaluated on 4T alone.
The full trial uses the preregistered pooled gate. The extra
uncertainty prevents four previously correct actions. Across the
40 paired 4T cells median width rose from 41.45 pp, interval hits
from 34 and median error from 6.15 pp. Seventeen errors improved,
nineteen worsened and four were unchanged. Sixteen effects reversed
sign between blocks. Eighteen crossed the band.

| 4T subset | Cells | Called / outside | 2.5 median pp | Duration pp | 2.7 median pp | 2.7 in bounds |
|---|---:|---:|---:|---:|---:|---:|
| Alternating reversal | 20 | 8 / 19 | 4.70 | 5.10 | 5.08 | 19 |
| Static reversal | 5 | 0 / 3 | 5.55 | 5.51 | 5.52 | 5 |
| Key escapes | 5 | 4 / 5 | 4.67 | 1.80 | 10.47 | 4 |
| Five-row runs | 5 | 0 / 2 | 6.40 | 6.48 | 6.71 | 5 |
| Spaces | 5 | 0 / 5 | 14.15 | 14.26 | 14.63 | 4 |
| Public | 16 | 1 / 15 | 6.55 | 6.00 | 6.53 | 16 |
| Generated | 24 | 11 / 19 | 5.92 | 6.18 | 6.32 | 21 |

## Obstruction

All three models predicted +21.17% [11.98, 31.12] on 2T
parcel/plain to parcel/space. The measured result was −5.82%
with blocks of −1.67%, +5.75% and −25.57%. The plain arm ran
consistently slowly in its third process. The extra spacing actually
increased 1T row instructions by 27.02%. Interleaving the arms in
one process changed both dispersion and the estimated effect.
The [new controls](../paired_pool/README.md) even move the separate
estimate across the action band by switching the denominator to a
byte-identical copy. The comparison is sensitive to an unobserved
process and worker state. No further structural unit, price or
different policy is supported by these measurements.
