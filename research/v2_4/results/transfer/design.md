# CFAR 2.5.0 · split B contract

After the 2.4.0 freeze and [score](../../REPORT.md) two specific
failures warrant an experiment. Keep every A result immutable. Test a
new row work and service inventory on tables with recurring keys, and
a physical read inventory on partitions that change the time spent
inside readers. The merge, dispatch and fork mechanisms stay fixed.
This subdirectory is a new study under the prior results tree so that
the complete existing source and price locks remain valid.

## Before opening B

The [roster](split_b.json) fixes 16 sources, 42 workloads and 72
same-thread comparisons. Six public CSVs are selected by blob ID
and file size only from the pinned tree. Missing fields are null.
Decimal strings with no leading zeros and up to 15 digits in the
integral part become numbers. The other fields stay strings.
Ten generated sources use distinct seeds and namespaces. The two
claims and two forced site workloads check for regressions outside
the primary intervention. The row-order contrast preserves the logical
row multiset. Key rotation preserves the first object and values.
Physical contrasts preserve the exact ordered stream.

Use only independent synthetic probes for new prices. No timing of
any input from either split may contribute to a price. Verify structural
and time budgets and compare with the unmodified 2.4.0 on separate
control checks first. Record failure as well as success. Obtain an
independent code review. Lock the roster, generator, exclusion digest,
software, models, binaries, scoring and evaluation code before opening
the new public files or executing any new generator. Then separately
commit membership, forecasts for all versions, the timing sweep and
the score, in that order. Disallow repeated or altered evidence.

## Evaluation

Reuse the [original gates](../../protocol.md) and the exact block, skip,
metric, parity and interval decision rules. Use the same unmodified
2.4.0 and locally priced 2.3 equations as controls on the new arms.
Evaluate each endpoint in aggregate and separately for public and
generated data. Also report source-balanced medians, mechanism-balanced
pair errors, row-group and compression deltas, signed error, interval
width, coverage, sign changes, abstentions and ties. The first test of
the new mechanisms is whether the public 1T median and median absolute
row-group delta error *both* improve against 2.4.0. A reduction in
wrong calls accompanied by insufficient coverage fails the decision
gate. Do not attribute a successful test to all targets or hardware.
The floor for using any ordering is still zero wrong actions outside
the band, no actions on measured ties and at least half of outside
cases decided. Stop if a remaining fault has no independently supported
mechanism and identify what evidence or interface is missing.
