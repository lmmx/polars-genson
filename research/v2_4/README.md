# CFAR 2.4 research interface

[Experiment contract](protocol.md) · [Methods](methods.md) · [Review](REVIEW.md) · [Results](REPORT.md)

The interface forecasts a warmed inference or labels pipeline call on the
measurement host. It requires the data, access to the pinned implementation
and an offline instrumentation pass. Its inputs include actual structural
work, fork groups, task weights and physical reads. Only observations on
separate controls supply time prices.

* [Growth and the 127M vs 34M discrepancy](merge/README.md)
* [Short calls, time spent joining and overlap](schedule/README.md)
* [Reconciliation before composition](reconciliation.md)
* [Executable split](split.json), [source identities](results/manifest.json),
  [prices](model.json), [freeze](freeze.json), [forecasts](results/predictions.json),
  [measurements](results/measured.json) and [scores](results/score.json)

## Replaying evidence

Use the complete git history. From this directory with Python 3.12 and
Polars 2.0.0 run

```sh
python -m unittest discover -v
python -m merge.readout --check
python experiment.py audit
python pipeline.py project results/traces/cars-plain.json --out /tmp/cfar24-cars.json
```

Audit recomputes prices, forecasts, parity and errors, verifies freeze
hashes and runs the historical audit. Integrity success is independent
of predictor performance. Native-only tests skip when binaries are absent.
A fresh project output must have a new path. The compare command takes
two distillates and produces conditional forecasts. Check output parity
before using any decision.

## Building and capturing

Use Linux x86-64, a C compiler, Valgrind 3.24 with Callgrind headers,
Rust 1.101 and the pinned Cargo.lock dependencies. The builders create
disposable worktrees of 7b97888. The example and census hooks never
replace the shipped checkout. The release and recorder toolchains need
a consistent target directory.

```sh
export CARGO_TARGET_DIR="$PWD/target"
export CFAR_DRIVER="$CARGO_TARGET_DIR/release/examples/distill_driver"
python ../v2_3/bare.py
python build_inventory.py
python build_parity.py
python merge/build_census.py
python -m unittest discover -v

out=$(mktemp -d)
printf '%s\n' '{"a":1}' '{"b":2}' '{"a":3}' > "$out/rows.ndjson"
python pipeline.py distill "$out/rows.ndjson" --spec infer item default_ndjson --out "$out/d.json"
python pipeline.py project "$out/d.json" --out "$out/p.json"
```

Use UTF-8 NDJSON, JSON strings in a single selected Parquet column,
or a .array.json file as one input. For pipeline modes use non-null
labels strings in Parquet. See the spec arrays in the split. Older
distillates lack several witnesses and will be rejected. Use the
historical projectors to inspect those records.

For new experiments, regenerate controls and freeze a separate revision
before accessing any new test sources. Scripts in the two peer directories
describe their primitive probes. The controls command requires the pinned
c0 file, and the development replay needs only the already opened chunks.
The exact validation runner checks executable digests. Builds from other
directories can differ. The historical replay does not require matching
native files or the original data. This split is spent.
