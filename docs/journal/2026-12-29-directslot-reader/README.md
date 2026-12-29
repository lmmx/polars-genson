# DirectSlot L1 reader experiments

**For the updated #336 at `b07d875a`, start with [the current guide](current/README.md).**
It contains the baseline selector and build commands, with a separate
[candidate self-review](current/review.md) and [physical plan](physical.md).
Leave the selector unset for the initial series below.

The first research branch starts at [the HOLD](../2026-12-29-directslot-qualification.md)
(`a9e69b7`). Keep that decision and all its failed cells. The original comparator is
the initial head of [#336](https://github.com/lmmx/polars-genson/pull/336),
`43610e9329c902dcc310bcc578c5e960a3cf8623`. The old reader is `28400ee2`.
Use the same [closure guards](https://github.com/lmmx/polars-genson/blob/c033a83072bc3988013b69c4d5ecc243172501ac/research/exact_ir/PR336-L1-CLOSURE-FREEZE.md#L60-L81)
against current S1. No new blind claims. Do not promote a screen to qualification.

## Method fixed before measuring the alternatives

* Run the [HOLD setup](../2026-12-29-directslot-qualification/README.md#collect-independently)
  through the build of both immutable arms, retaining the original assertions, checkout
  and manifest. Use the same scratch directory `q` and `CPUS=0-3`.
* Each experimental code commit identifies a disposable source archive. Build its plain
  and allocation binaries separately. The probe, features apart from the per-revision
  package fingerprint, release profile, 1T window and row limits stay fixed. Use Rust
  1.101.0, Valgrind 3.24.0, Python 3.12 and Linux x86-64. Each record includes the
  binary SHA-256. Independent processes can vary slightly, including hash table
  behavior, so retain all individual measurements.
* For the screen, compare the first 500 mixed rows in S1/experiment, experiment/S1,
  S1/experiment order. Use Bcm+Bim for total simulated misses. Keep every pair
  against the 1.02 bound and every Ir comparison. Also check PHP empties, wide
  shuffle, sparse and required drift. Capture exclusive branch sites in the mixed
  reader with Callgrind instruction dumps. `sites` contains misses, instruction
  address, Bc, Bcm, Bi, Bim and function. Exclude inclusive call records.
  A branch in an inlined function can appear in its caller. Address layout can
  change predictor collisions. Neither a single symbol nor a simulation establishes
  physical cost.
* Run distinct counted-reference parity and allocation checks on full inputs at
  1T and 4T where defined, including numeric and string churn. Check routes and
  output hashes against the HOLD receipts. The allocation window includes all
  tracked drops. Ignore durations and RSS in screens. Rejected implementations
  remain available by commit. Advance only a credible candidate to the full replay.
* Keep the historical panels, the new deterministic comparison and cloud lifetime
  results separate. No defaults, L2Q, Avro implementation or thresholds change.

From the repository root, use a new output directory for each run. For the initial
HOLD replication set `rev=28400ee2` and skip both builds below.

```sh
d=docs/journal/2026-12-29-directslot-reader
export CPUS=0-3 PYTHONDONTWRITEBYTECODE=1
mkdir "$out"
python3 "$d/probe.py" "$q" "$rev" plain
python3 "$d/probe.py" "$q" "$rev" alloc-build
for stage in cg check alloc; do
  python3 "$d/probe.py" "$q" "$rev" "$stage" "$out/$stage.jsonl"
done
python3 "$d/report.py" "$out"/*.jsonl
```

The report prints cell, T, pair, metric, S1, experiment and percentage change.
Allocation rows instead end with requested byte delta and absolute peak delta in bytes.
For site review use `objdump -dC` on the exact binary at the recorded PC.
The screen is additional evidence. Full scoring uses the original runner without
the diagnostic instruction dump.

## Search for the missing input

The local workspace, scratch files and shared downloads did not contain
`adv_shuffled_key_order.ndjson`. Fetched 82 branch heads, 258 pull request heads
and the tags of polars-genson. Checked reachable object names, sizes and history
(`git log --all -G 'adv_shuffl|shuffled_key_order' -- '*.py' '*.rs' '*.sh' '*.ipynb'`).
No blob had a size from 4,363,120 through 4,383,120 bytes, including the expected
LF and CRLF sizes. GitHub issue search for the filename stem returned no hits.
The cost-model generator does not define this input. The benchmark expects an
external file under `/tmp/perf-swarm-5-data/synth`. The pinned Wikidata branch
contains the real chunks, without that synthetic.

The [original census](https://github.com/lmmx/polars-genson/blob/2df25ae/research/exact_ir/data/structural_census.json#L1219)
records 10,000 rows, 810,000 tokens, 90,000 objects, 400,000 key occurrences,
26 distinct keys and 10,001 ordered shapes. These constraints and schema hashes
cannot recover the key permutation stream. Keep both cells and the counter slice
missing until the original bytes or a provenance-backed generator are available.
The 40-key second-panel shuffle remains its own check.

## Predictor sensitivity diagnostic

Callgrind 3.24.0 includes `cachegrind/cg_branchpred.c`. On x86-64 the
conditional predictor concatenates seven bits of recent history and seven low
instruction address bits. Unrelated branches just 128 bytes apart can train
the same two-bit counter for a given history. The indirect predictor uses nine
address bits. To distinguish site conflicts from changes in control flow, run
a separate sensitivity test preserving the history, training rules, binaries,
inputs and collection window but indexing each predictor with 17 address bits.
Collisions are still possible. **Only stock 3.24.0 decides any gate.** No
addresses, padding or code alignment are tuning parameters.

```sh
curl -fsSLO https://deb.debian.org/debian/pool/main/v/valgrind/valgrind_3.24.0.orig.tar.bz2
echo '71aee202bdef1ae73898ccf7e9c315134fa7db6c246063afc503aef702ec03bd  valgrind_3.24.0.orig.tar.bz2' | sha256sum -c -
tar -xjf valgrind_3.24.0.orig.tar.bz2
(cd valgrind-3.24.0
 sed -i -e 's/^#define N_IADD_BITS 7$/#define N_IADD_BITS 17/' \
        -e 's/^#define N_BTAC_BITS 9$/#define N_BTAC_BITS 17/' cachegrind/cg_branchpred.c
 ./configure --prefix=/tmp/vg17 --enable-only64bit && make -j2 && make install)
```

From the repo root, after the regular screen, with the variables above set:

```sh
python3 "$d/sites.py" "$q" "$out/cg.jsonl" > "$out/sites.tsv"
env -u VALGRIND_LIB PATH="/tmp/vg17/bin:$PATH" python3 "$d/probe.py" "$q" "$rev" cg "$out/wide-index.jsonl"
```

The held-reader jump dumps use the same mixed command as the screen with
`--collect-jumps=yes` added for both predictor configurations. The diagnostic
outputs are compressed with xz. To reproduce focused reader checks, append
[reader-tests.rs](reader-tests.rs) to `genson-core/src/tests/in_place.rs` in
a disposable archive of the tested revision, before those tests land in core.
Run `GENSON_IN_PLACE=1 cargo test --locked -p genson-core --lib -- wide_keys_change_type malformed_value_after giant_row_stops required_prefix test_required test_long_lists churn_across_small_blocks test_order_of_list test_left_to`.
The HOLD replay follows the [handoff instructions](../2026-12-29-directslot-integration.md).
The additional stress script uses two other 500-row windows, reversed rows,
spaced separators and sorted keys. Run `python3 "$d/stress.py" "$q" "$rev" "$out/stress.jsonl"`
for a finalist only. These checks have no bearing on the missing shuffled input.

To replay the grammar sweep, append `grammar.rs` to the disposable
`genson-core/src/genson_rs/summary.rs` and run
`RUST_MIN_STACK=16777216 GENSON_IN_PLACE=1 cargo test --locked -p genson-core --lib -- reader_grammar_sweep --nocapture`.
Targeted filters in later iterations add `bucket_collisions`, `numeric_dispatch`,
`probe_collisions`, `whitespace_between` and `word_digits` as those tests appear.
For the additional spaced site dump run
`python3 "$d/space_sites.py" "$q" "$out" > "$out/space-sites.tsv"`.

The extra giant check for iteration 7 replaces the test-only array
in `giant_row_stops_growing_at_the_first_checkpoint` with the four values
in [guard.txt](07-digits/guard.txt) in a disposable archive. Run
`GENSON_IN_PLACE=1 cargo test --locked -p genson-core --lib giant_row_stops_growing_at_the_first_checkpoint`.
For stock counter confirmation, after the full `cg` stage below use
`python3 "$d/counters.py" "$out" "$q/runs" > "$out/panel.tsv"` in
the same fresh directory as the screen receipts, then
`python3 "$d/repeat.py" "$q" 73c8f0f0 "$out"`. This retains the
original run, adds two pairs each for mixed and PHP and writes the additional
profiles with separate filenames under `$q/runs`. Extract the primary
top ten exclusive symbols with the [HOLD annotation command](../2026-12-29-directslot-qualification/README.md#additional-checks).

A second search covered push runs at the original census, parity, closure
and cost-model commits (`2df25ae`, `fe3ce19`, `c033a83`, `aa5e897`). GitHub
returned no push runs there. Also checked `lmmx/wikidata-pq`'s 12
`research/swarm5*` branches and `bench-results` history for corpus paths,
and the two research ledgers and scripts for the missing file references.
Those tracks cover Parquet movement and merging. None provided this input.

### Confirming the candidate independently of per-arm features

A separate build sensitivity check follows the primary screen. Use the same
build helper to prepare three archives for S1, HOLD and the selected reader.
Restore each original core manifest before compilation. Compile in turn in
a single source path with identical features for all three. Force recompilation
of the changed core sources, verify Cargo actually rebuilt the package and
retain a separate executable per arm. Repeat both plain and allocation builds.
Compare the stock 1T counter screen, routes, hashes and allocation controls
again without per-revision feature names. Keep these numbers separate.
This tests one source of code layout sensitivity. It cannot prove stability
under every build. The primary results keep their original binaries.

To reproduce the short-number diagnostic for the two-stop variants in a
fresh scratch directory, set `rev` to the tested commit. Use the helper
as written in that version.

```sh
{
  git show "$rev:genson-core/src/tape.rs" | sed -n '/^fn short_number(/,/^}/p'
  cat "$d/short_words.rs"
} > "$q/short_words.rs"
rustc --edition 2021 --test -O -C overflow-checks=yes "$q/short_words.rs" -o "$q/short_words"
"$q/short_words"
```

For raw profile verification run
`python3 "$d/profiles.py" "$d/07-digits"`. This reads the tar archive
without unpacking it. To create one from a fresh run after the primary
and two repeats, use `(cd "$q/runs" && tar -cJf "$out/profiles.tar.xz" *.out)`
with an absolute `out` and a separate directory for each subject pair.

The [contract runner](contracts.sh) expects the archived cases under
`$q/cases` and the project's Python test environment at
`polars-genson-py/.venv`. Run `bash "$d/contracts.sh" "$q" "$rev"` from the
repository root. Logs and the disposable archive go under `$q/contracts-$rev`
using the first eight hex digits. The default-feature Rust tests use the
opt-in switch. The feature-enabled replay keeps the ordinary output formats
and the old non-merged path. The Python suite tests all four inference and
decode switch combinations against the copied extension. Retain the
individual raw logs, module digest and build identity checks. The original
shared-target retry for iteration 7 is recorded separately in the journal.

[Check Cargo identities](fingerprints.py) with the same Rust toolchain,
passing the scratch path followed by the eight-digit revision prefixes.
For each arm, this matches the copied plain and allocation executables
byte-for-byte to the Cargo build outputs and checks the complete enabled
feature set, compiler, binary target and profile. The supplemental forced
probes are separate debug builds. Generate the [recorded table](qualification/features.tsv)
with the following command.

```sh
python3 "$d/fingerprints.py" "$q" 43610e93 28400ee2 69122c53 245b5854 \
  3db59cb6 6a51a888 3e9ed1d3 00da00d1 73c8f0f0 00a78392 1d622252 93fd6b14
```

For the separate matched-feature check, prepare a fresh directory
`$q/common` and symlink `inputs`, `bench-data` and `target` from `$q`
into it. Run `python3 "$d/common.py" "$q/common" 73c8f0f0` to compile both
reference arms and the single-stop variant without the additional empty
features. Run `cg`, `check`, `alloc` and the wide-index diagnostic against
`$q/common` as in the ordinary screen. Audit these in a separate invocation
of `audit.py`, passing the matched-feature output directories explicitly.
The digests are intentionally different between builds.
