# Independent review of the transfer experiment

The reviewer used the control receipts, shipped implementation and
spent A inputs. No B generator or B blob was opened during review.

## 76103f6

The reviewer reproduced all 58 control records and the 17 stage checks.
Independent counterexamples uncovered wrapped synthetic keys that
bypass row_key, a malformed fresh-member count, and a coordinated
change to reader byte cuts that contradicted the decode partitions.
Commit 28dc653 restricts the extra path inventory to unwrapped interned
default NDJSON, checks object bounds and tests overlapping reader byte
prefixes against ordered decode and conform tasks. The intervention
now requires a positive preparation cost and body cost and matching
nonzero same-thread Arrow fingerprints across layouts. Tests exercise
the failures with existing controls and a 32-row repeated label input.

The original row correction clipped a negative 4T gap residual. The
reviewer identified mismatched quantities. Some workers can be active
during the measured launch. Subtracting the critical-path overhead
from time with no active workers is unjustified. The original [prices](prices.json)
and [checks](crosscheck.json) remain as development evidence only.

## a747eed

The independent reviewer verified the [ordered prices](prices_ordered.json),
[revised checks](checks_ordered.json), agreement of all common reader
hashes between the intervention and new boundary driver, prior audit,
runner and scorer. The new reader markers measure planning and array
assembly directly. No outside row stage remains between the phase
boundary and the indexed collect. Each task still includes local table
initialization. Reader cleanup after assembly remains unpriced separately.

The reviewer replayed the complete A evaluation with the original
observations and an exact copy of the 2.4 forecasts in the additional
model slot. The 2.3 and 2.4 scores matched the original fields. The 27
workloads and 36 pair cells were unchanged. The wrapper left the prior
split intact. No remaining pre-freeze blocker was reported.

## Independent reconstruction at 6959c15

Using the Git receipts, the reviewer verified 121 B source hashes, 156
prior hashes, seven binary identities and the complete freeze-to-score
sequence. All 42 traces existed at the forecast commit. They checked
2,412 timing-free stage entries, 4,158 raw and 3,024 retained native
observations, 126 arm checks and 72 paired output checks. Pooled and
source-balanced medians, both targeted improvements, decisions, block
sign and band changes, mechanism-balanced errors, interval inclusion
and widths all matched. The review found no scoring discrepancy.

The calculation also covered 636 interval formulas, 873 nonempty
stage budgets in each new model and the 87 changed stage-by-pool
budgets. All 42 ladders used two slices, the largest absolute byte
skew was 1.017%, and no high slice was the full input. Four decided
cells crossed the band across blocks, including two sign reversals.
Three pair intervals missed, on rotor key rotation at 1/2T and
ports reversal at 2T.

The reviewer also found 37/42 4T wall errors and 38/42 4T scale
errors below zero. The serial-route median error relative to the
measured time ratio falls from 24.3% to 6.41%, despite the remaining
90.06-point median absolute delta error. A small denominator and
large slowdown amplify modest wall errors. Coverage of key-order
changes is weak. The original mask controls show higher direct 1T
miss costs than the blended tariff, but the 2T contrast changes sign
at width 24. These are diagnoses after the score.

A separate reconstruction from raw probe receipts agreed on all six
row instruction prices, 12 worker rates and the 19 reader prices for
setup, ordered work, the two codecs, groups and parallel stretch.
43 of 72 pair magnitudes improved, 12 were unchanged and 17 worsened.
