# AA1 · Can this benchmark resolve a 5% change?

**Stop. Neither deployment contract was precise enough at 64 independent
replications.** Both designs compared the same work with itself. Every
held-out point estimate was within ±5%. The uncertainty still allowed
larger differences in all nine fresh-process cells and seven of the
nine interleaved cells.

[Registered protocol](protocol.md) · [Freeze](records/freeze.json) · [All cells as CSV](readout/cells.csv) · [Variance components](records/components.json) · [Confirmation](records/confirmation.json)

| Deployment contract | Independent replication | Median absolute A/A change | Median interval width | Cells with ≥80% power | Passed all checks |
|---|---|---:|---:|---:|---:|
| Independent fresh processes | 64 new processes per arm, 128 total per cell | 3.46% | 28.09 pp | 0/9 | **0/9** |
| Interleaved in one warmed pool | 64 new process-pools per cell, each running both labels | 0.57% | 12.14 pp | 4/9 | **2/9** |

A cell is one source at one thread count. Each contract required **9/9**.
Widths in percentage points use 95% simultaneous intervals within each
contract. Take the wider of the independent-unit interval and the
interval across chronological blocks. It must include zero and fit
strictly within ±5%. Also require ≥80% estimated power to distinguish
both a −5% and a +5% change from zero in a single prespecified test.
This tests measurement precision. A change exactly on a decision
boundary cannot be expected to clear that boundary reliably.

![Estimated change, two interval widths and lower directional power for the 18 held-out A/A comparisons](readout/intervals.svg)

Only **verse 2T** at +0.05% [−4.25%, +4.54%] and **ledgerlines 2T** at
+0.35% [−3.07%, +3.89%] met all three requirements in the warmed pool.
Their lower directional powers were 92.2% and 99.1%. Combining adjacent
time blocks as a sensitivity widens the verse interval to [−5.39%, +5.80%].
The two successes provide little basis for a general 2T claim. Neither
contract passed a 4T cell.

## Measurement unit

Each process constructs its pool and warms each label for four calls.
Retain eight per label. The measured operation starts at pool install
and ends on return. Inputs, pool construction, output checks and
destruction are outside the clock. Even a fresh process measures a
**warmed inference call**. There is no estimate of cold-start latency.

* **Fresh** uses one vector and one process for each label. Randomize
  process order. Compare the means of log within-process medians with
  an unpaired Welch interval. One arm's 512 retained calls supply 64
  independent starts.
* **Warm** loads two byte-identical vectors separately. Balance which
  buffer holds each label and interleave calls in ABBA and BAAB
  quartets. Form one log ratio of arm medians per pool and use paired
  inference across independent pool instances. The median within-cell
  correlation of the two log medians was 0.76.

In both cases exponentiate the mean log contrast, subtract one and
report a percentage. Within-process repeats alone cannot measure uncertainty across
deployment contexts. The old
pooled medians remain separate. The [lock](records/freeze.json) fixes the
machine and software. The five eligible CPUs shared a four-CPU quota.
Cgroup throttling counts and throttled time did not increase during
any capture. Other scheduling and guest state remain unobserved.

### How often did identical work appear to change by over 5%?

Within each held-out cell, subdivide the ordered epochs into disjoint
groups of each size. These are point estimates, without an interval
decision. Different rows below reuse the same observations.

| Independent units per label | Fresh | Warm |
|---:|---:|---:|
| 4 | 102/144 | 76/144 |
| 8 | 47/72 | 33/72 |
| 16 | 23/36 | 7/36 |
| 32 | 8/18 | 2/18 |
| 64 | 0/9 | 0/9 |

For example, the two independent halves of fresh ledgerlines at 4T
gave −5.89% and +6.00%. All 64 gave −0.12% with a simultaneous interval
of [−16.14%, +18.96%]. In warmed CO₂ at 2T the A-loaded-first and
A-loaded-last subsets gave −1.59% and +6.45%. Those are different
subsets of processes. They cannot establish a causal loading-order
penalty.

## Budget for a 5% comparison

The [sizing record](records/planning.json) was sealed before confirmation.
The three development sources were disasters, parcel and sequence.
The three held-out A/A controls used co2-concentration, verse and
ledgerlines. All six plain inputs were already open in D. None of the
confirmation identities was in the [earlier crossover](../paired_pool/README.md).
The following entries are **median / maximum n across nine cells**, in
fresh processes **per arm** or paired pools **total** for a single cell.

| Dispersion used | Contract | 95% half-width ≤5% | 80% detection | Simultaneous half-width ≤5% | Largest requirement per cell |
|---|---|---:|---:|---:|---:|
| Sizing, n = 32 | Fresh | 272 / 800 | 548 / 1,628 | 536 / 1,596 | **548 / 1,628** |
| Sizing, n = 32 | Warm | 48 / 392 | 92 / 788 | 96 / 780 | **96 / 788** |
| Held-out, n = 64 | Fresh | 260 / 948 | 528 / 1,920 | 520 / 1,892 | **528 / 1,920** |
| Held-out, n = 64 | Warm | 48 / 168 | 84 / 332 | 92 / 336 | **92 / 336** |

The 80% column takes the larger of two noncentral t planning estimates,
one for independent deployment units and one for balanced time blocks.
Each half-width uses the tighter log radius log(1.05), assuming a
centered estimate. The last column takes the maximum **within** each
cell before aggregation. Its worst sizing cases were disasters 2T
(fresh) and disasters 4T (warm). With the 90th-percentile dispersion
sensitivity those maxima become 2,784 and 1,172. The two projections
changed materially on confirmation. Values above 64 are **untested
extrapolations**. They supply no sample-size guarantee.

The actual power check resampled 4,096 sequences of whole epochs with
the joint interval rule, using both signed 5% shifts. Median lower
directional power was 11.7% fresh and 66.1% warm. This is conditional
on the observed noise surviving an intervention. There was no real
intervention. Few blocks, changing load and one guest session limit
transfer. [Full method and stopping criteria](protocol.md#precision-and-rejection)

## What varied inside a process?

A standard run has one process per pool, so it cannot separate those
effects. The [nested control](records/nested.json.gz) used 12 processes
per sizing cell, contract and build, each with three sequential pools.
The old workers were joined before the next pool began. The bare build
measured call durations. The separate clock build recorded wall and
thread CPU for the same 4P row blocks and verified all six stage visits.
No instrumented call contributed to an endpoint interval.

The following are equal-weight **means of within-cell sums-of-squares
shares** across nine sizing cells, on the log scale. The last two rows
remove each fixed task index's mean to avoid counting block shape as
jitter. The rows have different denominators.

| Quantity | Process | Pool within process | Call within pool | Task within call |
|---|---:|---:|---:|---:|
| Fresh bare call wall | 38.0% | 13.3% | 48.7% | — |
| Warm bare call wall | 33.2% | 9.2% | 57.7% | — |
| Fresh log arm median | 71.5% | 28.5% | — | — |
| Warm log ratio of medians | 35.9% | 64.1% | — | — |
| Fresh task CPU | 9.9% | 5.1% | 20.2% | 64.8% |
| Warm task CPU | 10.2% | 4.0% | 20.2% | 65.5% |

The [component tables](records/components.json) also report signed
method-of-moments variances and drop-one-process ranges. Median process
and pool components in squared natural-log units were 0.1351 and 0.0730
for a fresh arm median, versus 0.0023 and 0.0388 for a warm contrast.
The latter process estimate was negative in three cells. Removing one
process could yield a negative estimate in five. Shared process state
largely cancels in the paired contrast, but its exact residual is weakly
identified. Pool position and memory history remain confounded.

Residual same-index task CPU variances were 0.2177 fresh and 0.1904
warm. These do not add directly to wall variance. In the separate 4T
clock measurements, the covariance shares of end-to-end wall variance
averaged 13.0% and 7.6% for summed task CPU divided by four. Unoccupied
row capacity, including launch and return, accounted for 48.9% and
36.1%. The rest lay in elapsed versus CPU differences and work outside
the row stage. Traced versus bare median wall displacement across
cells ranged from −19.3% to +24.6%. The clocks support a decomposition
of those instrumented runs only.

Increasing retained calls from two to eight reduced median contrast
dispersion on the log scale from 0.611 to 0.399 fresh and 0.342 to
0.153 warm on confirmation. For the separate mean-log diagnostic,
treating repeated calls as independent understated variance by a median
factor of 3.06 fresh and 1.11 warm. Neither repeated calls nor task
counts can substitute for independent starts.

## Evidence sequence

| Checkpoint | Contents |
|---|---|
| `4ffc284` → `0900f56` | [Contract](protocol.md), tests and [lock](records/freeze.json) |
| `c311536` | [Sizing calls](records/sizing.json.gz) and [nested clocks](records/nested.json.gz) |
| `3228ca5` | [Sample budgets](records/planning.json) and [variance partitions](records/components.json) |
| `4bfc2d1` | [Held-out calls](records/confirmation.json.gz) |
| `f6679e8` | [Both precision verdicts](records/confirmation.json) |

There were 3,024 processes, 3,888 pool instances and 64,800 calls in
total, including warm-ups and diagnostics. The observer captured 108,864
row tasks. All earlier results remain at their original values. Stop
here with unresolved process, pool and within-call variability at the
registered budget. No change to the performance interface, coefficients,
hardware policy, corpus membership or previous decisions follows.

## Reproduce the measurements

Use a full Git history on the research branch. Start from
`research/v2_4/results/repeatability`. The five original record groups
are immutable. The replay of these records requires neither the native
binaries nor any corpus download. The reference environment had CPython
3.13.5 with NumPy 2.2.4 and SciPy 1.15.3. Keep numerical library workers
at one to avoid concurrent background work.

```sh
export OPENBLAS_NUM_THREADS=1 OMP_NUM_THREADS=1 MKL_NUM_THREADS=1
python3.13 -m venv "$HOME/aa1-analysis"
py="$HOME/aa1-analysis/bin/python"
"$py" -m pip install numpy==2.2.4 scipy==1.15.3
"$py" -m unittest discover -v
"$py" study.py audit
```

The audit verifies the Git sequence, source and data witnesses, exact
schedules, process and worker identities, all warm-ups, checksums and
clock boundaries, then reconstructs the variance partitions, budgets,
bootstrap draws and decisions. It checks prior research against
`06785e6`. A passing audit concerns integrity. The two precision
verdicts are separate fields.

The [second calculation](readout/check.py) reads the archives directly.
It uses SciPy’s test routines to verify the intervals, power calculations,
144 budget thresholds and both decisions. It checks 108 nested variance
tables by successive reductions in residual sums of squares. The
[chart and CSV generator](readout/publish.py) only reads the frozen
summaries.

```sh
"$py" readout/check.py
"$py" readout/publish.py
git diff --exit-code -- readout/cells.csv readout/intervals.svg
```

### New replication of the registered procedure

Use an otherwise quiet Linux x86-64 machine, Rust 1.101.0 and the pinned
Cargo.lock dependencies of `7b97888`. Do not run two benchmark jobs at
once. Keep the analysis environment above. Point `DATA` at an existing
directory containing the six plain Parquet files from D. If needed, the
following rebuilds **only those files**. It uses the generator and
CSV reader at the old revision, checks both logical and physical
digests, and rejects different bytes. Only the two selected blobs from
Vega commit `d6242eb1a61366ad9a1ff8ad6b7a50680bf3d171` are read.

```sh
work=$(mktemp -d)
git clone --no-checkout https://github.com/vega/vega-datasets.git "$work/vega"
python3.12 -m venv "$work/recovery"
"$work/recovery/bin/python" -m pip install polars==2.0.0 pyarrow==27.0.0
DATA="$work/six"
"$work/recovery/bin/python" recover.py "$work/vega" "$DATA"
```

The disposable build uses the same release core in two examples. Only
the diagnostic copy gets the observer hooks. No source in the main
checkout is patched. Output goes to a new directory outside the
repository. The replicate command writes its own hashes and plan before
confirmation. It cannot overwrite the reference records.

```sh
export CARGO_TARGET_DIR=$(mktemp -d)
"$py" build_repeat.py
out=$(mktemp -d)/records
"$py" study.py replicate --data "$DATA" --out "$out"
"$py" study.py audit --out "$out"
```

An independent run measures the new host and software build. It cannot
replace the frozen observations. The six inputs are spent and the
measured precision is specific to this call shape and time window.
