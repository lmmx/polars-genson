# Short-call scheduling and overlap

**The missing wall time concentrates in repeated fork/join rounds.**
The ordered forced-map merge on r30 has 148 tasks in 27 separate groups.
One group is empty. The heaviest task in a group, worker activation and
waiting for the final join all constrain speedup. Giving every task a
share of one global pool hides these costs.

All evidence below is for development. The [frozen r30
trace](../../v2_3/receipts/full_r30_sites.json) retains its +4.68% total
instruction error, 1.365 ms forecast and 3.377 ms measured 4T wall.
This guest is an AMD EPYC 9V74 with a four-CPU quota. The new timings
measure this guest separately. Rust 1.101, genson-core 7b97888, Rayon
1.11, mimalloc, purge delay −1. The scripts build only disposable examples.

## What overlaps

[Raw event and bare calls](measurements/calls.json.gz) and
[recomputed summaries](measurements/summary.json). Values are medians
in ms. Within a process, skip two warm-ups and take seven steady runs.
There are nine processes per cell with counterbalanced execution order.
Bare uses the original Parquet input. The observer reads identical strings
as NDJSON and records a separate final call. The row count, UTF-8 bytes,
task groups and output hash match the [independent structural
census](../receipts/development/r30_sites.json). Every counterfactual
on r30 retained the same output hash.

| Per-call measurement | 1T | 2T | 4T |
|---|---:|---:|---:|
| Bare wall | 3.266 | 2.501 | 2.721 |
| Instrumented final wall | 3.264 | 2.488 | 2.732 |
| Parse stage | 0.616 | 0.371 | 0.266 |
| Merge stage | 2.511 | 2.000 | 2.326 |
| Ordered work outside force forks | 0.105 | 0.146 | 0.174 |
| Group entry to first task | 0.008 | 0.060 | 0.203 |
| Last task to collect return | 0.009 | 0.182 | 0.604 |
| Unoccupied between tasks or empty | 0.008 | 0.001 | 0.012 |
| Union of active force tasks | 2.396 | 1.566 | 1.276 |
| Force worker time summed across workers | 2.396 | 2.660 | 2.864 |
| Unused worker slots during the active union | 0 | 0.473 | 2.294 |

The recorder measures task unions per worker, accounting for nested
execution, and separately across all workers. In every call, the merge
equals ordered work plus the union plus the three disjoint gaps. The
last two rows are worker-ms and sum to P times the active union. Marginal
medians need not add. Unused slots count time outside **marked** tasks.
They include scheduling or unmarked work. On 4T the active union had
59.1% slot occupancy. A second clock on five of the nine captures found
98.3% thread CPU occupancy inside marked force intervals and only 54.5%
of total process CPU inside parse and force. The per-clock medians use
different sample sizes. CPU time includes runtime work in those scopes.
Instruction-level usefulness and OS sleep causes remain unobserved.
The instrumented final 4T call differed by a median +4.8% from its own
process's steady median. Bare timings carry the wall claim.

### Competing explanations

* **Pool creation.** The inherited driver constructs its pool before
  timing. On 4T the [independent probe](measurements/scheduler.json)
  measured 249 µs construction, 298 µs first install, 40 µs back-to-back
  dispatch and 75 µs dispatch after 5 ms idle. Construction and first use
  may overlap worker startup. Neither belongs in the steady forecast.
  Entry and return of the observed warm inference were 22 and 29 µs.
* **Granularity.** Vary only `max_builders` on the same ordered strings and
  forced route. At caps 25, 100, 400 and 2699 there are 108, 27, 7 and 1
  groups. With tracing off in the same diagnostic binary, 1T medians
  were 3.228, 3.205, 3.351 and 3.318 ms. At 4T they were **4.024, 2.734,
  2.189 and 1.564 ms**. Relative to cap 100, cap 2699 was faster in
  nine of nine paired 4T rounds (median −39.85%) and slower in all nine
  1T rounds. This intervention also changes lifetimes and the frequency
  of ordered absorption. It is a diagnostic, without a dispatch proposal.
* **Placement at fixed cap.** For 6,400 generated rows preserve each
  400-row parse block's multiset, the order of all 64 distinct items,
  bytes, task count and final hash. Put each block's four new items in one
  group, or spread one per group. Packed vs spread 4T active union was
  0.676 vs 1.240 ms. Bare paired median deltas were −0.17% at 1T and
  −20.16% at 4T (7/9 faster). Grouping recovers concurrency while also
  incurring wake and return costs.
* **Nested work.** Suppressing only the two parallel field-equality scans
  gave 2.914 ms at 4T (+7.09% median paired). That control did not
  recover the missing time. Other inner Rayon paths remain possible.
* **Cross-worker destruction.** The second [probe](measurements/retire.json.gz)
  clocks the drop of unadmitted forced builders. On r30 the observed
  4T median was 108 µs for 145 duplicates, 98 originating off the
  coordinator. Forcing the same bodies on the coordinator gave 43 µs,
  close to the 1T 42 µs. This control also changes allocation locality.
  Generated width 1, 4 and 8 cases give an incremental 409 ns/remote
  item at 2T and 433 ns at 4T. Only generated pairs price this term.
  Local destruction is already in ordered service.
* **Wake and return.** The [independent Rayon pulses](measurements/activation.json.gz)
  used four items at 4T with approximately 64 µs total body service.
  Flat demand took 18.15 µs back-to-back vs 43.22 µs following a 64 µs
  serial pause. Reversing a 40/8/8/8 µs pattern at zero requested pause
  moved wall from 47.68 to 73.82 µs, return tail from 0.23 to 31.87 µs
  and coordinator time off CPU from 0 to 41.81 µs. These results are
  consistent with a waiting coordinator sleeping or being descheduled.

## Projection contract

`project.fork(groups, task_ns, p, prices, stretch, ordered_ns=..., prior_ns=...)`
takes ordered per-group item weights and aggregate 1T **inside-task**
service. One parse or decode stage typically has one group. Forced merge
uses the structural census's `force_groups` with expanded node weights.
An empty list has no work. A list containing one empty group charges a
real empty collection. Missing topology or positive unweighted demand
fails. Installation is separate. The caller adds serial time once.

The scheduler uses a binary split budget from Rayon, owner stacks and
oldest-first stealing. It chooses the largest available subtree by
item count instead of attempting to predict the actual random victim.
Within each group, launch order statistics, gaps and return tail are
interpolated from measured primitives by item count, service, preceding
idle opportunity and the dispersion and orientation of weights.
Unavailable worker arrivals are right-censored at the fork end.
Probes span 1–100 tasks and 0–64 µs/task. Rates saturate at their
endpoints. Readiness starts at the idle control unless specified.
Between groups it uses the equal share of ordered service, previous
tail and excess of peak assigned work over ideal work. Empty or singleton
execution carries idle time forward. This approximates the hidden worker
state. `remote_drop(distinct - admitted, result, p, prices)` prices only
the extra remote cost assuming discards follow predicted task ownership.

A fixed-service ablation carries over the historical 3.151 ms tasked
1T merge budget and its 4T stretch. Perfect division yields 0.984 ms.
One weighted group gives 1.121 ms. Preserving the 27 groups raises the
barrier lower bound to 1.325 ms, with 1.540 ms assigned peak plus
0.995 ms scheduling time and 0.042 ms estimated extra destruction.
This mixes historical task service with current guest primitives solely
to expose model sensitivity. No historical result was rescored.

### Independent primitive check

The [first pass](EXPERIMENT.md) failed when uniform 25 µs tails were
applied to very short tasks. A [second pricing pass](prices.json)
varied granularity and readiness. [Forecasts](measurements/verification.json)
were committed at 764878a (peer 5fb87b1) before running [new control
lengths](measurements/verification_actual.json.gz). Both forecasts use
nominal synthetic body demand. These are scheduler checks only.

| Median absolute error | First | Revised |
|---|---:|---:|
| 1T | 2.91% | 2.81% |
| 2T | 11.54% | 9.90% |
| 4T | 26.65% | 12.76% |
| Pooled 2T and 4T | 16.65% | 10.37% |

All [108 cells](measurements/verification_scores.json) are retained.
At 13 items, reversal preserves the heavy positions. Pooling those
replicates leaves 96 distinct conditions, with pooled multiworker error
16.65% vs 9.99%. Worst revised 4T error was +40.25% on seven short
items after a pause. The forecast cannot identify individual preemptions
or the exact sleep state. Repeated commands on a different guest need
new primitive measurements. No model was adjusted on this check.

## Replay

Run in this directory after integration of the development census.

```bash
python -m unittest -v
python summary.py --out /tmp/schedule-summary.json
python price.py measurements /tmp/schedule-prices.json
```

To make new captures, set `CARGO_TARGET_DIR` to a shared build directory
and build the v2.3 bare driver there. Use a quiet Linux x86-64 host and
a new destination. The input must match the pinned development digest.
Durations in receipts are ns except the original bare driver seconds.

```bash
mkdir "$OUT"
python build_probe.py
python build_retire.py
python build_probe.py --wake
python compare.py "$DATA/r30.parquet" "$OUT/calls.json.gz"
python teardown.py "$DATA/r30.parquet" "$OUT/retire.json.gz"
python calibrate.py "$OUT"
python wake.py probe "$OUT/activation.json.gz"
python price.py "$OUT" "$OUT/revised.json"
python check_wake.py forecast "$OUT/prices.json" "$OUT/revised.json" "$OUT/verification.json"
python wake.py check "$OUT/verification_actual.json.gz"
python check_wake.py score "$OUT/verification.json" "$OUT/verification_actual.json.gz" "$OUT/scores.json"
```

Event tables are grouped by worker and contain stage, first task index,
count, monotonic start and end, thread CPU start and end. Clock 1 captures
only monotonic timestamps. Clock 2 adds CPU. Each wall row contains the
caller start, installed start, installed end, caller end and process CPU
delta. The final row in each diagnostic process carries the event trace.
