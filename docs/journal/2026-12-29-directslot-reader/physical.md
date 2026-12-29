# Physical qualification plan

Use [the refreshed comparison](current/README.md) and verify the current
#336 parent before running. The pinned head for this guide is `b07d875a`.
Keep `record-avro` disabled and leave the parent code unchanged.
Use this as a blocker check before committing a machine to the entire replay.
A successful subset cannot qualify the reader. Keep both the previous HOLD and
the new cloud scores. No merge or integration PR follows automatically.

## Lock the inputs and machine

1. Verify the research code tree and the live #336 head against the journal.
   Record exact SHAs and binary digests. A changed comparator requires rebuilding
   and repeating the paired comparison. Use the same Cargo.lock, release profile,
   symbols, Rust 1.101.0 and stock Valgrind 3.24.0. Run the original independent
   plain and allocation probes. Keep inference enabled, the decode and parallel
   overrides unset and the same tracked drops. Inspect hashes and final routes.
2. Resolve the shuffled fixture before claiming G1. Obtain the original artifact
   or a generator with pinned source, seed, input order and runtime. Archive its
   SHA-256 and provenance. Check 10,000 rows, 4,363,120 payload bytes, the original
   structural census, full schema hashes, and historical slice metadata.
   Use [the order-sensitive check](current/README.md#missing-shuffle-identification)
   on a proposed copy before placing it in the inputs directory. A schema
   match alone is insufficient. If unavailable, mark both cells and the 500-row
   slice missing. Mixed triage can still proceed.
3. Use an idle bare-metal Linux host. Record model, microcode, topology, NUMA,
   kernel, allocator, frequency policy, thermal status and background load. Pin a
   fixed set of physical cores on one socket with idle SMT siblings. Use the same
   placement for both arms, local memory and no quota. Reserve enough physical
   cores for the later 32-worker cases. Do not overlap compilation, profiling,
   instrumentation or another timed pair.

## First pass

Use the exact workload declarations, row selection and round counts of the
[original runner](../2026-12-29-directslot-qualification/run.py). Interleave
arms in the frozen order. One fresh process per arm per round, one warm-up
and three measured calls, through drain. Pool the recorded calls for each
arm's median and retain return, full, work and residual drain. Record process
high-water RSS from plain processes. Run allocation tracking separately from
entry to drain. Do not sum return and drop work. Keep outliers, all pairs,
and counterexamples. A diagnostic repeat cannot replace a failed primary.

| Workload | Threads | Decision vs current S1 |
|---|---|---|
| Mixed, original shuffled when recovered | 1, 4 | Full ≤ 1.05× + 0.2 ms, also 1T first 500 Ir ≤ 1× and simulated Bm ≤ 1.02× |
| PHP empties | 1, 4 | Full ≤ 1.05× + 0.2 ms, 1T first 500 Ir ≤ 1× |
| Giant churn | 1, 4 | Full ≤ 1×, allocation ≤ 1×, bailout, 1T first 16 Ir ≤ 0.95× |
| r90, c0, r70, s90 claims | 2 | Full ≤ 1.05× + 0.3 ms on each |

In a separate untimed diagnostic use a windowed PMU counter group for retired
instructions, cycles, branches and branch misses on the worker executing 1T
inference. Enable only around the existing call through drain, after load and
pool creation. Record raw counts, time enabled and time running. Use both the
500-row mixed slice and the full input plus spaced input as sensitivity.
Use paired orders, include an S1/S1 repeat and retain raw results. Investigate
multiplexing or migration separately. Do not treat whole-process perf counts,
hardware misses or virtualized wall times as the frozen simulated Bm metric.

## Escalation

Stop promotion on any failure. If first-pass evidence warrants more machine
time, replay the union of the previous and current failing cells as a priority,
including both thread counts of late mixed churn, string churn, nested empties,
sparse and required-drift cases previously flagged. The final qualification
still needs **all** frozen parity, routes, lifetime, memory, counter and
contract guards, including all 34 second-panel cells and the strict geometric
mean. No aggregate offsets a cell. Keep the original held-out labels historical.
Make a new primary run and preserve its identity. Never pool cloud and physical
samples or count missing inputs as successes.

## Commands for the subset

Use the [build and input instructions](current/README.md#running-each-side) up through the plain and
allocation binaries. Start with a fresh scratch path `q` without any `runs`
directory. Set `CPUS` to the chosen physical CPU list and `rev` to the measured
revision in the journal. Run from the repository root with the pinned
historical references available. Save the command output along with the machine
record. The [wrapper](narrow.py) filters the workload inventory only. It uses
the original collection and scoring functions, including G5 on all eligible
cells. The runner may schedule two simulated windows or two untimed checks
concurrently. Timed and allocation runs are serial.

```sh
set -eu
d=docs/journal/2026-12-29-directslot-reader
export DIRECTSLOT_BASE=b07d875a CPUS PYTHONDONTWRITEBYTECODE=1
test -n "$CPUS"
test "$(git ls-remote origin refs/pull/336/head | cut -f1)" = "$(git rev-parse "$DIRECTSLOT_BASE")"
test ! -e "$q/runs"
for stage in check cg wall; do
  python3 "$d/narrow.py" "$q" "$rev" "$stage" > "$q/$stage.log"
done
python3 "$d/narrow.py" "$q/runs" "$rev" report > "$q/triage.txt"
cat "$q/triage.txt"
```

The report always leaves promotion on HOLD. It lists S1 then the candidate.
Missing shuffled inputs are explicit. When escalating, use a separate
primary output directory so that the subset cannot replace a failure.
For an offline check on the historical receipts, run
`env -u DIRECTSLOT_BASE python3 "$d/narrow.py" docs/journal/2026-12-29-directslot-qualification/raw.jsonl 28400ee2 report`
and compare with [the archived subset](qualification/narrow-hold.txt).
