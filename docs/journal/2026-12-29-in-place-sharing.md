# 2026-12-29: Reading in place without the slow maps, and as the default

**Status: on a branch, not merged.** `GENSON_IN_PLACE=1` (#336) stays opt-in, by Louis's decision
of 29 December, and this work stopped there. The branch has two commits that stand apart: the
first removes the slow cases of the opt-in route, the second makes the route the default. Before
either merges it needs an independent review, which it has not had, and CI, which was not started.

## What changed

#336 gave up on a tree that was mostly copies of one record (a map from ids), or was up to 4.6
times as slow, with up to 6 times the memory added, where it did not notice in time. Now what a
new key holds is stored once, however many keys hold the same:

- when the value of a new key ends, it is compared with its neighbour's, or else looked up by
  hash. If the same is known, the node points at that, and what was added is dropped;
- a node that shares what it holds gets its own copy, one level deep, before it is changed;
- in an object of more than 16 keys (perhaps a map), a value of a node that shares is read apart
  and compared, so that one like it changes nothing. After 8 such rows the node gets its own copy
  and is read straight into, as rows of few shapes were about 10% slower without that;
- merging blocks and writing the schema do each shared part once.

The rule that gave up on copies is gone.

## Results

Off against on with the typed DAG and direct Avro writer of #341 merged in, 4 cores, fresh
processes, medians. All schemas were identical. `results/` has every input.

| Input | 1 thread | 4 threads |
|---|---|---|
| Wikidata claims (11) | 1.29 to 1.66x | 1.11 to 1.40x |
| Labels, descriptions, aliases (9) | 1.30 to 3.25x | 1.48 to 4.41x |
| Ordinary synthetic (9) | 1.13 to 3.33x | 1.20 to 5.00x |
| Python calls on real files (7) | 1.02 to 2.22x | 1.01 to 2.30x |
| wikidata-pq's claims step, the parts that infer (6) | 1.00 to 1.11x | 0.96 to 1.08x |

The wikidata-pq figures are within their noise at 4 threads. The memory that inference adds was
level or lower but for the few-shapes rows below. Frames of under 10 rows take the usual path, and
are level.

Slower, at 1 thread, over 11 rounds (`results/rust_1_thread_recheck.txt`):

- maps of new ids, and maps nested or given twice in a row: 0.90 to 0.94x, for about a third to
  two thirds of the memory;
- claims-like rows of 40 distinct shapes, the usual path's best case: 0.82x at 1,000 rows (1 ms)
  and 0.99x at 10,000; at 4 threads 0.85 to 0.96x, with 4 to 12 MB more memory;
- rows given up on at the last (a long list that mixes objects and lists): 0.92x.

`results/rust_1_thread.txt` was run while the machine was busy: it has single inputs as low as
0.50x that the recheck did not repeat, so read the two together. The 1-thread column above takes
the recheck's figure where an input is in both. No 32-thread run was made of the final code.

## Checks

- 306 `genson-core` tests pass with `avro,parquet`, the same with `dag-typed-ir`, and 309 with
  `record-avro`, with and without `dag-typed-ir`; 218 of the CLI and bridge. 722 Python tests
  pass with the route off and on, before the last change (the copy after 8 rows).
- New random cases for shared values: ids from a few or new each time, given twice, with odd values
  among them, on 1, 2 and 4 threads. They and the older random cases compare with the usual path.

## To take it up again

Merge master in, have it reviewed, and run CI. The default is one line of
`infer_json_schema_only`. `scripts/compare.py` ran the inputs: the `adv` ones are described by
their names only (ids by fields, or depth), and were not scripted. The rest are from
`2026-12-27-in-place-inference/scripts/gen_corpora.py`.
