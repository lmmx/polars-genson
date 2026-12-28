# Independent review of the research checkpoint

The independent reviewer examined the implementation before freeze and
then independently recomputed results from committed receipts through
28301bb. The review found no blocking integrity or scoring defect in that
revision. The four failed numerical gates remain failures.

## Before freeze

* Recomputed the 28 route witnesses against shipped 7b97888, including
  both overrides. Every task count, merge observation and schema hash
  agreed across equal inputs.
* Flagged stale XL input reuse. The validation runner now regenerates
  seed 23091 in a fresh directory, pins the generator and fixtures, and
  verifies source digests and measured row and byte counts.
* Flagged an incomplete paired interval and a missing decision gate.
  The locked implementation uses the v2.2 changed-share floor and cap,
  the larger arm for the uncertainty scale, and full precision before
  decisions. The decision gate requires at least one eligible decision.
* Flagged silent dropping of null pipeline rows. Such inputs now fail
  explicitly. The native read span and Callgrind glue still differ in
  where they charge assembly of row references. This is a limitation of
  the inherited pipeline boundaries.

## After measurement

The reviewer checked the linear commit order, all 32 new and 12 existing
freeze hashes, stage service rates, task shares, stretch from 11 controls,
schedule conservation, 66/66 bare-to-recorder comparisons and 12/12 paired
hash checks. Independent recomputation from runs after the two warm-ups
gave wall medians of 17.858%, 11.755% and 19.440% and scale medians of
16.979% and 22.977%. The reviewer also reproduced 6 GO, 6 STOP, zero
abstentions, all 12 directions correct, median delta error 25.949 points
and maximum 452.922 points. Historical coverage and signs agreed with
the [readout](REPORT.md).

Git establishes the sequence of committed evidence. It cannot demonstrate
prior nonaccess. The three real chunks are correlated, the two controls
are strong, and there is one new XL seed. The inherited Arrow hash omits
some layout and type information. This was a review and independent
recalculation from receipts, without another native measurement campaign.
The later full-count diagnostics are supplementary and outside the
reviewed commit.
