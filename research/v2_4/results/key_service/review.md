# Independent review

Before opening split C the reviewer reproduced the six preregistered
development contrasts, 720 recorded row-task windows, exact assignment
order, per-block path counts, driver identities, prices and dispersions.
They checked the table length comparison in Rust, implementation of
the debit and replacement, inherited metric and fork calculations,
and the prospective lock and sweep. Review led to removing a source
with a potential lineage overlap, replaying the raw order and budgets,
reporting the order sensitivity and adding native escaped Unicode and
overflow tests. The scorer now breaks out both classes of paired
comparisons as well as both classes of absolute errors. No blocking
issue remained after the source amendment. Remaining interpretation
limits are described in [methods](methods.md).

## Independent replay after scoring

A separate Git replay through `8618772` checked the draws, 5,544 calls,
126 paired observations, 3,024 stage inventories, 2,352 stage-by-pool
budgets and 812 intervals for the two versions. The 1,564 task
histograms conserve 11,984,016 key visits, comprising 8,228,365
positional hits, 17,336 inserts and 3,738,315 repeated lookups. A
separate implementation of the activation and assignment arithmetic
agreed on all 336 projected forks, including the eight with 15 tasks.
It verified the row-weight changes, unchanged instruction estimates,
other stages, prices and the negative promotion verdict.

Both models understate the 4T/1T ratio on 54 of 56 inputs. Repricing
moves all 43 changed ratios down and worsens 41. Even the 13 unchanged
inputs have a signed median error of −8.69%. Leaving out each timing
block in turn gives 2.6 scaling errors of 13.18%, 15.40% and 12.79%,
all above the gate. Overall median paired error improves on every
omission. Rotate alone reverses if block one is omitted, from 8.78 to
9.95 pp. In the 57 outside-band abstentions, 35 have a measured sign
or band change across blocks and 22 are stable. Using point estimates
alone would have acted on four ties and chosen two wrong directions
outside the band. The reviewer identified no scoring discrepancy.
These sensitivity checks neither change the gates nor supply worker
clocks. See the [separate development controls](../noise/protocol.md).
