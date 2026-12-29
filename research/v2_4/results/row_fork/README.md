# CFAR 2.7.0 · 4T row-fork loss

**Experimental only.** Pooled 4T scaling improved. The ordering gate
failed at 2T. Public results and 4T coverage remain weak. See the
[score report](REPORT.md), [independent review](review.md), [protocol](protocol.md)
and [methods](methods.md). The [separate process control](../paired_pool/README.md)
explains why there is no defensible price change for the false STOP.

The parent is [2.5.0](../transfer/README.md). The [new interface](row_cost.py)
carries ordered block boundaries and full stage witnesses. It measures
a capacity loss on reference jobs with a fixed amount of numeric work.
On supported flat forks the projection replaces the old launch,
imbalance and return estimate together, once. It reports the unchanged
task demand, control dispersion and fallback reason. It never uses
the realized assignment or wall time of an input to forecast that input.

## Verify without native data

Use a complete history and the [previous dependencies](../transfer/README.md).
Run from this directory with Python 3.12, Polars 2.0.0 and PyArrow 27.0.0.

```sh
python -m unittest discover -v
python run_d.py audit
out=$(mktemp -d)
python cli_d.py project validation/traces/parcel-space.json --out "$out/project.json"
python cli_d.py compare validation/traces/parcel-plain.json \
    validation/traces/parcel-space.json --out "$out/compare.json"
```

The audit traverses earlier experiments and checks source and executable
digests, primitive tables, registered parser checks, membership receipts,
staging order, predictions and scores. The expected result has integrity
true, ordering false and promotion false. Native tests skip if the
matching binaries are absent. A comparison is conditional on a separate
semantic parity check. The [offline viewer](../inspection/README.md)
shows every decision and the individual blocks.

For a new capture, build [the 2.5 drivers](../transfer/README.md#fresh-captures)
and use a matching, separately calibrated research setup. With the
shared absolute target directory and Valgrind tools configured, run

```sh
python cli_d.py distill input.parquet --spec infer item default_ndjson --out "$out/input.json"
python cli_d.py project "$out/input.json" --out "$out/forecast.json"
```

The control prices are bound to a specific build. Do not assume
transfer across machines. The [scan adapter](../dispersion/build_scan.py)
and [clock observer](../../schedule/build_probe.py) live in disposable
release trees. Neither is used by an ordinary target timing sweep.

* [Roster](split_d.json) · [Prior exclusions](excluded.json) · [Freeze](freeze_d.json)
* [Sources](validation/manifest.json) · [Traces](validation/traces) · [Forecasts](validation/predictions.json)
* [All timing and parity records](validation/measured.json) · [Score](validation/score.json)
