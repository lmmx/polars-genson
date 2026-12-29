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
