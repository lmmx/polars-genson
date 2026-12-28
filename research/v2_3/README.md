# CFAR 2.3 research interface

This branch extends the frozen T4 research tree at 29822a6. The
[8c359c3 journal](https://github.com/lmmx/polars-genson/blob/8c359c3/docs/journal/2026-12-28-cfar-v2-2-projector-calibration-and-validation.md)
lives on a different history. [Diagnosis](diagnosis.md) explains why the
old XL slices straddled an execution switch. [Protocol](protocol.md) and
[split](split.json) specify the new experiment.

## Replay without native binaries

Use the repository root with Python 3.12 and Polars 2.0.0. A complete git
history is needed for integrity checks. Audit exits nonzero for inconsistent
receipts. Research targets that were missed are printed as false.

```bash
cd research/v2_3
python pipeline.py audit
python pipeline.py project --distillate results/xl.json
python pipeline.py calibrate --probes receipts/probes.json
python -m unittest -v
```

The live route test runs when the recorder is present. The historical audit
uses its original read-only entry point. No v2.2 file is regenerated.

## Capture new input

Requirements include a C compiler, Rust with the pinned Cargo dependencies,
Valgrind 3.24 with Callgrind headers and a Linux x86-64 guest. The scripts
create disposable worktrees at shipped 7b97888. The wall driver stubs out
measurement hooks in the example and uses the untouched library sources.
Its extra empty Cargo feature keeps the two library builds distinct even
when Cargo reuses the target directory.

```bash
export CARGO_TARGET_DIR="$PWD/target"
export CFAR_DRIVER="$CARGO_TARGET_DIR/release/examples/distill_driver"
python build.py
python bare.py
python -m unittest -v
printf '%s\n' '{"cmd":"infer","path":"../../bench/data/claims.parquet","col":"claims","mode":"claims_infer"}' > target/input.json
python pipeline.py distill --workload target/input.json --out target/sample.json
python pipeline.py project --distillate target/sample.json
```

Use a fresh output filename. Supported inputs are UTF-8 NDJSON (one
nonblank JSON string per line), one string column of Parquet, or a single
`.array.json` blob for inference. Pipelines need Parquet without nulls in
the selected column. Use a corresponding mode from split.json. For pipe
also supply an `avsc` path. Optional `full_limit` counts selected strings
and `route` can be sequential or parallel for inference diagnostics.
Unexpected fallbacks, missing phases, corrupt counters and dropped task
records should be investigated before using a prediction.

## Experiment provenance

* Split d7a6b54, diagnosis cfd8bd0 and pre-validation freeze 1f0f5ee.
  Only the published checksums and c0 were checked out of the pinned
  bench-data commit before the freeze. The additional XL sample uses
  120 new draws with seed 23091, generated afresh for each pass.
* Callgrind event totals from one worker are partitioned at stage boundaries.
  Real task observations at 1/2/4T verify scheduling. The projection uses
  counts and topology only. The scheduler records task sums after taking
  interval unions per worker, and non-task gaps after union across workers.
  This matters when Rayon executes nested work during forced schema rewrites.
* This guest reports AMD EPYC 7763. The v2.2 Haswell clock and IPC model
  cannot be taken as measurements of this machine. This revision prices
  stage Ir from independent c0 and generated controls. Stage rates absorb
  average branch, cache and allocation costs. The trace retains simulated
  branch and cache events for inspection. No PMU data, per-target wall fit,
  purge projection or new Lean proof is claimed. The captures use
  MIMALLOC_PURGE_DELAY=-1.
* The 1T probe uses five independent last-run captures after four warm-ups.
  The same protocol measures task stretch at 2/4T. For dispatch the probe
  subtracts the marked window from the wall time of a tiny synthetic call.
  This covers pool entry and return. It cannot model every preemption.
* Remaining limits include extrapolation of schema diversity from two
  slices, page splitting after re-encoding Parquet, unmarked inner parallel
  loops, and imperfect byte weights for uneven work. In the inherited
  pipeline harness, building the vector of raw row references is counted
  in the native read span and in Callgrind glue. Small stages can have
  substantial relative instrumentation error. Output checks use equal-thread
  schema or Arrow hashes and cannot prove semantic equivalence.

For a replay of the original run with its **exact** binaries, set DATA to
the directory containing the pinned Parquet files. The two forecasting
commands enforce the binary digests in freeze.json. Rebuilds can differ
in paths or toolchain. Use the standalone distill and project commands
for new binaries. Create separate calibration and freeze receipts in a
new research revision before conducting another experiment.

```bash
python probes.py "$DATA/c0.parquet" > target/new-probes.json
python pipeline.py calibrate --probes target/new-probes.json
python pipeline.py predict --data "$DATA" --out target/replay
python pipeline.py measure --data "$DATA" --out target/replay
python pipeline.py score --out target/replay
python pipeline.py audit --out target/replay
```

The two probe commands are optional and do not alter model.json. Predictions
and measurements are separate, write-once files. Reported deviations are
signed percentages for time and normalized time ratios, percentage points
for paired deltas. The 5% outside-band filter uses measured magnitude only
during scoring. Hash parity gates decisions separately. The projector ignores all target durations
and consumes no validation timing file.

## Additional checks

See the [reserve report](REPORT.md) and [independent review](REVIEW.md).
Run the post-freeze tests from this directory, using the complete git history.

```bash
python -m unittest discover -s checks -v
python checks/ablation.py
python ../../bench/claims_rows.py 120 target/reconstructed.parquet 2201
python checks/full_trace.py receipts/diagnostic_xl.json target/reconstructed.parquet
python ../../bench/claims_rows.py 120 target/reserve.parquet 23091
python checks/full_trace.py results/xl.json target/reserve.parquet
```

The last two trace checks require matching driver and source digests.
The validation timing sweep ran serially with no concurrent profiling.
Some independent Callgrind simulations overlapped each other. Durations
from those simulations have no role in prediction or scoring.
