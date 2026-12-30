# Reading rows once by default

Typed output (`normalise_from_parquet(typed=True)`, `normalise_json(decode=True)`) read each row
twice: to infer the schema, then to decode the row against it. It now reads each row once
(`genson_core::one_pass`), which the research called Org 3 or `DynColOnePass`. There is no feature
flag and no setting. This entry holds the frozen verdict, the review of its misses, and the decision.

## The frozen verdict: `FAIL_CLOSED`

One registered run on an i9-10900K, 30 December 2026, 20:28 to 20:49 UTC, 8 cores pinned.

- Pin `77d5582` (tag `ready/bench-storage-org-i9`), candidate `a0a1c39`, registration
  `research/storage_organisations/I9-RUN-REGISTRATION.md` at the pin. An earlier signal at `f6efd23`
  stopped before any build, over a linker setting, so it did not use the attempt.
- Bundle `storage-org-i9/20261230T202805Z.tar.gz` on the `evidence` branch, SHA-256 `fde4fc5b…5d2b02cc`.
- 182 checks: 171 passed, 11 failed. No completeness error, no failure of a deterministic check
  (output hashes, instructions, allocations, heap). The checker run again from a clean checkout of
  the pin gave the same verdict, byte for byte ([its output](2026-12-30-one-pass-default/i9-checker.txt)).

The verdict stands as it fell. The gates, the checker and the receipt are unchanged.

## Review of the misses

Under "Performance acceptance" in `DEVELOPMENT.md`, adopted the same day. It postdates the run, so it
decides what to do about the verdict and not what the verdict is. "Shipped" is 1.7.0's default route.

### `real_x1818_l12_def` is slower than shipped: two checks

| threads | shipped | one pass | change | 95% bootstrap interval | limit |
| ---: | ---: | ---: | ---: | --- | ---: |
| 4 | 34.89 ms | 36.88 ms | +2.0 ms, +5.7% | +4.3% to +6.6% | +5% |
| 8 | 27.98 ms | 29.76 ms | +1.8 ms, +6.3% | +4.2% to +10.3% | +5% |

- **Certain:** the intervals exclude zero. At 1 thread the two are level (+0.2%).
- **Cause:** its rows are over 32 KB and mix objects with strings in one field, which columns cannot
  hold. One batch is tried alone, given up, and the rows read the usual way. That trial is on one
  thread while the others wait. The CPU cycles over all threads are fewer than shipped (3,431
  against 3,505 million at 4 threads), which fits.
- **Bounded:** the trial is at most one batch, a sixteenth of the rows at 4 threads.
- **Compared with the build without `record-avro`** it is level (-0.6% and -0.2%).
- **Not gated, but seen:** its resident memory at 2 threads was 1.14 times shipped (1.00 at 4, 0.99 at
  8). Against the opt-in streaming decoder it is 9% slower at 4 threads and 12% at 8.
- **Prevalence:** rows both giant and of mixed type. The other such workload, the giant mixed union,
  is level.

### Spread above 5% of the median: nine checks

- They are misses of spread, not of speed. All are on held-out workloads that take 0.6 to 7.2 ms,
  where the interquartile range was 0.08 to 0.37 ms.
- In each of the nine, the slowest of the 24 one-pass samples was faster than the fastest sample of
  either shipped decoder.
- The shipped route spreads as much: above 5% in 9 of the same 28 cells, and one pass in 9.
- **Question: is it the code or the harness?** Partly the harness. Each process times three rounds,
  and the first is slower (0.77 ms against 0.61 ms on the worst cell, 22% spread). Without first
  rounds five of the nine fall to 5% or less. Four remain unexplained (`combo_drift` at 2 and 8
  threads, `flat_events` and `nested_opt` at 8), all of 2.4 ms or less and too small to hide a cost.

### The giant mixed union's heap, open since phase 2

The off-i9 receipt had one sample each: 18.57 MB against 13.63 MB shipped, 1.36 times. The limit is
1.05. On the i9, [60 samples of each](2026-12-30-one-pass-default/i9-giant-mixed-union-heap.txt) gave
medians of 18.58 and 18.60 MB, 0.999 times. The 13.63 MB was a low draw of a figure that varies
with how threads overlap. The question is closed: there is no heap cost here.

### What it is weighed against

- Seven of the eight held-out workloads took 44 to 84% less time than shipped at every thread count,
  with 55 to 64% fewer instructions on one thread. The eighth is level.
- Peak heap was 0.10 to 1.02 times shipped, and lowest on wide rows.

## As integrated

What ships is not byte for byte what was measured, so it was checked again.

- `genson-core/src/one_pass/` holds the measured reader without the research's other variants. The
  Python package calls it for typed output. The old route takes over where options are not covered
  (`prune`, `coerce_strings`, `force_scalar_promotion`, `max_builders`, `debug`, map entries,
  `GENSON_IN_PLACE`, `GENSON_STREAM_DECODE`) or the rows fail to be read, so errors are raised as before.
- **Two mismatches found and fixed** by new tests of odd input, neither seen by the research's suites:
  integers below `i64::MIN` were read as floats where inference rejects them, and two alike records
  whose names clash (`a-`, `a_`) were accepted where the schema has no Arrow type.
- `genson-core/tests/one_pass_parity.rs` compares the two routes on the research's counterexamples,
  1,200 random corpora, every pairing of 60 edge tokens with six row shapes, and 60,000 random nested
  datasets on 1, 2 and 8 threads.
- Through Python, 652 cases gave the same tables, metadata and error messages as the published 1.7.1.

End to end through Python ([all timings](2026-12-30-one-pass-default/python-end-to-end.tsv), a
4-core virtual machine, so indicative): most workloads took 20 to 65% less time, less where writing
Parquet dominates. Costs seen there:

- 20 rows of Wikidata labels: 1.52 to 1.91 ms at 4 threads. Under 24 rows, maps are not looked for
  first, so rows read as records are read again. At most 23 rows are.
- `x1818` as Arrow: 83.75 to 87.75 ms at 4 threads, as on the i9.
- `prune_sensors` without its prune: 1.12 to 1.45 ms at 4 threads, 1.47 to 1.37 ms at 1.

## Decision

**Adopted as the default.** The costs are 2 ms on giant rows of mixed type and under a
millisecond on some very small inputs. They are bounded and understood. The gains are about half the
time on ordinary records, and correctness is unchanged. The drawbacks are proportionate.

It would be reopened by any output that differs from the two-read route, by a common workload more
than a few percent slower, or by memory above shipped on rows that are not mixed.
