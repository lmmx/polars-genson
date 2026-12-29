# Replaying the post-audit series

The original [CP4 archive](https://github.com/lmmx/polars-genson/tree/7658539082610715368cf4d2c6f4cfaf1ad03fdc/research/finalization_compile)
retains its definitions. Run the old ladder and summary writers only in a disposable checkout of
that commit. The [new protocol](LIFETIME-PLAN.md) uses separate receipts. See the
[decision journal](../../docs/journal/2026-12-29-finalization-direct-compile.md) for results.

Use a full clone on Linux x86-64 with Git, Rust 1.101.0, Python 3.12, binutils,
Valgrind 3.24 and the dependencies for `cargo build --locked`. Commands below start
at the root of the research checkout. They create new temporary trees. Use the
research revision containing this file for the drivers. The measured research Rust
sources are at `1c1eb82a8f004fc5d1a4a258209b82197fd289df`.
The two isolated pricing trees start from the parent and child of the candidate.
The probe copies only the necessary instrumentation, allocator counters and fixture
loader into those trees. It records the actual return from the direct arm with a
single atomic bit. Neither the counter nor the harness is in the candidate diff.

```bash
set -eu
git fetch origin research/finalization-direct-opt-in research/directslot-l1-integration
s="$PWD/research/finalization_compile/scripts"
work=$(mktemp -d)
q=$work/research
r=$work/isolated
u=$work/public
a=$work/scratch
mkdir "$q" "$r" "$u" "$a"
export CARGO_TARGET_DIR="$work/target"
base=8c359c3d1eb25560b3bb33e8a8bb226d42b99e56
candidate=27dd714e75ef560275b53cb0dced58986e1781c0
git worktree add --detach "$work/base" "$base"
git worktree add --detach "$work/record" "$candidate"
for arm in base record
do
    python3 "$s/probe_candidate.py" "$work/$arm"
done
for mode in build build-alloc
do
    python3 "$s/lifetime.py" "$mode" "$q" >> "$q/binaries.jsonl"
    for arm in base record
    do
        (cd "$work/$arm" && CARGO_TARGET_DIR="$work/target-$arm" python3 "$s/lifetime.py" "$mode" "$r" --arms "$arm") >> "$r/binaries.jsonl"
    done
done
CARGO_BUILD_JOBS=2 python3 "$s/public_release.py" build "$u" > "$u/binaries.jsonl"
```

Use a separate target directory per tree for replay. In the measured run the main
and isolated builds shared the dependency cache. All 12 compiler invocations
rebuilt genson-core from their respective checkouts and produced distinct hashes.
A first scratch allocation build reused the C1 binary. Its matching SHA-256
invalidated that diagnostic run. The replacement scratch target contains freshly
built genson-core artifacts. Both the runner and receipt audit check for reuse.

The main build uses the repository's release optimization level, `CARGO_PROFILE_RELEASE_LTO=false`,
16 codegen units and an unstripped example. Each hash identifies one measured executable.
The public cross-check uses the repository's unmodified release profile, with thin LTO
and one codegen unit. It adds a standalone example to temporary checkouts. Only the
`avro` or `record-avro` feature is enabled. The library files remain clean.
It compares the parent, the child with the feature off, and the child with the feature on.
A scoped pool joins all workers before stopping the timer, independently of the research
drop counter. That window includes the cost of dispatch and joining the primed pool.

## Measurements

Run from the repository root so every executable uses the same tracked fixtures.
The synthetic generators have fixed seeds. The runner removes `GENSON_*` overrides.
Allow at least 16 GiB and run the verification processes serially, particularly the
four-worker entities case. Reserve an otherwise idle machine for the wall series.

```bash
for mode in verify ir alloc wall
do
    python3 "$s/lifetime.py" "$mode" "$q" > "$q/$mode.jsonl"
    python3 "$s/lifetime.py" "$mode" "$r" --arms base record > "$r/$mode.jsonl"
done
for mode in verify wall
do
    python3 "$s/public_release.py" "$mode" "$u" > "$u/$mode.jsonl"
done
python3 "$s/check_lifetime.py" "$q" > "$q/summary.csv"
python3 "$s/check_lifetime.py" "$r" --reference "$q" > "$r/summary.csv"
python3 "$s/public_release.py" check "$u" --campaign "$r" > "$u/summary.csv"
```

- The unit of work is one fresh process with a preloaded input and primed Rayon pool.
  The timer starts on a worker. It includes inference from rows, merging, DAG construction,
  rewrite, admission, fallback, conversion, the requested consumer and destruction.
  It ends after the last spawned builder destructor. At one worker the same thread
  executes pending work. `drain_ns` reports the remaining tail, excluding drops that
  already overlapped useful work. Never add it again to elapsed time.
- JSON and Avro consume and drop the in-memory result. Pipe also constructs the
  Arrow fields, normalisation plan and ordered decoded batches, including pruned
  values and any row conversion fallback. Metadata additionally serializes the
  pruned Avro schema and normalisation configuration. With a nonempty prune set
  C3 materialises and prunes its Avro value before serialization. No Parquet
  compression, filesystem output, Python or Polars conversion is timed.
- Verification runs separately. Ordered schema bytes and framed Arrow IPC are
  compared directly using fresh files and SHA-256. The IPC includes a struct column,
  plan and per-batch typed/fallback bits, and the pruned side output. The empty
  IPC digest on a conversion error carries no evidence of a successful decode.
  The error string must agree. The harness matches both map encodings to the
  corresponding normalisation configuration. Performance runs use key/value entries.
- Wall comparisons alternate forward and reverse orders four times, one fresh
  process per sample. The CSV gives median wall and process CPU, paired wall wins
  and median process high-water RSS, which includes input preparation. The heap
  vector is allocation count, cumulative requested bytes, live bytes at window
  entry, peak live bytes and live bytes at exit. It comes from a separate build.
  Callgrind collects only inside the unique non-inlined lifetime function at 1T.
  The same 1T instruction count appears alongside both wall widths.
- The research arms are ordered base, C1, C2, C3. C2 adds direct Avro to C1.
  C3 adds direct Arrow to C2 for the two decode consumers. C2 and C3 are
  omitted from timings that cannot exercise their increment. The isolated
  comparison has its own base. Three additional Avro controls cover all the
  ordinary declines of the isolated writer. The drivers allow separate arm or
  corpus shards for non-wall measurements. Concatenate disjoint shards once.
  The checker validates the expected matrix, sample order, binary manifests,
  hits, return counts, error-free timed runs and cross-campaign reference outputs.

## Independent review and composition

```bash
git worktree add --detach "$work/replay" "$candidate"
cp "$s/review/record_replay.rs" "$work/replay/genson-core/examples/"
python3 "$s/review/record_cases.py" > "$work/record-cases.jsonl"
sha256sum "$work/record-cases.jsonl"
(cd "$work/replay" && cargo run --locked -p genson-core --example record_replay \
    --features record-avro < "$work/record-cases.jsonl")
git worktree add --detach "$work/l1" 28400ee2314474b82be7bc607ce72c06212f94ac
python3 "$s/check_composition.py" "$work/l1"
(cd "$work/l1" && GENSON_IN_PLACE=1 RAYON_NUM_THREADS=2 cargo test --locked \
    -p genson-core --features record-avro,parquet --lib in_place)
DIRECT_CASES=5000 RAYON_NUM_THREADS=2 CARGO_PROFILE_RELEASE_LTO=false \
    CARGO_PROFILE_RELEASE_CODEGEN_UNITS=16 cargo test --release --locked \
    -p genson-core --features finalise-bench,compile-direct-arrow \
    --lib --test finalise_compile_parity -- --test-threads=1
```

The independent reviewer inspected the four-file diff against `8c359c3`,
including the phase accounting and default path. They replayed 3,002 ordered Avro
outputs and 18 expected refusals with prebuilt dependencies. They found no
correctness blocker on `27dd714`. The seed was 917428 and the input SHA-256 was
`9b2501ef5c70022d2be3ebbfec975f161134306084ab5759f917984e7518965c`.
The refusal probes exercised admission alone. The integration tests and corpus
comparisons exercise the real fallback. The source review excluded performance and
DirectSlot composition. The latter is a separate functional check on the pinned
handoff, routing both ways through its shared rewrite and finish functions.

## Required-key allocation experiment

The scratch patch is a diagnostic variant of C1. It can be applied to a
disposable tree without changing the measured C1 or its frozen history.

```bash
git worktree add --detach "$work/trial" 1c1eb82a8f004fc5d1a4a258209b82197fd289df
git -C "$work/trial" apply --unidiff-zero "$s/required-scratch.patch"
for mode in build build-alloc
do
    (cd "$work/trial" && CARGO_TARGET_DIR="$work/target-trial" python3 "$s/lifetime.py" "$mode" "$a" --arms c1) >> "$a/binaries.jsonl"
done
python3 "$s/required_cost.py" "$q" "$a" > "$a/f1.jsonl"
```

For the same three cases the trial also runs the whole Avro lifetime. Its C1
label identifies the scratch build only inside the scratch directory.

```bash
ln -s "$q/base" "$a/base"
for mode in verify alloc ir
do
    arms=c1
    if test "$mode" = verify
    then
        arms='base c1'
    fi
    python3 "$s/lifetime.py" "$mode" "$a" --arms $arms --consumers avro \
        --corpora real_x1818_l26_def real_claims_pq syn_sc_claims > "$a/$mode.jsonl"
done
```

## Positive pruning control

The three-row sensors input uses an empty prune set. The named claims inputs
exercise the nonempty-set branch, yet their metadata has unchanged schema bytes.
For a positive control, use the tracked seven-row `claims_prune.jsonl` fixture
from the CLI tests with the two Wikidata claims presets. The driver stages
the same bytes in an isolated temporary directory at the two relative input
paths expected by the existing binaries. The working tree and executables are
unchanged. The presets use the same configuration and differ only in the
prune set. The active set is `mainsnak__string`, `value__string`, `value`,
`error`. The extra rows are labelled by treatment and excluded from the
workload count for the decision.

```bash
mkdir "$work/pruning"
for mode in verify ir alloc wall
do
    python3 "$s/prune_control.py" "$mode" "$q" "$r" > "$work/pruning/$mode.jsonl"
done
python3 "$s/prune_control.py" check "$work/pruning" > "$work/pruning/summary.csv"
```

The driver compares ordered schema bytes and full IPC before extracting the
side output. It saves every removed path, value and absolute row number.
The checker requires the same four removals under both encodings, both
worker counts and every implementation. The active metadata schema must be
smaller, and pipe and metadata must produce the same decoded values within
each treatment.

## Allocation repeat

The first four-worker L26 allocation reading was more than 5% higher for C1.
Keep the original round. Repeat that single cell in forward/reverse order on
an otherwise idle host and report the median along with the one-worker control.

```bash
for pass in 1 2 3 4
do
    python3 "$s/lifetime.py" alloc "$q" --consumers avro --corpora real_x1818_l26_def \
        --threads 4 --arms base c1 c1 base >> "$q/alloc4-repeat.jsonl"
done
```

## Timing confirmation

The first block included a 20% four-worker C2 slowdown on synthetic claims with
almost no instruction change. To avoid selecting only the slow cells to retest,
the same four forward/reverse pairs were rerun for **every** timing comparison.
The order of campaigns was research, isolated, public, pruning in the first block
and public, research, isolated, pruning in the second. No code or inputs changed.
The reported medians use all 16 fresh runs per arm and width. The blocks table
keeps both estimates and paired win counts. The join adds eight to the second
block's round indexes and preserves every measurement.

```bash
python3 "$s/public_release.py" wall "$u" > "$u/repeat.jsonl"
python3 "$s/lifetime.py" wall "$q" > "$q/repeat.jsonl"
python3 "$s/lifetime.py" wall "$r" --arms base record > "$r/repeat.jsonl"
python3 "$s/prune_control.py" wall "$q" "$r" > "$work/pruning/repeat.jsonl"
for dir in "$q" "$r" "$u" "$work/pruning"
do
    mv "$dir/wall.jsonl" "$dir/first.jsonl"
    python3 "$s/timing_blocks.py" "$dir/first.jsonl" "$dir/repeat.jsonl" > "$dir/wall.jsonl"
done
python3 "$s/check_lifetime.py" "$q" > "$q/summary.csv"
python3 "$s/check_lifetime.py" "$r" --reference "$q" > "$r/summary.csv"
python3 "$s/public_release.py" check "$u" --campaign "$r" > "$u/summary.csv"
python3 "$s/prune_control.py" check "$work/pruning" > "$work/pruning/summary.csv"
python3 "$s/timing_blocks.py" "$work" > "$work/blocks.csv"
```

For a read-only audit of the committed results use `python3 "$s/audit_evidence.py"`.
The checker accepts both uncompressed JSON Lines and archived XZ receipts in
the three main directories. The small scratch and pruning files are plain JSON
Lines. The original historical archive remains under `research/finalization_compile/data`.

## Rotated controls

The primary blocks retain a fixed first arm and its reverse. The early public
guard was slower even with the feature disabled. A supplemental test rotates all
positions and runs each order in both directions. It covers all four admission
controls, unusually slow cells, the tiny sensors case and the borderline wide
Arrow comparison. The selection is diagnostic and appears in
`scripts/order_check.py`. Run it alone. The extra samples never enter the primary
medians or change the screen.

```bash
python3 "$s/order_check.py" run "$q" "$r" "$u" > "$work/order.jsonl"
python3 "$s/order_check.py" check "$work" > "$work/order.csv"
```
