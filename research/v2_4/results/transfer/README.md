# CFAR 2.5.0 · row reuse and physical read transfer

[Design](design.md) · [Methods](methods.md) · [Review](review.md)
· [Results](REPORT.md) · [Locked inputs](freeze_b.json)

This offline research interface extends [2.4.0](../../README.md).
The complete prior source lock includes every file outside its results
tree with a measured-code extension. This directory keeps the old
experiment intact and carries an independent new lock. Use the version
matching the distillate. The [development controls](controls) and
[primitive prices](prices_ordered.json) contain timings from this guest.
An elapsed time from a projected workload never enters its forecast.

## Reproduce without data or native builds

Use the complete Git history, Python 3.12, Polars 2.0.0 and PyArrow
27.0.0. Run the following here.

```sh
python -m unittest discover -v
python runner.py audit
out=$(mktemp -d)
python pipeline_b.py project validation/traces/airports-plain.json --out "$out/airports.json"
python pipeline_b.py compare validation/traces/vectors-known.json \
    validation/traces/vectors-known.groups.json --out "$out/groups.json"
```

The audit reconstructs old and new prices, hypotheses, forecasts, parity
checks and scores for all three models. It calls the previous audits and
checks staging order. Its exit status describes evidence integrity.
The JSON gate fields describe forecast performance. Native-only tests skip
without drivers. Compare outputs are conditional on separate semantic
parity. The evaluator blocks actions on unequal or missing parity.

The recorded models, forecasts and timings can be inspected separately.

* [Frozen roster](split_b.json), [historical exclusions](exclusion.json)
  and [source hashes](validation/manifest.json)
* [Timing-free traces](validation/traces) and [point forecasts,
  decisions and intervals](validation/predictions.json)
* [Uninstrumented blocks and parity](validation/measured.json)
  and [complete score](validation/score.json)

## Fresh captures

Use the [same build sequence](../../README.md#building-and-capturing)
and environment as 2.4.0, with a shared absolute CARGO_TARGET_DIR
and CFAR_DRIVER. From this directory additionally run

```sh
python build_reuse.py
python pipeline_b.py distill /path/to/input.parquet --spec infer item default_ndjson --out "$out/trace.json"
python pipeline_b.py project "$out/trace.json" --out "$out/estimate.json"
```

For a known-schema pipeline the spec is
`pipe labels map_labels_pipe labels.avsc`. Use the Polars and Arrow
versions above. The command requires UTF-8 text, a native capture,
Valgrind with Callgrind and the pinned driver set. Price books retain
the census build hash. Rebuilt programs may differ across directories,
so a replacement needs its own matching, versioned calibration.

For a new research experiment, collect probes under a fresh output
tree. Run build_reader.py and build_boundary.py for controls only.
The instrumented intervention changes fanout in that disposable tree.
It is excluded from the target binary set used for timing. The
programs probes.py, reader_probe.py, vocabulary.py, intervene.py and
ordered.py supply the [calibration](book.py), with crosscheck.py for
the development checks. Use exclusion.py with the bench-data clone
and the A input directory. The split runner intentionally refuses
to overwrite the locked B study. Both A and B are now spent.
