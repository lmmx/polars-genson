# Independent review of the opt-in L1 handoff

## Subject

A separate read-only reviewer examined `28400ee2314474b82be7bc607ce72c06212f94ac`
against current S1 `43610e9329c902dcc310bcc578c5e960a3cf8623`. The implementation
commit `c794551d4c54b9da58cde74e8719993f6ea32fd1` and the handoff have the same
`genson-core` tree, `96ff950ad88e5e36de9ccd2c394e85b307615c01`.
Merged #335 (`19ca775a22d909da1d0a8bf1003edce237d91b57`) is an ancestor of S1.
This record summarizes the independent findings and dispositions. It confers no GitHub approval.

## Code and old evidence

The reviewer found no demonstrated production correctness defect. The three changed files
are under `genson-core/src`. Review covered key equality and required fields, string-only churn,
bailout propagation, ordered merge and merged copy detection in
[`summary.rs`](https://github.com/lmmx/polars-genson/blob/28400ee2314474b82be7bc607ce72c06212f94ac/genson-core/src/genson_rs/summary.rs)
at lines 158–180, 495–595, 751–836, 1088–1143 and 1218–1290.
[`schema.rs` lines 876–938](https://github.com/lmmx/polars-genson/blob/28400ee2314474b82be7bc607ce72c06212f94ac/genson-core/src/schema.rs#L876-L938)
retain opt-in dispatch, counted inference and delegation on unsupported inputs. One worker drops
the summary synchronously. Relevant tests include `summary.rs` lines 1419–1433 and
`tests/in_place.rs` lines 314–387. No new dependency, unsafe code, default change or L2Q edit.

The reviewer independently recomputed the historical comparisons at `c033a830`. All 42
original blind triples matched on recorded identities and hashes. The 43 diagnostic, 34
second blind and 21 current S1 churn cells had full-wall geometric ratios 0.884868,
0.924697 and 0.884881 respectively. All 13 historical instruction and branch-miss comparisons
improved against the original frozen comparator. The old driver reused 4T JSON hashes across
threads. The reviewer reproduced the seven smoke labels and the 4T records allocation excess
of 0.2769 MiB from the archived table.

**Blocking gap in the handoff.** The old replay skipped absent files and covered only 23/43
diagnostic, 16/34 second blind and 8/42 original blind cells with overlaps. The churn panel
overlaps the first two panels. The old audit scored the historical arms. Neither shuffled G1
cell nor any G4 claims cell had a current comparison. The reviewer called HOLD.

**Measurement finding.** The old one-shot probe set its success flag when it found a summary.
An unwind during DAG conversion or finishing could still lead to counted inference. The new
probe sets success inside the final `Some(schema)` branch, resets dispatch and accumulated
drop work on drain and uses separate plain and allocation release binaries.

## Measurement review

The reviewer inspected both generated trees and the collection and scoring scripts before
scoring. The protocol covers both builder drop sites, both summary drop paths, one continuous
allocation window and elapsed wall through drain. It compares serialized JSON and Avro
to counted inference per arm and per thread, and checks both Arrow modes directly.
The reviewer verified the mapping of 140 suite entries to 109 distinct cells, all 13 counter
definitions and the numerical gates. The first 20 non-null c0 claims are a reconstruction.
The historical slice has no separately verified file digest.

**Scoring finding.** The first draft checked only the candidate's primary route.
The scorer now checks both arms in the primary, control and counter records. It preserves
the original primary result if a control differs. The reviewer flagged oversubscription
above four workers and the missing shuffled-key file as limits on interpretation.

## Final independent verdict · HOLD

The reviewer recomputed the comparisons directly from
[`raw.jsonl`](raw.jsonl) (SHA-256 `e8ef111d67b15b397f07ff3c6fe4412c048858930558829656d19de10cc399ed`).
There were no material discrepancies in the arithmetic, route checks or scoring.

- Both arms matched reference sizes and hashes on all 107 available pairs. Each had
  92 fast-path and 15 fallback cells. Dispatch checks include control and counter records.
- The reviewer obtained geometric ratios 0.858763 on 41/43 diagnostics, 0.841104 on
  42/42 original blind cells, 0.933862 on 34/34 second blind cells and 0.857795 on
  the overlapping 21/21 current churn cells.
- Ten primary wall bounds failed. Both G3 cells failed, G4 failed for r90 and c0, and
  six second blind cells failed. G5 passed for the 75 available cells.
- Ir decreased for all 12 available counter pairs. Mixed G1 branch misses rose from
  42,089 to 55,593 (+32.08%). The two follow-up increases were 31.75% and 31.54%.
- No smoke flag met the primary and five-of-six rule. The mixed 4T controls and primary
  disagree. The 4T records allocation fell 0.652647 MiB and all controls were lower.
- The shuffled 1T and 4T cells and counter slice remain missing. The extra adverse
  and Wikidata replay covers 30 of 38 records. The missing entries cannot certify parity.

### Supplemental configuration correction

The reviewer found that the benchmark's forced sitelinks mode caps builders at 100.
The original test at `c033a830:genson-core/tests/exact_ir_parity.rs` lines 598–602
leaves the limit unset. The reviewer checked the corrected source on both arms.
[The separate untimed probe](forced.py) asserts `max_builders.is_none()` for this
mode alone. Claims retain their limit of 100. No primary cell uses forced sitelinks.

The subsequent replay with that correction produced byte-identical
[results](adverse.tsv), including both forced cases at 1T and 4T. Each arm delegated
JSON and Avro as expected, and both Arrow modes matched. The reviewer checked the
source correction separately from the runtime verification.
