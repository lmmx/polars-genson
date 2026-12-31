# Reading rows once by default

> **Not adopted.** On 31 December 2026 the project's owner decided against a default that leaves
> maps out, maps being the main use. Nothing here was released. The code is kept at `f9ccbda`, and
> [Maps read in place](2026-12-31-maps-in-place.md) has what replaced it. This entry is as it was
> written, but for one count corrected.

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
  0.26 GB in 1.7.1. A batch now gives up once its padding outgrows its rows, and takes 0.26 GB.
- **Memory of very many keys.** One row of 800,000 keys took 911 MB, against 415 on the old route.
  Then, with a limit on each object's fields, new keys spread over many objects of a row still took up
  to 16 times the old route's memory (2.4 GB against 0.15). A batch now gives up at 8,192 fields.
- **Metadata of unified maps.** With `unify_maps`, a list that is never missing could be written as
  nullable in `genson_avro_schema`. The columns' types and values were right. One pass wrote a nullable
  type null first, where inference sorts the names, and unification reads that order.

- **A forced field named as a schema keyword.** With `force_field_types={"additionalProperties":
  "map"}`, every other map became a map of maps, its values each in a record of one field.

**The qualified candidate has the first three.** Run on the same shapes, `a0a1c39` lost the values
and the optional field on 1 thread, made the map of maps, and took 1.8 GB for 40,000 rows where the
shipped route took 0.13. It was not run on the last three. The qualification's output checks passed
because no workload had these shapes. The run was not repeated on the fixed code.

### Why the test suites passed

**Most of the suites never ran it.** At `a0a1c39` one test file called one pass
(`storage_org_parity.rs`). At this change's first heads it was `one_pass_parity.rs`,
`one_pass_memory.rs` and the typed-output tests in Python. The other suites tested only the old route.
Calling it was not enough either: maps are looked for first only in 24 rows or more, and most tests
have fewer than ten, so they fell back.

**No existing test had rows that show the faults.** With the faulty code under the suites as they are
now, run by both routes, 23 or 24 existing tests failed for the route they took, and none for its
output. What each fault needed:

| Fault | Seen at | What was missing | Regression test |
|---|---|---|---|
| Values lost | `a0a1c39` | The random rows add one late field, on the last row. It takes two alike, in a batch that falls back | `like_fields_first_seen_beside_a_batch_given_up_keep_their_values`, and in Python |
| Optional field written as required | `a0a1c39` | No object was empty only in such a batch | `a_field_missing_from_an_empty_object_beside_a_union_is_optional` |
| Record of maps read as a map | `a0a1c39` | The random objects have two keys, too few for a map | `maps_within_an_object_of_as_many_keys_stay_a_record_of_maps`, and in Python |
| Memory in the square of the rows | `a0a1c39` | No test measured memory | `a_few_new_keys_in_each_of_many_rows` |
| Memory of one very wide row | `ab7c1a3` or before | The memory test had one shape | `one_row_of_very_many_keys` |
| Memory of keys over many objects | `52ee866` or before | The same | `new_keys_spread_over_many_objects` |
| Metadata of unified maps | `52ee866` or before | The Rust suite compares exact metadata, but its random rows show this about once in 86,000 cases. The Python suite did not compare metadata | `nullable_fields_of_unified_maps_agree`, and in Python |
| Forced field named as a keyword | `721c360` or before | No test or generator forced a field of such a name | `a_forced_field_named_as_a_schema_keyword_leaves_other_maps_alone`, and in Python |

Each regression test fails on the code before its fix and passes on this one. A fourth review found that
two of them had stopped guarding their own fix, once later fixes caught their rows first. The memory
tests now each fail when their own limit is removed.

### The suites now run on both routes

- **Every test's rows are read both ways.** The Rust suites' `infer_json_schema_from_strings` and the
  Python package's functions are wrapped, in tests only, to read the rows by one pass and by the old
  route, as given and repeated to 96 rows, and to compare the exact schema, fields and values. Each typed
  call in Python is also made by both, and its files, metadata and errors compared.
- **A fallback has to be named.** A test whose rows were not all read once fails unless `FALLBACKS`
  names it. Where an option is not covered, or a type is forced, the rows are read again without it. The
  record of routes is private to the tests: no documented setting changes it.
- **How many reach one pass:** 50 of 144 Rust tests, and 110 of 205 in Python. Most of the others hold a
  map or a union, which are left to inference.
- **The check itself was checked:** a wrong type put into one pass's schema failed 57 tests (before maps were left out).
- **Not run by both routes, since they do not call one pass:** the CLI's tests, `normalise.rs`,
  `map_encoding.rs`, `union_ordering.rs` and `extract_roundtrip.rs` (given a schema or values, not
  rows), the unit tests of the DAG, the in-place reader, the Parquet writer, `conform` and extraction,
  and the Python tests of dtype conversion.
- A test that names both "read once" and a fallback could lose the first without failing.

## Maps are left to inference

Four rounds of review each found a fault the one before had missed. Of the five that changed the
output, three came from one pass working out for itself which objects are maps, and two from a merge
since removed. So one pass now reads only rows of records:

- **An object that could be a map stops it:** one of `map_threshold` keys or more, in a batch or over
  all the rows. So does any forced type.
- **There is one fallback.** `infer_and_decode` gives `None`, and the caller infers and decodes with
  the code of 1.7.1. One pass had its own decoder for such rows, and read some batches again: both are gone, with
  2,300 of its 4,800 lines.
- **What that gives up:** five measured workloads with maps were 12 to 60% faster to Parquet on 4
  threads, real Wikidata labels among them (39%). They now take
  the time they took in 1.7.1, unless the first map shows late (below).

## As integrated

- `genson-core/src/one_pass/` holds the reader. The Python package calls it for typed output. The old
  route takes over where options are not covered (`prune`, `coerce_strings`, forced types,
  `force_scalar_promotion`, `max_builders`, `debug`, map entries, `GENSON_IN_PLACE`,
  `GENSON_STREAM_DECODE`), an object may be a map, or rows cannot be read into columns.
- `genson-core/tests/one_pass_parity.rs` compares the two routes on the shapes above, 3,000 random
  datasets whose shape drifts (720 of them read once), the research's counterexamples, 60 edge tokens in
  six row shapes, and 60,000 random nested datasets. `one_pass_memory.rs` bounds the memory of four
  shapes of new keys.
- **Against 1.7.1 through Python**, this version gave the same tables, metadata and errors in 722 cases,
  8,000 random cases of options and rows, and 4,500 more from the reviewer's generator, some 400 of
  those read once. The exception is five cases with several bad rows, where the error text varies from
  run to run in 1.7.1 as well.
- **A fifth review** compared this version with 1.7.1 on some 520,000 random datasets in Rust, 218,000 of them
  read once, and 13,300 through Python. No output, metadata or error differed, beyond which bad row is
  named. It found that the Python tests would still pass if Parquet output were never read once. They
  now record the route of the typed output each test asks for, and that fault fails 4 of them (first
  written here as 11).
- Before maps were left out, some 200,000 random cases in Rust had found only the faults above.

End to end through Python ([all timings](2026-12-30-one-pass-default/python-end-to-end.tsv), a
4-core virtual machine, so indicative), rows of records written to Parquet took 18 to 44% less time on
4 threads (12 to 13% for 10 and 100 rows). Peak memory ([31 workloads](2026-12-30-one-pass-default/python-peak-memory.tsv)) was from
0.75 to 1.08 times 1.7.1's. Of 234 timings, 36 were more than 5% slower:

- **Rows given up late**, because a key repeats or a field has two types. 50,000 rows with one odd
  value near the end took up to 57% longer on 1 thread (32 to 51 ms) and 22% on 4 (10 to 12 ms). 10,000
  rows took up to 31% longer (4.2 to 5.5 ms). This is the cost of the wasted read. It was up to 16%
  while one pass had a faster decoder of its own to fall back on. The fifth review measured more on
  other rows: on 4 threads 34 to 37% (500,000 short rows, 5,000 rows of 20 KB strings), and 64% on 1
  thread in Rust alone, for 50 KB strings. It found no growth with the number of rows.
- **Maps that show late.** An object that has `map_threshold` keys only near the end, or only over all
  the rows, wastes a read too: 22 to 35% longer on 1 thread and 25% on 4, for 50,000 and 500,000 rows.
- **Wide records with two fields whose Avro names clash** (`a-`, `a_`): 13 to 39% longer.
- Some workloads with maps were up to 11% slower and others up to 11% faster, on the same code but for
  the first map met.

`profile=True` no longer splits inference into its steps where the rows are read once.

## Decision

**Adopted as the default**, by the project's owner on 30 December 2026, on the i9 results. The faults
and costs above were found after that. The version here is narrower than the one approved: it leaves
maps to inference. Its drawback is the wasted read where rows are given up late. It falls on data whose
types change partway, whose keys repeat or whose maps show late, and is bounded by about one read of the rows.

It would be reopened by any output that differs from the two-read route, by a common workload more
than a few percent slower, or by memory that grows faster than the rows where the old route's does not.
