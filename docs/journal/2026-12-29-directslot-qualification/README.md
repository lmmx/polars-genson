# Reproduce the comparison

Run at the repository root with Python 3.12, the pinned Git objects and Linux.
The [verdict](../2026-12-29-directslot-qualification.md) applies to the exact subjects
in [build.py](build.py). All generated Rust files and data stay in scratch space.

## Audit the receipts without benchmarking

```sh
d=docs/journal/2026-12-29-directslot-qualification
old=docs/journal/2026-12-29-directslot-integration
python3 "$old/audit.py"
tmp=$(mktemp -d)
cp "$d/raw.jsonl" "$tmp/"
python3 -B "$d/score.py" "$tmp"
for f in cells.tsv counters.tsv controls.tsv; do diff -u "$d/$f" "$tmp/$f"; done
```

[panel.py](panel.py) reads just the workload declarations and baseline rows at
`c033a83072bc3988013b69c4d5ecc243172501ac`. It checks membership and metadata before
combining identical file, column, mode and worker count. The rows for `pr336_mixed` and
`pr336_php_empties` also cover the original blind names prefixed with `blind_`.
The 21 churn entries are a view of the measured panels against current S1.
The 42 original blind entries retain their old receipts and timing definition.

Each line of [raw.jsonl](raw.jsonl) holds a stage and cell key followed by an ordered array
of process results. Arm IDs are the two Git prefixes. A sample holds a fast-path boolean,
the four durations in ms (return, full, drop work, drain), and the allocation counters
(count, requested bytes, absolute peak live bytes). Zero counter triples identify plain
binaries. The process high-water RSS is in MiB. Only the plain wall processes contribute
times and RSS. Only the separate allocation processes contribute memory counters.
Check records carry JSON, Avro and combined Arrow hashes in that order, and the JSON and
Avro route flags. Other records carry just Avro and Arrow hashes for the final result.
The manifest gives SHA-256 for each recovered input. Missing rows in [cells.tsv](cells.tsv)
carry historical reference dimensions and hashes only.

## Collect independently

Use a fresh directory. Have `valgrind` with Callgrind on PATH. Fetch `research/exact-ir-discovery`,
`research/perf-swarm-5-cost-model`, `research/directslot-l1-integration` and `refs/pull/336/head`
if the local object store lacks those objects. Keep the checkout's
fixture identical to the handoff. The first command block above sets `d` and `old`.

```sh
set -eu
q=$(mktemp -d)
git clone --single-branch --branch bench-data https://github.com/lmmx/wikidata-pq.git "$q/bench-data"
git -C "$q/bench-data" checkout --detach e8c97e1d2b5f66c296e1b880deb66d31b4aeb006
(cd "$q/bench-data" && sha256sum -c SHA256SUMS)
python3 -B "$old/replay.py" "$q/cases"
ln -s "$q/cases/pr336_corpora" "$q/inputs"
ln -s "$PWD/genson-cli" "$q/genson-cli"
manifest="$PWD/$d/inputs.sha256"
(cd "$q" && sha256sum -c "$manifest")
python3 -B "$d/build.py" "$q"
export CPUS=0-3
for stage in check cg wall control; do python3 -B "$d/run.py" "$q" "$stage"; done
mkdir "$q/results"
python3 -B "$d/score.py" "$q/results" "$q/runs"
```

The generator reuses the original 17 synthetics and Lean vectors. The fixture
`genson-cli/tests/data/claims_fixture_x30.jsonl` contains 30 rows. The old cost-model
generator took up to 200, hence the name `pp_claims_200.ndjson`. The c0 counter slice
takes the first 20 non-null claim strings of the pinned Parquet file. No unrelated
shuffled workload substitutes for `adv_shuffled_key_order.ndjson`. To complete that
gap, recover the source with provenance, verify its identity and place it under
`$q/inputs` before collection. A matching schema alone does not prove input identity.

The [probe checksums](probes.sha256) identify the four primary binaries and two supplemental probes. Build paths
and toolchain changes can affect these digests. The build uses two Git archives and the repository release profile, retaining symbols for
Callgrind. Empty features give each arm a different Cargo fingerprint. Both probes reuse
the archived input and configuration helpers and drop tracker. The source additions are
confined to the disposable copies. One unmeasured warm-up precedes three wall samples in
a fresh process per arm per round. S1 goes first in round one, then order alternates.
The frozen closure uses two rounds for c0, the fixture and s90, three elsewhere.
Extra previous-blind timings use three rounds and are diagnostic. Each allocation run
uses a fresh process and a single call. Allocation tracking spans call entry to completed
drain with no peak resets between phases. RSS includes input loading. Work can overlap
the call, so elapsed full wall cannot be reconstructed by adding work to return.

[score.py](score.py) compares unrounded medians, checks both routes, and scores every
applicable bound from the [freeze](https://github.com/lmmx/polars-genson/blob/c033a83072bc3988013b69c4d5ecc243172501ac/research/exact_ir/PR336-L1-CLOSURE-FREEZE.md#L60-L81)
against current S1. Raw samples remain available even when a bound fails. The seven
smoke slowdowns and one allocation flag receive six additional balanced pairs.
Controls compare the median within each process and report the median paired percent
change or MiB difference. A flag needs both primary excess and at least five of six
paired excesses over 2% or 0.2 MiB. This diagnostic rule never relaxes a frozen gate.

## Additional checks

The seventh archived parity test, `parity_adverse_and_blind_wikidata_corpora`, included
optional file loads. [adverse.py](adverse.py) makes missing files visible and runs the
test's available 1T and 4T cases with the same limits, including c0 forced sitelinks.
It reads the [cost-model generator and manifest](https://github.com/lmmx/polars-genson/tree/aa5e89739d89e5df19354a1fb10db42e015211c0/docs/journal/2026-12-26-cost-model)
and verifies the five generated NDJSON files against their original SHA-256 values.
The other cases use the real inputs above. The forced sitelinks cases use a separate
untimed probe with the original default builder limit. [forced.py](forced.py) asserts
that it is unset and leaves the claims limit intact. Run after building the plain binaries,
outside timing collection.

```sh
python3 -B "$d/forced.py" "$q"
python3 -B "$d/adverse.py" "$q" > "$q/adverse.tsv"
diff -u "$d/adverse.tsv" "$q/adverse.tsv"
```

For the additional mixed-key counters, repeat the same 1T 500-row invocation in L1/S1
then S1/L1 order. Keep each Callgrind output separate. Sum `Bcm` and `Bim` in the
`summary` row for the miss count. The primary self-cost excerpt lists the first ten
symbols per arm from `callgrind_annotate --show=Bcm,Bim,Ir --sort=Bcm --inclusive=no --threshold=100 --auto=no`.

```sh
for arm in 28400ee2 43610e93 43610e93 28400ee2; do
  env -u GENSON_PARALLEL -u GENSON_STREAM_DECODE GENSON_IN_PLACE=1 taskset -c "$CPUS" \
    valgrind --tool=callgrind --branch-sim=yes --cache-sim=yes --collect-atstart=no \
    '--toggle-collect=*infer_window*' --callgrind-out-file="$q/mixed-$arm-%p.out" \
    "$q/plain-$arm" "$q/inputs/mixed.ndjson" row default_ndjson 1 cg 500
done
```
