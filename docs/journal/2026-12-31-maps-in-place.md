# Maps read in place by default

Maps are the main use of this package, and the one-pass route of
[the day before](2026-12-30-one-pass-default.md) had come to leave them out. The question put
instead: what has to be known before an object can be called a map or a record, and can maps be read
faster without guessing? This entry has the answer, what was built, and what it costs.

## What has to be known

1.7.1 calls an object a map by its keys over all the rows (at least `map_threshold` of them, and at
most `map_max_required_keys` never missing) and by its values' schemas, compared after everything
inside them has been rewritten. With `unify_maps` it also depends on whether those schemas unify.

- **None of that is known before the last row.** A key can go missing, a value can change type and a
  key set can cross the threshold in it.
- **So a reader that chooses early must be ready to be wrong.** Reading all the rows again when it is
  was one pass's cost, and choosing by rules of its own was the source of most of its faults.
- **What can be gathered while reading** is exact, and needs no choice: each place's keys in order, how
  many objects held each, and the types its values had.

## Where the time went

Stages of 1.7.1 on 10,000 real Wikidata rows (`head-0`), one thread, in ms. "In place" and "streamed" are the
two switches 1.7.1 had, off by default.

| Column | Reading the text alone | Infer | Infer in place | Decode by tokens | Decode streamed |
| --- | ---: | ---: | ---: | ---: | ---: |
| labels | 11 | 117 | 29 | 33 | 30 |
| descriptions | 10 | 77 | 20 | 33 | 25 |
| sitelinks | 32 | 122 | 49 | 357 | 163 |
| claims | 388 | 1504 | 766 | 1492 | 1173 |

**The second read of the text is not the main cost.** For labels it is under a tenth of inferring and decoding.
Building a schema for each row, and merging them, is most of it. One read of the rows in place of two
could save 5 to 10% end to end, and would need columns that can turn from a record into a map.

## What was built

The rows are inferred in place, 1.7.1's own code decides what is a map from the finished tree, and the
rows are then decoded once, straight from their text, against that decision. No read is thrown away,
whichever way the decision goes. Both halves shipped in 1.7.1 as switches. What stopped
the first from being the default was maps from ids:

- **The fault:** every new key was given a copy of its record's tree, so such maps took up to 4.6 times
  as long, and more memory.
- **The fix:** a key's first values are held as one interned shape, shared with all values like it. A key
  gets a tree of its own once it has come back 8 times or its shape changes. The tree is then made as if
  the values had been read into it, so orders and required fields come out the same. Where shapes
  are not shared either (fewer than 4 values to a shape), new keys go back to trees.
- **Two smaller ones in the streamed decoder:** one huge map no longer slows every map after it, and
  rows that keep failing are tried less often (one byte in 64, not 16).

`GENSON_IN_PLACE=0` and `GENSON_STREAM_DECODE=0` bring back the old way of each. They are for
comparison; nothing needs them set.

**Still inferred row by row:** a field forced to be a map, whose rows' schemas are rewritten before the
merge, `debug`, fewer than 10 rows, and rows where a list of 10 or more items puts both an object and
a list at one place.

## Against the published 1.7.1

**Output.** No difference in 722 fixed cases, 8,400 random mixes of options and rows, 30 of
wikidata-pq's own calls at 1, 2 and 4 threads, and 49 other inputs, late maps and adverse schemas
among them. Files were compared byte for byte or with their metadata.

**Time**, whole calls to typed Parquet or Arrow on a virtual machine with 4 cores, so indicative. Change against
1.7.1, over the calls in each group:

| Calls | 1 thread | 2 threads | 4 threads |
| --- | --- | --- | --- |
| labels, 3 chunks | -37 to -6% | -41 to -13% | -38 to -9% |
| descriptions, 3 chunks | -32 to -11% | -32 to +18% | -31 to 0% |
| aliases, 3 chunks | -28 to -8% | -28 to -7% | -29 to -1% |
| sitelinks, 3 chunks | -20 to -16% | -27 to -12% | -24 to -1% |
| claims, 18 calls | -29 to -3% | -27 to -11% | -28 to -5% |
| 49 other inputs | -70 to +9% | -72 to +6% | -71 to +7% |

- **The +18%** is descriptions of `p25-5`, 18 ms. Timed again with 96 calls of each it took 17% less, so
  it was noise. Calls of under 20 ms here vary by about that much.
- **Slower:** rows that repeat a key (2.5 ms of 27 on one thread), the giant mixed union (2 to 4 ms of 30 to 63),
  `real_x1818_l12_def` (8 ms of 110 on 4 threads; level the two times before) and wide records with
  clashing names (1 ms of 33).
- **Peak memory** on the Wikidata calls was 0.91 to 1.11 times 1.7.1's.
- **Plain records:** the one-pass route was faster on them, 20 to 46% less time than 1.7.1 on many, against
  3 to 32% here. Its code is at `f9ccbda`.

The tables are in [this folder](2026-12-31-maps-in-place/), with the script of wikidata-pq's calls and the
one that writes the adverse rows.

## Review

An independent review compared this code with 1.7.1 on 325,000 random datasets and 51,000 constructed ones in Rust, and
12,000 through Python. It found no difference but which of several bad rows an error names, which varies in 1.7.1.

- **Costs it found:** a call that ends in an error in the last of 80,000 rows took up to 28% longer
  (600 to 725 ms), since the rows are read again to raise 1.7.1's error. Short rows of which one in ten repeats a key at
  its end took up to 24% longer on one thread (25 to 31 ms). Nothing grew faster than in 1.7.1.
- **The gap it found:** no Python test noticed if a call went back to inferring row by row. Each call's
  way is now checked, and that planted fault fails.
- **Not checked by it:** rows over 4 GB, more than 4 real cores, and platforms other than Linux.

## The tests run both ways

As the owner asked of the last design, every test that infers has its rows read by both: inferred in place
and row by row, plain schema and Avro, then streamed and by tokens. In Python, typed files are compared
byte for byte. A test whose rows were not all read the default way fails unless `FALLBACKS` names what
else they took: 65 tests in Rust and 63 in Python, for a forced map, a repeated key, a value of
another type or invalid JSON. The eight faults found in the one-pass route keep their regression tests.

**Not run both ways:** tests of parts given a schema or values rather than rows (`normalise.rs`,
`map_encoding.rs`, `union_ordering.rs`, `extract_roundtrip.rs`, the DAG, the Parquet writer, `conform`,
extraction, dtype conversion), and the CLI's, which infers row by row.

## What is next

An i9 run on the code that would ship, against the published 1.7.1, before any release. The verdict
`FAIL_CLOSED` of 30 December stands, and is of other code.
