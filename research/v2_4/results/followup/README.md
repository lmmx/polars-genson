# Post-B residual probes

The [score](../transfer/REPORT.md) stays fixed. [These tests](protocol.md)
ask whether there is a specific additional mechanism worth exposing.

## Instruction misses and parallel service

[Full simulations and nine randomized native rounds](observations.json)
cover 15 selected B arms. These are new instrumented calls in a
different session. Their absolute times do not replace bare calls.
Five earlier controls were interleaved to test for a common price
shift. Relative to their original 4T stage spans the changes were
−4.1%, +10.1%, −12.7%, −15.0% and −11.6%. A blanket correction to
all 4T service lacks a stable mechanism.

Selected 4T results from the [decomposition](decomposition.json)
are in µs. Count error is the 1T Ir error in percent. Ideal means
summed worker time divided by four. Other forecast time includes
ordered work, imperfect balance, activation and return. Measured
excess is the union of busy time above ideal. Gap is time with no
observed task in that stage, including serial work. Use this comparison
only where the measured and modeled task boundaries match. Individual
medians need not add.

| Arm and stage | Ir error | Predicted ideal | Other | Measured ideal | Busy excess | Gap |
|---|---:|---:|---:|---:|---:|---:|
| airports plain rows | +0.0 | 350 | 69 | 355 | 56 | 47 |
| rotor plain rows | +1.5 | 260 | 70 | 313 | 55 | 56 |
| rotor rotated rows | +2.5 | 413 | 69 | 436 | 64 | 43 |
| ion claims rows | −2.5 | 3,289 | 179 | 3,145 | 250 | 108 |
| ticker forced merge | +0.0 | 5,333 | 1,379 | 5,874 | 589 | 2,642 |
| ports forced merge | +0.5 | 1,181 | 727 | 1,277 | 255 | 677 |
| vectors known read | +0.0 | 970 | 657 | 921 | 637 | 99 |
| vectors known decode | −1.7 | 1,995 | 72 | 2,216 | 99 | 92 |

The forced ticker merge has 2,854 pre-force states in 30 groups and
one admitted. The port workload has 186 in 29 groups and two admitted.
Both have accurate total instruction counts. Their gaps include work
outside the fork, launch and completion. There is no observation here
that uniquely attributes the difference to an individual cost.
Separating those contributions requires additional markers.
The two-thread windvectors observation was only 71% of the original
bare median. These differences confound observer and session effects.

The [sensitivity check](stability.json) keeps the original scores.
Separate process blocks produced 7.68, 6.78 and 8.13 points of median
pair error, with maxima of 593.71, 401.05 and 161.42. This volatility
is large enough to change individual actions. An independent replication
is needed for a claim about the actual effect of one proposed change.

## Positional key hits

The previous model used measured instructions per positional miss
and a blended row rate. The new [paired probe](key_order.py) holds
the key vocabulary, scalar tokens, object hit and creation counts,
block shapes, bytes and final hash fixed. Rotate key positions while
cycling the sole string slot. The second family repeats the same
offset over bursts. A change in the position of the first mismatch
during object comparison remains possible. The contrast identifies
the net worker cost under these conditions.

Each of ten paired inputs is measured in both orders six times at
each pool. The [unabridged observations](key_order.json) give 720
row-task measurements. Use only the width-5 and width-23 contrasts
for prices. [Checks](contrasts.json) report median absolute error
in ns per missed positional hit.

| Control | Blended 1/2/4T | Direct 1/2/4T |
|---|---|---|
| Width 11 | 6.10 / 6.55 / 9.53 | 1.69 / 4.01 / 4.59 |
| Bursts, widths 7 and 17 | 11.08 / 9.50 / 18.97 | 5.78 / 3.41 / 13.22 |

The pooled test passed, supporting a [new blind trial](../key_service/protocol.md).
Several paired differences were negative. The reviewer found that both
2T comparisons regressed with static-first processes alone. The time
contrast is noisy even at identical counts. This does not establish
that key length alone determines elapsed time.

Reproduce the diagnostics from this directory without target data.

```sh
python residuals.py
python stability.py
python key_order.py
python ../key_service/verify_prices.py
```
