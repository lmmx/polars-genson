# Physical qualification plan

Use [the refreshed comparison](current/README.md) and verify the current
#336 parent before running. The pinned head for this guide is
[`b07d875a`](https://github.com/lmmx/polars-genson/commit/b07d875aee9b0842447b80aa8f43aae10f0b5da8).
Use the [reviewed research candidate](current/review.md) at
[`f74dbb59`](https://github.com/lmmx/polars-genson/commit/f74dbb59971491f47dfc6668eda915b9e574339b),
core tree `6fd551a8b140bde798166ef407cd28c2d7397b23`.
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

The first pass has 12 wall and allocation cells and four counter
slices. Without the shuffled artifact the counts are ten and three.
This is the smallest subset covering every G1–G4 bound. Include
the relevant G5 checks on these same cases.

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

On each eligible cell retain the original G5 limits. Peak live bytes
can rise by at most 0.5 MiB, process high-water RSS by at most 5% plus
3 MiB, and requested allocation by at most 0.2 MiB where S1 requests
at least 0.5 MiB. Giant churn retains the stricter allocation check.
S1 and the candidate must both take the expected path in every sample.
Keep the serialized and Arrow parity tests on both sides.

Repeat the 1T stock mixed and PHP counters in reversed and then primary
order after the primary collection. Keep the first result decisive,
retain all three and disassemble the actual binary if the direction
depends on the build. Check both reader contexts and the whole window.
Different code addresses can alter even the magnitude of the held excess.

In a separate untimed diagnostic use a windowed PMU counter group for retired
instructions, cycles, branches and branch misses on the worker executing 1T
inference. Enable only around the existing call through drain, after load and
pool creation. Record raw counts, time enabled and time running. Use both the
500-row mixed slice and the full input plus spaced input as sensitivity.
Use paired orders, include an S1/S1 repeat and retain raw results.
Also check PHP 500 because of its observed simulated Bm increase. A
separate instruction-cache or front-end measurement is useful if the
processor supports it. The compiled reader is 434 bytes larger than
held L1 here. Keep the primary event group small enough to run together.
Investigate multiplexing or migration separately. Do not treat whole-process perf counts,
hardware misses or virtualized wall times as the frozen simulated Bm metric.

## Escalation

Stop promotion on any failure. The [order and worker counts](current/qualification/priority.tsv)
cover the 15 distinct failed cells across both cloud comparisons. Giant
churn 1T and r90 claims 2T failed in both. On the updated comparison,
giant churn 1T and s90 descriptions 1T exceeded their bounds in every
primary round. The latter is a separate job from s90 claims 2T.

If the [first 12](current/qualification/narrow.txt) warrant further
diagnosis, run [nine additional cells](current/qualification/follow.txt).
They cover s90 descriptions at 1T and 4T, the 40-field shuffle at 2T,
sparse and required drift at 4T, nested empties and string churn at 1T,
and late mixed churn at 1T and 4T. These include [all six earlier
second-panel failures](current/held-follow.txt). Each has a full-time
upper bound of 1.08× S1 plus 0.3 ms. Keep all G5 and expected-route
requirements. The 40-field case cannot fill the G1 shuffle gap.

Full qualification still requires **all** 109 parity and lifetime cells,
13 counter slices, controls and contract checks. This includes all 34
second-panel cells and their strict geometric mean below 1.00×. No
aggregate offsets a cell. Keep the original held-out labels historical.
Make a new primary run and preserve its identity. Never pool cloud and
physical samples or count missing inputs as successes.

## Commands for the subset in Bash

Use the [input instructions](current/README.md#running-each-side) through
verification of the manifest. Start with a fresh scratch path `q` without
any `runs` directory. Build only the two measured subjects. Set `CPUS` to
the chosen physical CPU list. Run from the repository root with the pinned
historical references available. Save the command output along with the machine
record. The [wrapper](narrow.py) filters the workload inventory only. It uses
the original collection and scoring functions, including G5 on all eligible
cells. The runner may schedule two simulated windows or two untimed checks
concurrently. Timed and allocation runs are serial.

```sh
set -eu -o pipefail
d=docs/journal/2026-12-29-directslot-reader
rev=f74dbb59
export DIRECTSLOT_BASE=b07d875a CPUS PYTHONDONTWRITEBYTECODE=1
test -n "$CPUS"
test ! -e "$q/runs"
test "$(git ls-remote origin refs/pull/336/head | cut -f1)" = "$(git rev-parse "$DIRECTSLOT_BASE")"
python3 "$d/current/variants.py" "$rev" HEAD
if test -f "$q/inputs/adv_shuffled_key_order.ndjson"; then
    python3 "$d/current/search/fixture.py" "$q/inputs/adv_shuffled_key_order.ndjson" > "$q/shuffle.txt"
fi
for arm in "$DIRECTSLOT_BASE" "$rev"; do
    python3 "$d/probe.py" "$q" "$arm" plain
    python3 "$d/probe.py" "$q" "$arm" alloc-build
done
python3 "$d/fingerprints.py" "$q" "$DIRECTSLOT_BASE" "$rev" > "$q/features.tsv"
{
  date -u
  uname -srmo
  lscpu
  lscpu -e=CPU,NODE,SOCKET,CORE,ONLINE
  taskset -c "$CPUS" sh -c 'taskset -pc $$'
  grep -m1 '^microcode' /proc/cpuinfo || true
  rustc -Vv
  valgrind --version
  git rev-parse HEAD "$rev" "$DIRECTSLOT_BASE"
} > "$q/host.txt"
for stage in check cg wall; do
  python3 "$d/narrow.py" "$q" "$rev" "$stage" > "$q/$stage.log"
done
python3 "$d/narrow.py" "$q/runs" "$rev" report > "$q/triage.txt"
cat "$q/triage.txt"
mkdir "$q/repeats"
python3 - "$q" <<'REC'
from pathlib import Path
import json, sys
base = Path(sys.argv[1])
with (base / "repeats/panel.jsonl").open("x") as pairs:
    for name in ("pr336_mixed_500", "php_empties_500"):
        path = base / "runs" / f"cg-{name}-1.json"
        print(json.dumps([path.stem, json.loads(path.read_text())]), file=pairs)
REC
python3 "$d/repeat.py" "$q" "$rev" "$q/repeats" | tee "$q/repeats/counts.txt"
```

The report always leaves promotion on HOLD. It lists S1 then the candidate.
Missing shuffled inputs are explicit. When escalating, use a separate
primary output directory so that the subset cannot replace a failure.
For an offline check on the historical receipts, run
`env -u DIRECTSLOT_BASE python3 "$d/narrow.py" docs/journal/2026-12-29-directslot-qualification/raw.jsonl 28400ee2 report`
and compare with [the archived subset](qualification/narrow-hold.txt).

### Optional follow-up

Use the same scratch path and executables after the first pass. The two
lists have disjoint run filenames. These commands only select the nine
additional cases. Run them once, serially, with the same host controls.

```sh
for stage in follow-check follow-wall; do
  python3 "$d/narrow.py" "$q" "$rev" "$stage" > "$q/$stage.log"
done
python3 "$d/narrow.py" "$q/runs" "$rev" follow-report > "$q/follow.txt"
cat "$q/follow.txt"
```

Both reports also accept a saved full-run `raw.jsonl` in place of
`"$q/runs"`. [The offline audit](current/check.sh) compares both
subsets with the historical and current receipts.
