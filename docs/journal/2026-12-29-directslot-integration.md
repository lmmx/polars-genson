# DirectSlot L1 on the opt-in S1 path

The candidate is [c794551d](https://github.com/lmmx/polars-genson/commit/c794551d4c54b9da58cde74e8719993f6ea32fd1),
one commit on [#336](https://github.com/lmmx/polars-genson/pull/336) at
`43610e9329c902dcc310bcc578c5e960a3cf8623`. The following journal commit carries the evidence.
[Review the code diff against #336](https://github.com/lmmx/polars-genson/compare/43610e9329c902dcc310bcc578c5e960a3cf8623...c794551d4c54b9da58cde74e8719993f6ea32fd1).
Keep this experimental and off by default. No merge, release, hardware run or default change is proposed.

## What composes with what

[#335](https://github.com/lmmx/polars-genson/pull/335) merged as
`19ca775a22d909da1d0a8bf1003edce237d91b57` and is already an ancestor of #336.
Its independent `GENSON_STREAM_DECODE=1` switch selects typed row decoding, row rollback and
tape fallback. S1's `GENSON_IN_PLACE=1` selects schema-only inference. Both switches retain
their original defaults. The three-file patch replaces S1's private summary in place.
Apply only the code commit on the pinned S1 base. Reverting it restores S1.

| File under genson-core/src | Added | Removed | Change from current S1 |
|---|---:|---:|---|
| genson_rs/summary.rs | 1,277 | 464 | Slab-backed slots, scalar masks, ordered block merge, required intersections, copy guards and DAG emission |
| schema.rs | 6 | 1 | Drop the single summary inline at 1T. Defer only the merged summary at multiple threads |
| tests/in_place.rs | 75 | 0 | Required prefix, escaped duplicates, count, URI and 1/4/8/16/32T fallback tests |

The module also tests that numeric and strings-only giant rows stop growing at 4,096 equivalent nodes.
The complete extraction is larger than the handoff's rough 550-line estimate. It includes the reader,
wide lookup, merge and writer. It keeps the two existing entry points, shared row and number validation,
panic boundary, document wrapper, rewrite and finish. Counted calls and CLI stay on the original path.
Debug, forced maps, unsupported delimiters, rejected inputs and small calls under the existing parallel
policy still delegate. No second runtime path, new environment variable, dependency, unsafe block,
lexer edit, Python edit, L2Q or CI change.

```sh
git diff --binary --full-index 43610e9329c902dcc310bcc578c5e960a3cf8623 c794551d4c54b9da58cde74e8719993f6ea32fd1
```

Patch SHA-256 is `dd9b4d678c4db7742ed8b78f9ee3c29407e66f744e21fcfb25d40a75fefd2d3d`.
It passes `git apply --check` at the pinned S1 head.

## Original results and their limits

Recovered [the reviewed qualification handoff](https://github.com/lmmx/polars-genson/blob/4b10c67f2cc163ac427b34798831bfe7e9d5c023/research/exact_ir/INTEGRATION-HANDOFF.md),
[the closure and extraction plan](https://github.com/lmmx/polars-genson/blob/c033a83072bc3988013b69c4d5ecc243172501ac/research/exact_ir/INTEGRATION-HANDOFF.md)
and [the original data](https://github.com/lmmx/polars-genson/tree/c033a83072bc3988013b69c4d5ecc243172501ac/research/exact_ir/data).
The [first 42 blind cells](2026-12-27-directslot-pr336-qualification/pr336_blind.tsv) retain their original
timing definition. The [closure journal and tables](https://github.com/lmmx/polars-genson/blob/58ba50bf840841ba5a1d90b2dce9c2c010846105/docs/journal/2026-12-28-directslot-l1-regression-closure.md)
retain all 98 later cells. The ablation stays closed. Retain F1a, F3 and F4 and the rejections of F1b,
F2 and F2b. No relabeling of previously seen data as blind.

The [standalone audit](2026-12-29-directslot-integration/audit.py) recomputes the gates from the pinned
raw receipts independently of the original verdict. It checks every cell, including the separate churn
table, and enumerates every slowdown over 2%. The following are historical results at `c033a830`.
The comparator was embedded in that research build. The historical baseline predates #335.

| Suite | Comparator | Cells | Geometric mean full wall delta | Slower by over 2% |
|---|---|---:|---:|---:|
| Closure | Frozen S1 `9a0a8cba` | 43 | −11.51% | 3 |
| Second blind panel, 16 corpora | Frozen S1 `9a0a8cba` | 34 | −7.53% | 6 |
| Separate churn comparison | S1 `43610e93` including `5a2aacb` | 21 | −11.51% | 3 |

All frozen G1–G5 checks and the individual blind limits hold in those receipts.
All 13 Callgrind slices improved both Ir and Bm against frozen S1. Current S1 already checks
the merged tree for copies. Its three slower L1 comparisons were small-block churn at 8T and 16T
and records churn at 1T. Do not extrapolate the 21 cells to the whole matrix.
The historical script checked JSON at 4T and reused that hash for each thread row. It tracked final
summary drops, but fallback builders used the usual independent spawn. These limitations matter when
interpreting historical full wall. The receipts are unchanged.

## Checks of the extracted candidate

- Rust default-feature core tests with inference enabled passed 108, with two ignored.
  The workspace suite excluding the Python extension passed 522, with 14 ignored.
- Rebuilt the Python extension. Each of the four inference/decode switch combinations passed
  722 tests, with three skips and two expected failures. The switch tests include unset, zero,
  empty, one and true, debug counts, typed Parquet bytes and forced maps.
- The recovered generator cases cover 43 distinct workload/thread pairs across 17 synthetic inputs.
  Direct runs of merged #335, current #336 and the candidate matched the recorded JSON, Avro
  and combined Arrow field hashes at every tested thread count, including both native-map settings.
  The candidate also passed both Lean vector sets, counterexamples and 600 + 2,000 seeded cases
  comparing serialized schemas, errors and both Arrow modes against counted inference.
  The original Wikidata files and shuffled-order input were unavailable for fresh replay.
- [Lifetime diagnostics](2026-12-29-directslot-integration/lifetime.tsv) contain all 129 single-process
  samples. Both opt-in builds accepted 28 and declined 15 of the same 43 cells. The probe reuses
  the closure's DropTracker in disposable builds and drains both summary and fallback builder drops.
  Consumed blocks drop inside the merge. Work can overlap return, so full wall uses elapsed time
  through drain. Allocation counts and bytes span the call through drain, peak live includes
  resident inputs, and RSS is the process high-water mark. Memory columns use MiB.
- These unoptimized, single-sample runs shared a VM with other tests. They check accounting and
  dispatch only. Full wall exceeded S1 by over 2% on mixed 1T/4T, PHP empties 4T, late churn 4T,
  giant string churn 4T, small-block churn 16T and nested 1T. Records churn at 4T allocated
  65.6910 vs 65.4141 MiB, above the historical +0.2 allowance in this sample.
  No new performance qualification or independent reviewer approval is claimed.
  The independent executable audit covers source scope, routing, lifetime fields and archived gates.
  Prior reviews of S1, #335 or the research branch do not approve this commit.

## Replay

From a clean repository with the pinned history available, run the audit, then generate tests
outside the working tree. Use a disposable checkout for the generated test. The probe requires Linux.

```sh
git fetch origin research/exact-ir-discovery
d=docs/journal/2026-12-29-directslot-integration
python3 "$d/audit.py"
export L1_CASES="$(mktemp -d)"
python3 "$d/replay.py" "$L1_CASES"
git worktree add --detach "$L1_CASES/check" HEAD
cp "$L1_CASES/replay.rs" "$L1_CASES/check/genson-core/tests/l1_replay.rs"
(cd "$L1_CASES/check" && GENSON_IN_PLACE=1 cargo test --locked -p genson-core --features avro,parquet --test l1_replay)
python3 "$d/lifetime.py" "$L1_CASES"
```

To compare the upstream revisions, run the generated `recovered` test in disposable trees
at the two pins above. Compile that test with `--cfg merged` for #335, which lacks the
schema-only API. Keep the new `smoke.tsv` separate from the original receipts.
