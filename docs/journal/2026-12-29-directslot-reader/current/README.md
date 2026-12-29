# DirectSlot L1 reader on updated #336

**Research only. HOLD remains.** This comparison starts at
[b07d875a](https://github.com/lmmx/polars-genson/commit/b07d875aee9b0842447b80aa8f43aae10f0b5da8).
It continues [the first reader series](../../2026-12-29-directslot-reader.md)
and [the original HOLD](../../2026-12-29-directslot-qualification.md). The
previous ten wall failures, repeated mixed excess and missing input stand.
Keep [all historical code and receipts](https://github.com/lmmx/polars-genson/tree/research/directslot-l1-reader).
No integration PR, merge or deployment.

## Subjects and scope

The initial comparator `43610e93` was superseded on #336 during the
investigation. The new head inherited #337, which introduced a gated
compiler and changed the type returned by the shared rewrite. Leave this
upstream code unchanged. Keep `record-avro` off in both arms and use the
ordinary pre-existing output formats for the same parity and cost checks.

| Role | Current research code | First-series code |
|---|---|---|
| #336 | [b07d875a](https://github.com/lmmx/polars-genson/commit/b07d875a) | `43610e93` |
| Held L1 | [f82d65e0](https://github.com/lmmx/polars-genson/commit/f82d65e0) | `28400ee2` |
| Whole-digit prefix | [0ddd1893](https://github.com/lmmx/polars-genson/commit/0ddd1893) | `73c8f0f0` |
| Decimal mask | [26cdb83c](https://github.com/lmmx/polars-genson/commit/26cdb83c) | `93fd6b14` |

The three-file held patch applied directly. Only `summary.rs` and
`tape.rs` differ between the held and experimental readers. The code at
those paths matches the named first-series commits exactly. Retain the
one-worker drop behavior in all L1 arms. No change to the Avro paths,
feature list, default settings, dependency versions or public API.

The first-series winner saves the most mixed misses under stock Callgrind.
The decimal mask is included for its stronger result with a larger predictor
index. Repeat the held reader and the two distinct finalists on the new head
before deciding. Compare using the same screens, additionally checking
that stock behavior survives the change of binary. Revisit a design if
these controls expose a regression. Preserve every miss. The wider index
is diagnostic only. No historic ablation is rerun.

## Running each side

Run from the repository root. Use the [original setup](../../2026-12-29-directslot-qualification/README.md#collect-independently)
through verification of the input manifest. Have both research branches,
the historical objects listed there and #336 available locally. Use a fresh
scratch path at least three levels deep for the old cost-model generator,
for example `q=$(mktemp -d)/study` followed by `mkdir "$q"`.
Set the baseline explicitly. Leaving the selector unset reproduces the
first series. [subjects.py](../subjects.py) only accepts the two pinned pairs.
It redirects the two source identities. The frozen build helpers, runner,
panels and score functions are unchanged.

```sh
set -eu
export DIRECTSLOT_BASE=b07d875a CPUS=0-3 PYTHONDONTWRITEBYTECODE=1
d=docs/journal/2026-12-29-directslot-reader
for rev in b07d875a f82d65e0 0ddd1893 26cdb83c; do
  python3 "$d/probe.py" "$q" "$rev" plain
  python3 "$d/probe.py" "$q" "$rev" alloc-build
done
```

For each experiment use the [screen](../README.md#method-fixed-before-measuring-the-alternatives)
with the already built executables and new, distinct output directories.
Keep the alternative predictor out of the physical plan and frozen gates.
The same JSON, Avro and two Arrow comparisons, panel membership, route
expectations, guard thresholds and absence checks apply on this head.
The compiled-in feature names are distinguished per revision to protect
against stale Cargo outputs. A separate matched-feature diagnostic checks
the effects of those names. Independent wall results will use the new
pair only, in a fresh runs directory.

[Source check](identity.py) and [digests](identity.tsv) compare each
selected commit's complete changed-file set, the ported drop edit and
the exact reader sources against their first-series counterparts. The
check derives the drop edit independently from `43610e93` and `28400ee2`
and applies just that edit in memory to the updated parent schema.
Recompute with `python3 "$d/current/identity.py" | diff -u "$d/current/identity.tsv" -`.

For the full comparison use the actual selected revision, keep a fresh
`$q/runs` and set `out` to a new directory. Collection and scoring remain
separate. All the commands below use the exported baseline above.

```sh
mkdir "$out"
python3 "$d/probe.py" "$q" "$rev" forced
python3 "$d/probe.py" "$q" "$rev" adverse > "$out/adverse.tsv"
for stage in check cg; do
  python3 "$d/probe.py" "$q" "$rev" run "$stage"
done
# Complete the untimed checks, builds, simulations and tests before timing.
for stage in wall control; do
  python3 "$d/probe.py" "$q" "$rev" run "$stage"
done
python3 "$d/probe.py" "$out" "$rev" score "$q/runs"
python3 "$d/verify.py" "$out" "$rev"
python3 "$d/narrow.py" "$out/raw.jsonl" "$rev" report
```

Use eight hex digits for `rev`. Keep plain and allocation measurements
separate. For an offline recalculation copy just `raw.jsonl` into a new
results directory and omit `"$q/runs"` on the scoring line. Compare
`cells.tsv`, `counters.tsv` and `controls.tsv` byte-for-byte with the saved
tables. The verification script independently evaluates the original
limits using unrounded samples. It requires the same missing-data
inventory as the preserved comparison.

## Reference change

All [29 input digests](inputs.txt) passed again in the [recorded environment](environment.txt).
The [reference-only comparison](references/cg.jsonl) holds reader design
constant. The older head went first, then second, then first. Stock
mixed Bm changed from 42,191 to 40,287, 42,117 to 40,187 and 42,100 to
40,140. Ir changed by less than 0.005% in each pair. The [two compiled
reader contexts](references/sites.tsv) together fell from 18,259 to 17,998
misses. The parent revision and probe fingerprint both changed, so the
cause cannot be assigned to a particular upstream line. This difference
justifies fresh pairs. The 1.02× limit still uses the actual S1 of each
pair. No substitution of older, more favorable counts.

Run the reference-only comparison as a separate initial-series screen
with `DIRECTSLOT_BASE` unset and `rev=b07d875a`. For the new reader
screens restore `DIRECTSLOT_BASE=b07d875a`.

Prefer an implementation that keeps or improves the held instruction
saving and reduces mixed misses across the two builds. Look at both
the compiled reader and the full inference window. Prefer the smaller
grammar change if the extra work in the mask version has no consistent
benefit. Only the stock, current-head full comparison decides gates.
Keep paired exploratory and sensitivity data separate from the primary.

The [wider predictor](references/wide-index.jsonl) measured 17,997
exclusive reader misses on both #336 versions in every pair. The
whole-window Bm difference in this diagnostic was between −0.21%
and +0.25%. The [18 parity pairs](references/check.jsonl) matched.
Taken with the primary difference this is consistent with sensitivity
to branch placement. It gives no hardware timing estimate.

For the independent build controls use [common.py](../common.py) with
`DIRECTSLOT_BASE=b07d875a` and both `0ddd1893` and `26cdb83c` as arguments
after the new scratch path. Reuse dependencies only. This run used a copy
of the release dependency cache excluding genson-core, Cargo locks and
`l1_window`. There are no per-arm feature names in these builds. All four
arms use the identical checkout path in turn. Preserve stock, alternate
predictor and allocation controls independently.
