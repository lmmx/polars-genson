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
