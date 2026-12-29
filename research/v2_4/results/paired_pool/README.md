# Why the false STOP stays in the record

All earlier validation splits are spent. The [post-D contract](protocol.md)
compares full instructions, separate processes, blocking in one
process and interleaving within a single warm pool. It supplies no
additional price. The same comparison can have opposite signs under
different timing conditions. This is a practical obstruction for the
current use of a single measured change as a decision label.

## Check the work first

[Full counts](counts.json) use the original instrumentation path on all
18 inputs. The independent audit checked each stage, visit and total.
Absolute error in extrapolated 1T row Ir was 0.323% at the median and
1.365% at worst. For parcel the actual row count rose **27.02%** with
padding. The plain and padded estimates were off by −0.07% and +1.37%.
The frozen 2T wall comparison predicted +21.17%, with both endpoints
above +5%. It measured −5.82%. It remains a false STOP.

## Change how the processes share the pool

The [adapter](pair.rs) adds one command to the bare harness. It loads
two aliases of the same plain file and the changed file in independent
input buffers. It leaves the library untouched. Hold all three files
resident in each process. There are three treatments.

* **Separate** uses three processes, one for each label.
* **Blocked** uses one process and one pool, running each label for
  15 calls before switching.
* **Interleaved** uses one process and one pool, with a balanced
  sequence of triples.

Each label gets three warm-ups and 12 retained calls per round.
Balance all six orders of aliases twice and vary loading order.
The two orders are marginally balanced, without a full factorial
cross. CPU covers the whole process. Over
19 source/pool comparisons and 12 rounds, 1,140 processes made
30,780 calls, 24,624 retained. Each three-round estimate compares
36 calls per arm. All original observations are retained. These
summaries are different experiments from the 24-call D endpoint.
All ratios in this diagnostic are variant relative to plain. This
reverses some D orientations, including penguins and sequence.

| Same-file check | Separate | Blocked | Interleaved |
|---|---:|---:|---:|
| Three-round comparisons outside ±5% | 42/76 | 35/76 | 13/76 |
| Twelve-round comparisons outside | 5/19 | 3/19 | 1/19 |
| Consistently outside in one direction | 0/19 | 0/19 | 0/19 |
| Median within-cell IQR of 12 changes | 19.24 pp | 8.89 pp | 4.46 pp |
| Median absolute pooled change | 3.02% | 2.40% | 1.08% |

With the actual input changes, 7, 12 and 15 of the 19 cases stayed
outside in one direction across all four groups. The respective
median absolute errors versus the original point forecasts were
4.40, 3.80 and 3.95 pp. This diagnostic set was selected using the
opened scores and cannot be used as another validation set.

### Parcel 2T

| Method | Four three-round changes in percent | Pooled wall | Pooled CPU | Alias wall |
|---|---|---:|---:|---:|
| Separate | −19.85, −18.91, +25.86, +23.88 | +5.42% | +14.49% | +3.79% |
| Blocked | +36.62, +7.31, +23.86, +13.19 | +18.89% | +19.78% | +2.11% |
| Interleaved | +14.11, +40.27, +22.85, +20.79 | +14.27% | +15.51% | +0.67% |

Pooling uses the ratio of medians over individual calls. It need
not lie near the median of the four group ratios. A slow process
can dominate one side. Larger tails also depend on the measurement
design. For example, 2T session key escaping measured +655.10% in D
versus +431.46% projected. The new interleaved measurement was
+438.93%. The 4T fragments escape estimate of +467.68% was still
29.15 points too large in the interleaved probe.

### Denominator sensitivity

For parcel at 2T the separate-process estimate was +5.42% versus
the designated plain arm. Merely switching to the byte-identical
copy as denominator gave **+1.58%**, inside the original tie band.
Compute this as 100 × ((100 + variant delta) / (100 + copy delta)
− 1), using unrounded percentages. The corresponding blocked and
interleaved changes were +16.44% and +13.51%. Minor faults occurred
in just three of 432 retained separate-process parcel 2T calls, two
plain and one copy. This provides no evidence for a per-fault price.

Across the 19 comparisons, the median absolute change between
interleaved and separate estimates is 5.28 points. Ten shifts exceed
five points. The only interleaved alias outside after pooling is
disasters at 2T (+6.38%). Even the new separate-process measurements
for session and fragments are closer to their forecasts (+435.21%
and +452.37%). The new conditions, including three resident vectors,
more calls and more process rounds, differ from the original D study.

## Stopping condition

Static work and nominal task partitions cannot recover the pool
state and within-fork rate distribution of a new process. Whitespace
produces substantially more instruction work. Charging another
whitespace price to reverse the 2T decision would contradict the
repeated controlled comparisons. The two clocks and aliases show
variation but cannot distinguish all causes, including the effects
of allocator history, locality, worker arrival and scheduling.
A credible next test would first define whether the decision concerns
two independent processes or an intervention in a shared warmed pool,
then estimate repeated-process uncertainty for that specific quantity.
Switching between them after observing the outcome would invalidate
the existing decision gate. No version is promoted on this evidence.

## Reproduce

[Raw measurements](observations.json.gz) · [All readouts](results.json)
· [Implementation and checks](paired.py)

Run `python paired.py` with the dependencies of [D](../row_fork/README.md).
An independent implementation replayed the exact seeded schedules,
all input sizes, result hashes, clocks, ratios and full inventories
through `6b62fff`. For an independent replication, use a fresh output
tree with the pinned drivers. The original collection used
`python build_pair.py`, then `python paired.py counts D_INPUT` and
`python paired.py capture D_INPUT`, under the same exclusive timing
lock as the other studies. The raw build hash is pinned.
