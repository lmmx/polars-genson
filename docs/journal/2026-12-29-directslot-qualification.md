# HOLD · DirectSlot L1 against current #336

**Do not open the integration PR.** G1 fails on mixed-key branch misses in the primary
measurement and both follow-ups. Ten full-lifetime wall measurements exceed their
individual bounds. The shuffled-key G1 input is also unavailable. Each finding
independently blocks qualification.

| Revision | Role |
|---|---|
| [43610e93](https://github.com/lmmx/polars-genson/pull/336) | Current opt-in S1 comparator, including [merged #335](https://github.com/lmmx/polars-genson/commit/19ca775a22d909da1d0a8bf1003edce237d91b57) |
| [c794551d](https://github.com/lmmx/polars-genson/commit/c794551d4c54b9da58cde74e8719993f6ea32fd1) | Existing L1 code, direct child of S1 |
| [28400ee2](https://github.com/lmmx/polars-genson/commit/28400ee2314474b82be7bc607ce72c06212f94ac) | Exact reviewed and measured handoff, unchanged core tree |
| [c033a830](https://github.com/lmmx/polars-genson/tree/c033a83072bc3988013b69c4d5ecc243172501ac/research/exact_ir) | Frozen protocol, corpora definitions and historical evidence |

[Three-file code diff against #336](https://github.com/lmmx/polars-genson/compare/43610e9329c902dcc310bcc578c5e960a3cf8623...c794551d4c54b9da58cde74e8719993f6ea32fd1)
· [Independent review](2026-12-29-directslot-qualification/review.md)
· [Original handoff](2026-12-29-directslot-integration.md)
· [Reproduction](2026-12-29-directslot-qualification/README.md)

The full-index binary patch from S1 to the code commit still has SHA-256
`dd9b4d678c4db7742ed8b78f9ee3c29407e66f744e21fcfb25d40a75fefd2d3d`.
This follow-up changes only the journal. The implementation, defaults and L2Q
are unchanged. No merge, release or hardware dispatch occurred. The original ablation remains closed.

## Decision evidence

Both arms matched counted inference at every available thread count and matched the
recorded hashes across revisions. [Per-cell results](2026-12-29-directslot-qualification/cells.tsv)
cover 107 of 109 distinct combinations. JSON and Avro were compared as serialized bytes.
Both native-map settings were checked directly for Arrow. Both arms used the fast path
in 92 cells and fell back in 15, including every required churn bailout.

Ir counts instructions and Bm counts simulated conditional and indirect branch misses.

| Frozen check against current S1 | Observed outcome |
|---|---|
| G1 mixed and shuffled | Mixed wall passes at 1T and 4T. Mixed Ir passes and Bm fails. Shuffled is missing. |
| G2 PHP empties | Wall passes at both counts. Ir falls 2.15%. |
| G3 giant churn | Ir falls 8.07% and allocation falls at both counts. Both walls exceed the strict 1.00× bound. |
| G4 2T claims | r70 and s90 pass. r90 and c0 exceed 1.05× plus 0.3 ms. |
| G5 memory | 75/77 measured. All measured live and RSS bounds pass, as do 49 applicable allocation bounds. |
| Second blind panel | All 34 routes and all seven Ir limits pass. Geometric mean 0.933862 passes. Six individual walls fail. |

L1 executed fewer instructions in all 12 available [counter pairs](2026-12-29-directslot-qualification/counters.tsv)
compared with S1. The two claims misses were visible at return. Both arms had median
residual drain below 0.001 ms on these cases. The machine showed substantial variation.
For example, S1 r90 samples at 2T ranged from 13.10 to 62.28 ms. No primary result was
discarded or replaced.

### All primary wall misses

| Check | Workload | T | S1 ms | L1 ms | Limit ms |
|---|---|---:|---:|---:|---:|
| G3 | `churn_giant` | 1 | 170.231 | 170.994 | 170.231 |
| G3 | `churn_giant` | 4 | 118.864 | 153.980 | 118.864 |
| G4 | `wd_c0_claims` | 2 | 939.584 | 1018.454 | 986.863 |
| G4 | `wd_r90_claims` | 2 | 14.070 | 17.734 | 15.074 |
| blind | `nb_giant_churn_mixed_late` | 1 | 142.801 | 164.097 | 154.525 |
| blind | `nb_giant_churn_mixed_late` | 4 | 133.678 | 147.859 | 144.673 |
| blind | `nb_giant_churn_strings` | 1 | 37.554 | 46.725 | 40.858 |
| blind | `nb_nested_empties_mix` | 1 | 11.691 | 13.144 | 12.926 |
| blind | `nb_wide_req_80_drift` | 4 | 4.436 | 7.404 | 5.091 |
| blind | `nb_wide_sparse_50` | 4 | 4.005 | 5.339 | 4.625 |

The 936 measured wall calls per arm give the following full-lifetime geometric
ratios (L1 divided by S1). The panels overlap and use the same primary measurement
for identical inputs, modes and thread counts. Rows from the original blind panel
have no independent wall bound in the closure freeze.

| Panel | Measured | Ratio | More than 2% slower |
|---|---:|---:|---:|
| Diagnostic | 41/43 | 0.858763 | 11 |
| Second blind | 34/34 | 0.933862 | 12 |
| Current-head churn subset | 21/21 | 0.857795 | 8 |
| Original blind replay | 42/42 | 0.841104 | 10 |

[Additional parity checks](2026-12-29-directslot-qualification/adverse.tsv) cover 30 of
38 entries from the archived conditional adverse and Wikidata test. All available
checks passed, including forced sitelinks delegation at 1T and 4T. Five supplemental
synthetics reproduced their original manifest digests. The historical optional-file
test also names four unavailable inputs, each at 1T and 4T. These are the shuffled
file below plus `adv_unique_keys_per_row`, `adv_dup_null_num` and `adv_late_drift`.
These three additional files are outside the 109-cell matrix. No missing test is
credited as a pass.

## G1 branch misses

The first 500 mixed rows match on output and fast-path dispatch. The current 1T S1
binary executes 7,991,767 instructions against 7,472,898 for L1, a 6.49% saving.
The miss limit is 1.02 times S1. Both [additional pairs](2026-12-29-directslot-qualification/mixed-repeat.tsv)
use the same binaries, window, row limit and simulation options. Neither replaces the primary.

| Order | S1 Bm | L1 Bm | L1 excess |
|---|---:|---:|---:|
| S1 then L1, primary | 42,089 | 55,593 | 32.08% |
| L1 then S1 | 42,163 | 55,549 | 31.75% |
| S1 then L1 | 42,257 | 55,585 | 31.54% |

Of 13,504 additional simulated misses, 12,504 are conditional and 1,000 indirect.
The two `Lexer<Reading>::value` symbols together account for 18,259 misses in S1 and
33,641 in L1 in the [primary self-cost report](2026-12-29-directslot-qualification/mixed-self.txt). The cost
includes any inlined code. The symbols narrow the search to the compiled reader,
but cannot identify a single causal source line. No tuning or ablation followed.
The simulation alone cannot establish a wall-time regression.

The historical file `synth/adv_shuffled_key_order.ndjson` should contain 10,000 rows
and 4,363,120 payload bytes. The original JSON, Avro and combined Arrow hashes were
`36822b3f058b6ad9`, `89d92ef931ff0eea` and `3b723e975d5cde65`.
Neither the local artifacts nor the searched repository history supplied the input
or a pinned generator. Its 1T and 4T parity, wall and memory checks and the 500-row
counter slice stay open. The second panel's `nb_wide_shuffled_40` is a different workload.

## Controlled follow-up

**None of the eight old smoke flags reproduced consistently.** The [six additional
pairs per flag](2026-12-29-directslot-qualification/controls.tsv) alternate order.
Confirmation required an excess in the primary plus at least five of six paired excesses
over the original 2% wall or 0.2 MiB allocation threshold. These controls do not rescore
the primary gates.

Only nested 1T exceeded 2% in the primary (+11.08%). Just two follow-ups crossed 2%,
with a median paired change of −15.23%. Mixed 4T crossed 2% in five follow-ups, but
its primary fell 37.82%. That discrepancy leaves the wall signal unresolved. The G1
branch-miss failure stands independently. For records 4T the primary allocated 65.446
versus 66.099 MiB and all six follow-up deltas were negative (median −1.464 MiB).
None of these diagnostics justified attributing a cause or changing the candidate.

## Provenance and limits

All 11 [Wikidata chunks](https://github.com/lmmx/wikidata-pq/tree/e8c97e1d2b5f66c296e1b880deb66d31b4aeb006)
passed the published SHA-256 list. The [input manifest](2026-12-29-directslot-qualification/inputs.sha256)
also covers the original 30-row claims fixture and the handoff's 17 synthetic files.
The 20-row c0 counter input uses the first 20 non-null claims from the pinned chunk.
Its original standalone slice has no independently verified digest.

The [archived receipts](https://github.com/lmmx/polars-genson/tree/c033a83072bc3988013b69c4d5ecc243172501ac/research/exact_ir/data)
remain intact. The original 42 cells keep their return-time definition. The 43 diagnostic
and 34 second blind historical comparisons used the embedded frozen S1, and 21 separate
churn comparisons used the later S1. The original historical audit still passes.
Every fresh comparison here uses current S1. Previously seen data provide regression
checks only. No new blind result is claimed.

The exact handoff test logs were recovered from `directslot-28400ee2-evidence.zip`
(SHA-256 `457eaebfb5657ff5384c297925920e8d657ab26de3e2a9b8784d20312cd5e0b7`).
Core passed 108 tests with two ignored. The six replay tests included the Lean vectors,
2,600 randomized cases and synthetic replay. The four combinations of inference and
decode switches passed 95 focused Python tests each. These are existing contract receipts.

Measurements used Linux on an AMD EPYC 9V74 VM, CPU affinity 0–3 and a four-CPU quota.
Eight through 32 workers are oversubscribed. Rust 1.101.0 used the repository release
profile with symbols retained. Valgrind 3.24.0 collected only `infer_window` with
branch and cache simulation. Non-timed parity and counter collection could overlap
compilation. Wall and control pairs ran serially after those jobs finished.
`GENSON_IN_PLACE=1` was explicit with `GENSON_PARALLEL` and `GENSON_STREAM_DECODE` unset.
The unit for memory is MiB. The [raw process records](2026-12-29-directslot-qualification/raw.jsonl)
include return, full lifetime through drain, drop work, residual drain, allocations,
peak live bytes, RSS, dispatch and hashes. The individual frozen gates decide the verdict.
