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
The i9 figures here are all of the research candidate `a0a1c39`. The code released differs, and has its
own figures under "As integrated".

### `real_x1818_l12_def` is slower than shipped: two checks

| threads | shipped | one pass | change | 95% bootstrap interval | limit |
| ---: | ---: | ---: | ---: | --- | ---: |
| 4 | 34.89 ms | 36.88 ms | +2.0 ms, +5.7% | +4.3% to +6.6% | +5% |
| 8 | 27.98 ms | 29.76 ms | +1.8 ms, +6.3% | +4.2% to +10.3% | +5% |

- **Certain:** the intervals exclude zero. At 2 threads it was 2.4% slower, and at 1 level (+0.2%).
- **Cause:** its rows are over 32 KB and mix objects with strings in one field, which columns cannot
  hold. One batch is tried alone, given up, and the rows read the usual way. That trial is on one
  thread while the others wait. The CPU cycles over all threads are fewer than shipped (3,431
  against 3,505 million at 4 threads), which fits.
- **Bounded:** the trial is one batch: a sixteenth of the rows at 4 threads, or one of these 12.
- **Compared with the build without `record-avro`** it is level (-0.6% and -0.2%).
- **Not gated, but seen:** its largest resident memory at 2 threads was 1.14 times shipped (1.00 at 4, 0.99
  at 8), and its median 1.10 times. Against the opt-in streaming decoder it is 9% slower at 4 threads and 12% at 8.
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
with how threads overlap. The question is closed: this workload has no heap cost.

### What it is weighed against

- Seven of the eight held-out workloads took 44 to 84% less time than shipped at every thread count,
  with 55 to 64% fewer instructions on one thread. The eighth is level.
- Peak heap was 0.10 to 1.02 times shipped, and lowest on wide rows.

## What the qualification did not see

Independent review of the integration found faults that no check of the i9 run, and no parity suite
before it, had covered. Each was reproduced against the published 1.7.1, then fixed.

- **Values lost.** Where some batches could be read once and others not (a field of two types, a
  repeated key, a list both null and empty), the batches' schemas were merged with a schema inferred
  from the others' text. Two new fields of one type in such a batch left the second untyped, and its
  values null, with no error. The same merge could write a field as always present when it was not.
  Now, if any batch cannot be read once, all the rows
  are inferred and then decoded.
- **Maps of maps.** An object of 20 or more objects with differing keys is a record of maps. Its
  values were read as maps early, so they looked alike and it became a map of maps. Maps are no
  longer read early within an object that could itself become a map.
- **Memory in the square of the rows.** Where each row brought new keys whose values were not plain,
  every key was padded with nulls for every row before it: 60,000 rows (5 MB) took 3.3 GB, against
  0.26 GB in 1.7.1. A batch now gives up once its padding outgrows its rows, and takes 0.26 GB. It
  gives up at 8,192 fields in one object too, since one row of 800,000 keys took 922 MB against 402.

**The qualified candidate has all three faults.** Run on the same shapes, `a0a1c39` lost the values
and the optional field on 1 thread, made the map of maps, and took 1.8 GB for 40,000 rows where the
shipped route took 0.13. The qualification's output checks passed because no workload had these shapes.

The suites missed these because their rows did not change late, across batches. The run was
not repeated on the fixed code.

## As integrated

- `genson-core/src/one_pass/` holds the measured reader without the research's other variants. The
  Python package calls it for typed output. The old route takes over where options are not covered
  (`prune`, `coerce_strings`, `force_scalar_promotion`, `max_builders`, `debug`, map entries,
  `GENSON_IN_PLACE`, `GENSON_STREAM_DECODE`) or the rows fail to be read, so errors are raised as before.
- Two mismatches on odd input were fixed as well: integers below `i64::MIN` were read as floats where
  inference rejects them, and two alike records whose names clash (`a-`, `a_`) were accepted where the
  schema has no Arrow type.
- `genson-core/tests/one_pass_parity.rs` compares the two routes on the shapes above, 3,000 random
  datasets whose shape drifts, the research's counterexamples, 60 edge tokens in six row shapes, and
  60,000 random nested datasets. `one_pass_memory.rs` bounds the memory of ever new keys. The tests
  for the faults fail on the code before the fixes.
- A separate fuzzer, not kept, found no mismatch in 44,600 cases over three seeds and both DAGs. Some
  40 of them were cut short by a 7 GB limit on memory. The one looked into needed 13 GB on the old
  route as well. A second review's own generator found none in 67,000 more.
- Through Python, 722 cases gave the same tables, metadata and error messages as 1.7.1.

End to end through Python ([all timings](2026-12-30-one-pass-default/python-end-to-end.tsv), a
4-core virtual machine, so indicative): most measurements took 20 to 65% less time. Peak memory
([31 workloads](2026-12-30-one-pass-default/python-peak-memory.tsv)) was from 0.71 to 1.04 times
1.7.1's. Of 234 timings, 26 were more than 5% slower:

- **Rows that cannot be read once**, because a key repeats or a field has two types: the read is given
  up and the rows read the old way. 10,000 rows took up to 1.0 ms longer (at worst 2.09 to 3.00 ms,
  44%). 50,000 rows with one odd value near the end took up to 4.5 ms longer (15%) on 1 thread, and
  1.4 ms on 4.
- **20 rows of Wikidata labels:** up to 0.5 ms longer (25%). Under 24 rows, maps are not looked for
  first, so rows read as records are read again.
- `prune_sensors` without its prune: up to 0.2 ms longer (15%) on 4 threads.
- `x1818` was from 11% faster to 7% slower. That fits the i9's slowdown within this machine's noise:
  Wikidata claims, which take the old route in both, were from 2% faster to 10% slower.
- One row read as JSON on 4 threads: 0.39 to 0.44 ms.

`profile=True` no longer splits inference into its steps where the rows are read once.

## Decision

**Adopted as the default**, by the project's owner on 30 December 2026, on the i9 results. The later
findings were then fixed, and their cost weighed under the same policy: rows that cannot be read once
take up to 15% longer at 50,000 rows and 44% at 10,000, and some very small inputs under a
millisecond. The cost grows with the rows, and is bounded by one wasted read. The gains are about half
the time on ordinary records. The drawbacks are proportionate.

It would be reopened by any output that differs from the two-read route, by a common workload more
than a few percent slower, or by memory that grows faster than the rows where the old route's does not.
