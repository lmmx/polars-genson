# CFAR 2.6.0 · repeated key service

**Not promoted.** This [controlled change](methods.md) reduced paired
error on field order, with worse 4T scaling and inadequate decision
coverage. See the [results](REPORT.md), [independent review](review.md)
and [diagnostic controls](../noise/README.md). The broader study
remains [2.5.0](../transfer/README.md).

The 2.6 distillate adds one histogram per logical task at every pool
to the existing structural, coverage and scheduling information. A
positive count means a key was found in the local dictionary after
its positional check failed. This event replaces an existing service
charge once. No elapsed time, observed worker placement or target
CPU time belongs in the production of a forecast.

## Reproduce

Use complete Git history and the [previous dependencies](../transfer/README.md).
From this directory, with Python 3.12, Polars 2.0.0 and PyArrow 27.0.0

```sh
python -m unittest discover -v
python verify_prices.py
python experiment_c.py audit
out=$(mktemp -d)
python cli_c.py project validation/traces/diamonds-rotate.json --out "$out/project.json"
python cli_c.py compare validation/traces/diamonds-plain.json \
    validation/traces/diamonds-rotate.json --out "$out/compare.json"
```

The audit checks the earlier experiments as well as this one. A true
integrity result and false promotion result are expected. Native tests
skip on a machine without the disposable binaries. Comparison outputs
require a separate equal-output check at each pool size. A distillate
for a different version is rejected.

For a fresh capture, build the [prior drivers](../transfer/README.md#fresh-captures)
using the same shared target directory. Add `python build_lengths.py`.
With the matching measured prices, use
`python cli_c.py distill input.parquet --spec infer item default_ndjson --out "$out/input.json"`.
A change in build identity requires new matching controls. No validation
split here can be reopened for fitting or rerun as a fresh test.

* [Protocol](protocol.md) · [Roster](split_c.json) · [Exclusion hashes](exclude.json)
* [Price book](prices.json) · [Lock](freeze_c.json) · [Source identities](validation/manifest.json)
* [Traces](validation/traces) · [Predictions](validation/predictions.json) · [Bare calls](validation/measured.json) · [Score](validation/score.json)
