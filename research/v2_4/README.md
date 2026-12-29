# CFAR 2.4–2.7 · forecasting a warmed call

**Research only.** The new interface accounts for schema growth, actual
jobs and the time available for those jobs to overlap. Version 2.5 passed
its broad prospective test. Later, narrower tests exposed unreliable
decisions across processes. No model is promoted. Production, hardware
dispatch and the frozen [2.2](../v2_2) and [2.3](../v2_3) results are unchanged.

[Download the offline explorer](results/inspection/cfar-explorer.html)
· [Using the explorer](results/inspection/README.md)
· [Why the experiment stops here](results/paired_pool/README.md)

## What the two probes changed

The independent investigations were [reconciled before composition](reconciliation.md).
These are **development results** from the opened reserves.

* [Claims](merge/README.md) stayed on the same dispatch path. From 90
  to 2,699 rows, bytes grew 30.03×, distinct roots 15.72×, accepted
  states 6.13× and physical accumulator nodes 5.33×. A zero count of
  forced tasks hid 1,021 property callbacks, including 286 outer jobs.
  Their parallel regions contained 82% of merge instructions. Counting
  nested work once and using structural growth moved the estimate from
  127.235M to **34.265M instructions** against 34.208M measured.
* [Sitelinks](schedule/README.md) had a +4.68% total instruction error
  but a frozen 4T forecast of 1.365 ms against 3.377 ms. Pool creation
  was outside the timed region. The 148 tasks ran in 27 ordered groups
  and only three states were admitted. At 4T, entry and return gaps
  totaled about 0.807 ms and marked tasks occupied 59.1% of slots during
  active intervals. In a [same-host replay](receipts/development/comparison.json)
  the locally priced 2.3 forecast was 1.255 ms. The new forecast was
  **2.746 ms against 2.721 ms**. The historical timing remains separate.

The distillate requires stage visits, a read plan, task partitions and
an independent census. A verified empty stage can carry zero useful
work. Missing coverage fails validation. The projector uses prices from
separate controls, without target timings or realized worker assignments.

## Four prospective tests

Each experiment locked its roster, code, prices and gates before opening
new inputs, then recorded membership and forecasts before timing. All
four splits are now spent. The 185 arms and 354 paired comparisons share
63 sources. Compare models **within** each report. Workloads differ
across splits.

Wall time and scaling (4T time divided by 1T time) show median absolute
percentage error.

| Report | Interface and commands | Sources / arms / pairs | 4T wall | 4T / 1T | Outcome |
|---|---|---:|---:|---:|---|
| [A · 2.4](REPORT.md) | [Structural work and overlap](#cfar-240) | 13 / 27 / 36 | 9.07% | 9.18% | False GO on ledger layout |
| [B · 2.5](results/transfer/REPORT.md) | [Schema reuse and physical reads](results/transfer/README.md) | 16 / 42 / 72 | 11.37% | 7.30% | Passed pooled gates across nine mechanisms |
| [C · 2.6](results/key_service/REPORT.md) | [Repeated key lookup](results/key_service/README.md) | 14 / 56 / 126 | 12.27% | 13.90% | Failed scaling and decision coverage |
| [D · 2.7](results/row_fork/REPORT.md) | [Row scheduling](results/row_fork/README.md) | 20 / 60 / 120 | 7.33% | 6.58% | False STOP on parcel at 2T |

Paired errors are absolute errors in the signed percentage change, in
percentage points, across all pools including abstentions. A GO requires
matching outputs and a forecast interval wholly below −5%. A STOP
requires parity and an interval above +5%. The intervals are heuristic.

| Split | Median / P90 error | Interval hits | Median width | Correct / called / outside ±5% | Ties held |
|---|---:|---:|---:|---:|---:|
| A | 9.75 / 48.13 pp | 26 / 36 | 15.75 pp | 25 / 26 / 32 | 4 / 4 |
| B | 4.57 / 68.48 pp | 69 / 72 | 38.02 pp | 46 / 46 / 59 | 13 / 13 |
| C | 7.70 / 24.67 pp | 87 / 126 | 23.65 pp | 50 / 50 / 107 | 19 / 19 |
| D | 6.13 / 25.30 pp | 83 / 120 | 19.93 pp | 60 / 61 / 106 | 14 / 14 |

On B, public 1T error fell from 37.24% with 2.4 to 5.85% with 2.5.
Row-group paired error fell from 9.92 to 5.80 pp. Large slowdowns
were still difficult to quantify. The serial-route median error was
90.06 pp. On C all 50 calls were STOP, so C provides no test of GO
accuracy.

After C, [same-input controls](results/noise/README.md) and a
[fixed-work scanner](results/dispersion/README.md) motivated a 4T
scheduling experiment on top of 2.5. On D, wall error fell from 8.52%
to 7.33% and scaling error from 7.97% to 6.58%. Public inputs regressed.
The scaling gain survived dropping each source in turn but reversed
when the first timing block was omitted. At 4T the paired intervals
covered 37/40 with median width 48.62 pp. Only 12/34 larger changes
received a decision.

## Why stop

For parcel at 2T, all three D models predicted +21.17% for padding.
The observed −5.82% came from blocks of −1.67%, +5.75% and −25.57%.
The [follow-up crossover](results/paired_pool/README.md) confirmed 27.02%
more row instructions. In separate processes the new measured change
was +5.42% or +1.58% depending on which byte-identical baseline was
used. Comparing identical inputs crossed ±5% in 42/76 three-round
comparisons in separate processes and 13/76 interleaved in one pool.

Static work cannot identify the process state or worker readiness that
will be realized. Further price changes lack support. A new study must
first define whether the decision concerns independent processes or
paired calls in one warmed pool and measure uncertainty for that choice.
The crossover leaves the original verdict intact.

## Audit the series

From this directory use a full Git history, Python 3.12, Polars 2.0.0
and PyArrow 27.0.0. The last audit traverses all previous experiments.
Integrity should pass even though the D ordering and promotion gates fail.

```sh
set -e
for suite in . results/transfer results/key_service results/row_fork
do
    (cd "$suite" && python -m unittest discover -v)
done
(cd results/row_fork && python run_d.py audit)
```

## CFAR 2.4.0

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
