# The registered i9 run of maps read in place by default

Written before any data from the i9. It compares the code this pull request would ship with the published
1.7.1, through the Python package, on calls that return typed Parquet or Arrow. It is a new
qualification of new code: the verdict `FAIL_CLOSED` of 30 December stands, and was of other code.

| | |
| :--- | :--- |
| Recipe | `bench-maps-i9` (`bench/maps-i9.sh`) |
| Pin | the commit `ready/bench-maps-i9` names |
| Code measured | the Git trees in `code.txt`; the run is void if the pin holds others |
| Machine | Intel Core i9-10900K, one logical CPU on each of the first eight physical cores |
| Attempts | one. It begins when measuring begins; a void before that has measured nothing and may be signalled again from a new commit with the same code and limits |
| Evidence | `maps-i9/<stamp>.tar.gz` and `receipts/bench-maps-i9/` on the `evidence` branch |

## The three builds

- **`pub`:** `polars-genson` 1.7.1 as published on PyPI, by its hash.
- **`ctl`:** 1.7.1 (`05e15a7`) built here. A wheel built here differs from a published one in how it was built
  as well as in its code, and `ctl` shows by how much.
- **`new`:** the pin, built the same way as `ctl`, each in a new target directory of its own. The run is void if
  any two of the three builds are the same file.

All three have the same Python 3.13, Polars, PyArrow and orjson (`requirements.txt`, by hash). None has a
switch set.

## What is measured

`limits.json` lists 74 cases, each at 1, 2, 4 and 8 threads:

- **22 calls of wikidata-pq** (`wd/`), its own options on its own chunks of up to 10,000 real Wikidata rows:
  labels, descriptions, aliases, sitelinks and claims to Parquet, claims to Arrow too, and two more
  claims chunks with a known schema that one row misfits.
- **21 written cases** (`made/`): maps from ids, nested ones, maps that show late or in the last row, an error in the last
  row, a last row that sends inference back to the old way, and repeated keys.
- **31 workloads of the earlier qualification and its reviews** (`wl/`): its held-outs, plain records, wide
  records and adverse schemas.

There are 6 rounds. In each, every build runs the case once in a fresh process, and the order turns by one a round. A process
makes a warm-up call, then calls until 0.25 s has passed (2 at least, 15 at most). Its time is the
median of those, and a build's time is the median over the rounds. Peak memory is the median
over the rounds of the process's `VmHWM`, read before its output is hashed. `ctl` runs in the Wikidata cases and seven others; in
the other 45 a difference of build cannot be told from one of code.

Hardware counters are not used: what is judged is a user's whole call, in time and memory. CPU time is
recorded beside it.

## How it is judged

`run.py judge` decides, in this order. The limits are in `limits.json`.

1. **`FAIL`:** any of these.
   - The output of a process's last call differs from another's of that case and thread count: whole files
     byte for byte, Arrow with its schema, or the text of an error.
   - A case raises an error that is not registered, or does not raise one that is.
   - `new` reads rows another way than registered, by its counters after the warm-up and the timed calls.
   - `new` crashes, or takes 300 s, where `pub` had finished.
2. **`NO_GAIN`:** at any thread count, the Wikidata calls together take more than 0.95 of the time (the geometric mean of the
   ratios), or one of the five columns, by the same mean, takes more than 1.00. Both `pub` and `ctl` have to be beaten.
3. **`PASS_WITH_REVIEW`:** the two above hold, and some case is over 5% and 1 ms slower than `pub`, or than `ctl`
   where that ran, or its peak memory over 10% and 10 MB higher. By "Performance acceptance" in `DEVELOPMENT.md` each starts a review of the
   trade-off and is not a veto.
4. **`PASS`:** none of these.

Any other process that does not finish, or a round that is missing, leaves the run incomplete, without a verdict.

## Expected to need review

Known from a 4-core virtual machine, and written here so that they are not found afterwards:

- rows that repeat a key (`dup_keys`, `dup_tenth`) on one thread;
- descriptions of `p25-5` on 2 threads: 18% slower in one set of 16 calls, 17% faster in one of 96;
- `late_error`: the rows are read again to raise 1.7.1's error;
- `p2_ho_giant_mixed_union_16`, `real_x1818_l12_def` and `ho_wide_collision_400`.

## Limits of this run

- The governor stays `powersave`, as for every run of this workstation. It is recorded, not changed.
- The wheel that is released is built by CI, not here. `ctl` against `pub` says how far that matters.
- The inputs in `data/` are for this run and are not merged.

## Signals

1. **`69126aa`, 31 December 2026, 17:21 UTC: void before anything was measured.** All 26 generated inputs had
   the registered hashes, but the workstation's locale lists the files in another order and the recipe
   compared the two lists line by line. The attempt was not used
   (`receipts/bench-maps-i9/20261231T172144Z-69126aa6bc79`).
2. **This commit.** The two lists are sorted before they are compared. The code measured, the cases, the counts,
   the limits and the judge are as registered.
