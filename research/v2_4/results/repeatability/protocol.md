# AA1 · repeatability contract before any study timings

**Question.** On this guest, can either design resolve a change of 5% in
the time of an installed, warmed inference call? The limit for a routine
comparison here is 64 independent starts per arm or 64 paired pools, eight
retained calls per label in each. This is a study budget, not a power
claim. Do not extend it in response to results.

The predecessor is [06785e6](https://github.com/lmmx/polars-genson/commit/06785e622003eeeaf6c7cfb8b6fd4826f27e1d81).
All measurements here are A/A. The [previous crossover](../paired_pool/README.md)
mixed two controls with a changed file. Here only the identical work is
resident. There is no changed file, model, price, new corpus, optimization,
core edit in the checkout, hardware choice or replacement score. In
particular these statistics are **different estimands** from the old
pooled medians. Preserve all prior verdicts.

## Inputs and order of disclosure

Only six already-opened plain files in the [D manifest](../row_fork/validation/manifest.json)
are allowed. Use 1T, 2T and 4T for each. This deliberately small scope
covers a short public input, a medium generated input and a longer
generated input at each step. All run the same flat interned path with a
100-builder cap. Hash each physical file before and after capture. Bind its
ordered-row identity, byte count, logical hash, schema and task inventory
to the original D trace. The two labels execute the same exact file.
A different D input, channel/plain, may check harness plumbing before the
lock. None of its timings enter the study.

| Role | Short | Medium | Longer | n per cell |
|---|---|---|---|---:|
| Size and diagnose | disasters | parcel | sequence | 32 + separate diagnostics |
| Confirm once | co2-concentration | verse | ledgerlines | 64 |

The two roles have disjoint identities. Confirmation holds out **new A/A
observations and source identities from sizing**. These three files were
already measured in D. They were absent from the prior post-D alias
crossover. The study makes no blind performance-validation claim.

1. Commit this protocol, both drivers' source, generation and analysis
   code and tests. Commit a second lock with their digests, binary hashes,
   input witnesses, machine, software, and three schedule digests.
2. Capture the sizing endpoint first, then the nested diagnostic. Commit
   both raw archives. Keep every process and every call including all
   warm-ups. No trimming, outlier removal, adaptive stopping or retakes.
3. Reconstruct sizing intervals, budgets and variance partitions. Commit
   these two records before collecting any confirmation timing. Seal the
   largest budget across the nine sizing cells for each contract.
4. Capture and commit the fixed 64-unit confirmation, bound to those
   records. Only then score and commit. Recompute everything from the
   archives and verify the Git ordering. Abort on broken integrity. A
   failed measurement gate is an admissible result.

## What is a replicate?

* **Fresh.** A label gets one new OS process, one preloaded vector and
  one newly constructed Rayon pool. Both arms have n distinct processes.
  Randomly permute all jobs in each time block. Do not pair observations
  by proximity or call number. Inference is on the difference of the
  mean log process medians. A pair of arms costs 2n processes.
* **Warm.** A new process gets one new pool and two separately loaded,
  byte-identical vectors. In that pool interleave A and B by quartets
  ABBA or BAAB. Warm both labels with one of each in random order.
  Retain two of each in randomized order. Cross which buffer holds A
  with which label starts the first retained quartet, once per combination
  in each block of four pool instances. Use one log ratio of medians
  per process-pool. A comparison costs n processes. The independent
  replicate is a newly initialized pool in its own process. Calls within
  one pool do not replicate deployment state.

In both contracts, build the scoped pool, witness all workers and warm
each label for four calls before its eight retained calls. Use the same
installed inference operation, configuration, allocator purge delay −1
and output checks. Wall uses monotonic nanoseconds around pool install
through return. Process CPU brackets that clock. Exclude build, input
loading, verification, output formatting and pool destruction. The first
call is archived. Neither contract estimates startup or full job latency.

One time block (epoch) comprises four replications of **every** cell.
Shuffle all 108 process jobs within it. Run serially under the exclusive
timing lock. Record parent start and end, process IDs, worker identities,
clock order, CPU quota, throttling counters and load. Equal weights apply
to independent units. A single machine can share thermal, allocator and
OS history across processes. Use a second standard error across balanced
time blocks to test sensitivity to local dependence. A single host
session cannot establish independence across days or hosts.

## Precision and rejection

For label X let x = log(median of the eight retained wall nanoseconds),
using the average of the two central calls. The point is the mean of b
minus the mean of a, or the mean of paired b−a in the warm design. Report
100 × (exp(point) − 1). For fresh use the unpaired Welch standard error
sqrt((var(a)+var(b))/n) with Satterthwaite degrees of freedom. For warm
use sd(b−a)/sqrt(n) with n−1 degrees of freedom. The arbitrary indices
within a fresh block have no bearing on its mean or standard error.

Also compute a t interval on the n/4 non-overlapping time-block mean
contrasts with n/4−1 degrees of freedom. Both intervals have the same
center. Use the **larger half-width**, on the log scale, for every test.
Report ordinary two-sided 95% intervals and family intervals with
two-sided alpha 0.05/9 for the nine cells of each deployment contract.
These are approximate t intervals. There are no independence assumptions
between cells for the Bonferroni split. No joint guarantee across both
contracts is asserted.

Each deployment contract passes only if **all nine held-out cells** meet
all three requirements at the fixed 64-unit ceiling.

1. Its family interval includes zero.
2. The complete family interval is strictly inside [log(0.95), log(1.05)].
3. Estimated power for a single prespecified comparison is at least 80%
   in **both directions** against zero using the two-sided pointwise
   5% test described above.

Estimate the third quantity with 4,096 seeded bootstrap draws of whole
time blocks, preserving processes, allocation, pairings and calls.
Center the resampled contrast at its empirical mean by subtracting the
observed contrast. Shift by log(0.95) or log(1.05). Recompute both
standard errors in each draw. Count an interval excluding zero in the
correct direction. Report centered null crossings and false exclusions
as diagnostics. This conditional location-shift exercise assumes the same
noise under intervention. It cannot prove power for an actual changed
workload or clear a decision boundary at exactly 5%. The Monte Carlo
standard error at 80% is about 0.63 percentage points. Few time blocks
and departures from stationarity can matter much more.

If neither contract passes, stop with the obstruction. Under no outcome
use the confirmation to reprice work, choose a different estimator, tune
the band, extend the sample or revise prior results.

## Planning before confirmation

Use the tighter radius d = log(1.05). Sweep integer multiples of four,
minimum 16. On the sqrt(n) scale use s from the unit variance above and
sB = 2 × sd(block means). For each proposed n use n−1 degrees of freedom
for the unit calculation (conservative for fresh Welch) and n/4−1 for the
block calculation. Hold the observed dispersions fixed.

* Find the first n where the larger t half-width is at most d at 95%
  pointwise and separately at the family level. This is a centered
  precision calculation. It does not assure an interval displaced from
  zero will fit entirely inside the band.
* For each calculation separately find the first n with at least 80%
  power using both tails of a noncentral t distribution at pointwise
  alpha 0.05 and noncentrality d × sqrt(n) / s or d × sqrt(n) / sB.
  Taking the maximum screens both requirements. The two analytic
  powers do not give the joint power of the wider-interval rule.
  The resampling test addresses that rule at the measured n.
* Report all four budgets per cell and their maxima. Repeat using the
  two individual 90th percentiles of the resampled dispersions as a
  sensitivity, without a confidence claim. Values above 64 are untested
  extrapolations. If the largest central budget is at most 64, report
  its confirmation prefix as a secondary check only. The primary
  confirmation always uses all 64.

Report disjoint groups of size 4/8/16/32/64 crossing the band, half-run
changes, leave-one-epoch-out ranges, lag-one epoch correlation, pooling
adjacent epochs, effects of swapping buffer roles, and dispersion using
the first 2/4/8 retained calls. For a diagnostic common mean-log target,
compare the variance treating calls or adjacent pairs as independent with
the variance of their per-process means. This design effect never
changes the median-based test. Overlapping summaries, tasks and calls are
never counted as extra independent samples.

## Process, pool and task diagnostics

The primary design has only one pool per process. Separate those
sources of variation **only in a diagnostic experiment** on sizing files.
For each contract, source and P use 12 fresh processes with three
sequential newly constructed and fully joined pools per process. Retain
one arm for the fresh process diagnostic and both for warm. Repeat these
schedules in separate processes with a disposable task-clock build.
Neither diagnostic binary run contributes an endpoint observation.

Use balanced nested sums of squares on log wall by process, pool within
process and call within pool. Also analyze the log arm median (fresh) or
log contrast (warm) by process and pool. On the clock build, use log
elapsed and log thread CPU of the actual 4P indexed row tasks, removing
each fixed task index's grand mean before nesting process, pool, call and
task. This matches the same row block across repeated invocations.
Require all six enclosing visits and the complete non-overlapping task
inventory for every call, including warm-ups. Duplicate or missing
markers fail. Measure the clock build's displacement from the bare build.

Report exact descriptive sums-of-squares shares and signed method-of-
moments components. At each level take the difference from the next
mean square divided by the number of lower observations per level unit.
The bottom component is its mean square. Fixed task effects cost L−1
degrees of freedom for L tasks. Keep negative estimates and report
delete-one-process ranges. This calculation assumes exchangeable,
uncorrelated random components. Task overlap, reused workers and
sequential pool order weaken that interpretation. Show pool position
medians. Process state and scheduler causes cannot be separated further.

In the clock build also partition wall into summed marked CPU/P,
marked elapsed minus CPU divided by P, row span minus marked elapsed/P,
and everything outside the row span. Verify exact reconstruction. Use
cov(component, wall)/var(wall) for a signed additive variance breakdown
that keeps covariances. A task variance share does not imply an equal
share of end-to-end latency.
