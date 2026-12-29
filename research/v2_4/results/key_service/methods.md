# Repeated dictionary service

The [protocol](protocol.md) fixes the endpoints. The third study
changes one part of the flat unwrapped row stage. Its parent is the
[locked 2.5.0 interface](../transfer/methods.md).

## Which key event matters?

RowStates::row_key checks a cached previous key first. On a miss,
key_id either finds an existing key or adds a new one. The
[additional witness](build_lengths.py) counts the middle outcome
by decoded UTF-8 byte length, including an overflow bin at 31. The
three outcomes must sum to all visits in every logical task. Each
local table and prior hit count must match the earlier witness. Only
the new outcome is repriced. Wrapped and nested records keep the prior
projection. The only change to an unaltered route is the result
version and supporting evidence.

The [post-B controls](../followup/protocol.md) keep the sequence of
scalar token types and the number of fresh and previously seen objects
fixed. With odd width, position j and 2j modulo width both visit every
key. At each pool and length, measure the paired difference in total
row-task service per additional repeated key lookup. Counterbalance
arm order, six processes each way. Take the median of the 12
differences for each width, then the median across widths 5 and 23.
Separate width-11 controls and width-7 and 17 bursts test this price.
They are development checks. The [raw calls](../followup/key_order.json)
and [readout](../followup/contrasts.json) include negative individual
differences and the predeclared promotion test. At 4T, median absolute
error on the burst controls remains 13.22 ns per miss.

| Worker price in ns | 7 bytes | 31 bytes |
|---|---:|---:|
| 1T | 15.08 | 17.44 |
| 2T | 13.62 | 18.55 |
| 4T | 19.02 | 20.27 |

Interpolate linearly by key length, clipping to the measured endpoints.
These rates include the difference in work involved in changing
positional hits to dictionary hits. No direct data establish the
intermediate slope or the behavior outside these endpoints.

## Accounting and uncertainty

For each scheduled block, reconstruct its exact 2.5 charge. Subtract
the pooled time corresponding to the already charged miss instructions
on repeated keys, at that block's effective rate. Add the independently
measured marginal time. Check the task, service and idle identities and
rerun the same fork simulation with the updated ordered weights. This
replaces a service estimate once. The row instruction estimate and
every other stage stay fixed.

Each new key price carries 1.4826 times the median absolute deviation
from its point price over the eight process-triplet medians (four per
training width). Use its interpolated count times this absolute
dispersion times the critical-path fraction of total row service,
relative to total call time, as a log sensitivity. Share errors for the
same P and length endpoint between arms. Reduce the previous row rate
and stretch loadings by the fraction of the worker budget replaced by
the new price. Preserve all other old loadings. The intervals are
sensitivity estimates. Their empirical hit rates matter because of
correlated and asymmetric costs.

## Evaluation

The public CSV conversion is identical to the B field conversion.
All generated row namespaces, seeds and logical values are new.
Canonicalize keys only for the disjointness and ordered-content checks.
For each file compare the two versions on one distillate. Require
identical per-block input bytes across interventions. Compare all
arms to natural column order within the same P and logical source.
Report schema hash mismatches and block decisions on failed parity.
All metrics are computed with the previously audited scoring functions
and the C roster. The rotate-wall endpoint pools absolute errors on
14 per-row rotation arms at each of three P values, for 42 errors.
No earlier validation input is used for any endpoint or price.

## Order sensitivity

The independent reviewer reconstructed 720 paired-control worker
windows, regenerated the exact assignment order and identified a
sensitivity to running one arm first. [Replay](verify_prices.py) uses
six repetitions in each order. For static-first at 2T the width
control's per-miss absolute error increased from 8.76 to 9.80 ns
and the bursts from 18.25 to 19.36 ns. In the other order and on
the full counterbalanced panel, both tests improved. This weakens
the transfer argument. Keep all observations and the planned gates.
The review also replaced a potentially related source before opening
C. See the [amendment](protocol.md#pre-freeze-source-amendment).

This is a net service contrast, including a possible change in how
many equal (key ID, state ID) entries the previous-object comparison
visits before its first mismatch. Equal object lookup, hit and creation
counts do not fix this comparison depth. A standalone hardware hash
latency cannot be inferred from the differences. The prototype assumes
a trusted build and input record. Structural checks cannot detect every
substitution of one length histogram for another of equal count.
