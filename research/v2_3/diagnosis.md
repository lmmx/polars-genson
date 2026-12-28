# Where the missing work went

Source for the recorder is the shipped 7b97888, selected by the original
recorder patch. See `genson-core/src/schema.rs` lines 23, 245–282, 515–579
and 866–881 at that revision. The frozen split has 120 input strings for XL.
The earlier journal's proposed 16-row merge trigger is incorrect.

* `GENSON_PARALLEL` overrides the default. Otherwise the switch is **10 input
  strings**, independent of thread count and JSON byte length. Below 10 the
  same builder absorbs each document inside sequential rows. At 10+ the
  interned path runs task blocks of length ceil(n/(4P)), followed by ordered
  distinct-state merge. The number of tasks is ceil(n/block_len). A rejected
  interned parse can enter a second rows span. Treat that unsupported path
  explicitly as a capture failure.
* At 4 and 12 strings, v2.2 differentiated two different algorithms. Its
  15M instruction budget could then reduce the branch/cache trace to one
  sequential row. In compose_v2_2.py a missing low count makes alpha zero,
  and schema_sublinear returns the high count unchanged. Stream work is
  differenced against the more expensive sequential implementation. A zero
  high count would also zero the merge growth factor applied to native spans.
  Raising a merge coefficient cannot restore absent tasks.
* Even within the interned route, ordered unforced hash dedup and chunk
  construction preceded the merge marker. The forced-map merge has parallel
  per-distinct-row work **and** ordered serial absorption. Using task
  makespan alone as stage time discards that remainder. Identical schemas
  need not create one force task per input. The previous projector also
  overwrites earlier stage starts on repeat visits. Its summary emits
  actual_stage_sum_us, while compose_v2_2.py requests win_span_us with a
  zero default. Hence even the untagged-time correction adds zero.
* An inclusive symbol table filtered at 99.9% cannot certify an absent
  stage. The new recorder takes disjoint Callgrind client-request dumps
  on the worker, including the gaps. It checks every counter sum against
  Collected. A separate native binary schedule checks stage visits, task
  counts, actual window and the union of occupied intervals. Parallel task
  work is a sum across workers. Only their union is subtracted from span.
  The full window includes remaining glue such as arena destruction.
  No proof here depends on demangler spelling or absence in a top-N report.

The new sampler takes one exact sample for tiny inputs, otherwise two on
the target route, using at least 16 and 32 strings for XL when available.
This floor provides task coverage. It is separate from the 10-row route
test. Grow a slice on byte skew above 5%. No cache hit by workload name.
Counts, branch and simulated cache events now all come from those same
multi-row samples. The old budgeted single-row proxy is excluded.

Reproduce with `python ../../bench/claims_rows.py 120 xl.parquet 2201`
and `python diagnose.py xl.parquet`. The local Polars 2.0.0 encoding differs
from the frozen container SHA. The seed, generator, count and total JSON
bytes (154,474,659) match. This is a diagnostic reconstruction, never a
replacement for the blind result. Counterfactuals toggle only the route on
the same file. Timing spans in this diagnostic are single-run witnesses,
collected during build activity and excluded from calibration.

## Counterfactual results before recalibration

[Raw diagnostic matrix](receipts/routes.json) with all three thread counts.
At 9 vs 10 short rows the default changes from zero tasks to 4/5/10 tasks.
The 10-row merge accounts for 43,655 Ir. At 12 rows there are 4/6/12 tasks.
At 17, rounding gives 4/6/9. The true 120-row XL task counts are 4/8/15.

| XL input | Route | Row tasks 1/2/4T | Separate merge Ir | Schema hash |
|---|---|---|---|---|
| 4 | auto | 0/0/0 | absent | ba767bd02367c909 |
| 4 | parallel | 4/4/4 | 69,150,528 | ba767bd02367c909 |
| 12 | auto | 4/6/12 | 138,484,887 | 791e9e8f8985a53f |
| 12 | sequential | 0/0/0 | absent | 791e9e8f8985a53f |

The identical short input and identical 4-row XL sample both recover the
phase under the override. Disabling it removes the phase at 12. This
isolates path selection from sampling skew, CPU count and symbol handling.
