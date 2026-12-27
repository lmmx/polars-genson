# 2026-12-27: Rows read into one tree in place, opt-in

`GENSON_IN_PLACE=1` makes the calls that want only a schema read rows into one tree per block
of rows, with no tree or interned state for each row. The schema is the same, key order
included. It is off by default. This is the integration of S1, the in-place summary of
`research/perf-swarm-5-cost-model` (aa5e897), whose journal entry there is
`2026-12-27-schema-merge-reduction.md`; none of the mechanisms it was compared with came along.

**Recommendation: merge it opt-in. Do not make it the default yet.** What a default would need
is at the end.

## What it does to inference

Medians of 7 rounds in fresh processes on 4 cores, off against on, schemas identical
(`results/inference.txt`; the speed-up is of `infer_json_schema_only` alone).

| Input | 1 thread | 4 threads | Allocations | Peak RSS, 4 threads |
|---|---|---|---|---|
| Wikidata claims (4 chunks) | 1.45 to 1.72x | 1.41 to 1.55x | 69 to 95% fewer | 3 to 11% lower |
| Labels, descriptions, aliases (9) | 1.30 to 3.96x | 1.27 to 5.12x | 92 to 99% fewer | 6 to 43% lower |
| Wikidata claims, 30 rows of 3 MB | 1.45x | 1.22x | 66% fewer | 392 to 201 MB |
| Sitelinks, forced to be a map (not read in place) | level | level | the same | the same |
| Synthetic, read in place (10) | 1.15 to 4.15x | 1.17 to 5.06x | | lower |

`s30_descriptions` read 0.92x at 1 thread in that run and 1.30x over 15 more rounds
(`results/inference_recheck.txt`), as in the runs before it; the table has the second. The
machine is a shared one: the sitelinks control, whose code is the same either way, moved by up
to 1.28x between runs.

By the scorecard's rule (3% or more, quartiles apart) nothing read in place got slower but the
small records below. S1 itself was 0.96x at 1 thread on two of its held-out inputs and raised
the peak by 10% on map churn.

## `processed_count`

The two paths count different things. The shipped builder counts distinct schemas among the
rows (`docs/concepts/inference.md` documents it); S1 counted rows that were not blank. A tree
built in place does not know the rows apart, so it cannot give the documented number.

The documented number is kept. `infer_json_schema` and `infer_json_schema_from_strings`, which
return it, never read in place, so neither does `genson-cli`, which prints it. The new
`infer_json_schema_only` returns the schema and no count, and it alone looks at the switch.
Nothing public changes meaning, and no caller can be given the other count. The Python calls use
it except with `debug=True`, where they print the count and so take the shipped path.

## What changed from S1

- **`required`** is one counter for each property (it is required if every object at that place
  held it), for S1's bit masks, wide vectors and epoch stamps. The Lean lemmas about masks and
  epochs (`InPlaceMerge`) no longer describe this code; parity rests on the tests below.
- **Mixed long lists** (10 or more items, an object and a list at one place) are refused by
  stamps of the row at each node. S1 walked the subtree at each list, quadratic in the nesting.
- **`{}` beside `[]` in one row** is ordered as the shipped path orders it, where S1 refused.
- **Trees that are mostly copies** are given up (`Summary::repeats`), which S1 did not do: see
  below.
- Rows go straight into the DAG that the rewrite reads. No `unsafe`, and no new dependency.

It was faster than S1 on two claims chunks at 1 thread (1.23 and 1.35x), and level or better at 4.

## Keys of their own

A map from ids gives every row new keys. The tree builds a copy of the record under each, where
the shipped path stores the record once. S1 took 3 to 6 times as long there, with up to 4
times the memory, and its held-out inputs did not show it.

Three rules were tried. Bytes read for each node, and then values read for each node and their
growth, were both defeated in review by rows with longer strings, a few huge rows, or lists of
numbers; the second also gave up on 3 of 6 real claims parts. The rule kept measures the cause:
each time the tree doubles it hashes the subtrees added, and gives up where there are over 8
times as many nodes as the distinct ones take. Real claims reach 6.9 at 1, 4 and 8
threads; records of 10 fields under new keys are over 10. Copies show at the first look, even in
one row. The looks cost about 1% of the CPU on the largest claims chunk.

What it costs still:

| Rows | Time | Memory |
|---|---|---|
| Given up on | up to 1.2x; 1.4x at worst in one run (`late_churn`) | the same |
| Records of up to 7 fields under new keys (kept) | up to 1.8x | up to 2.3x the growth |
| Wide records under new keys, few rows for each thread (given up on late, or not at all under 4,096 nodes) | up to 2.3x (2 to 5 ms), and 2.1x on 64 threads (28 to 60 ms) | not measured |

The last is because a tree is first looked at when it has 4,096 nodes, and there are 4 blocks
for each thread, so many threads' blocks can each be under that. The merged tree is looked at too
as each block is added, which took 64 threads from 4.8x to 2.1x (`results/threads.txt`; run with
more threads than cores). The DirectSlot qualification against this branch
(`2026-12-27-directslot-pr336-qualification.md`) pointed that out.

## Python, and wikidata-pq's claims

717 Python tests pass with the switch off and on, each with streamed decoding (#335) off and on.
Direct calls on real chunks (`results/python_calls.txt`, outputs identical): `infer_from_parquet`
1.13 to 2.70x, the expression on claims 1.30 to 1.38x, and `normalise_from_parquet` with no
schema 0.97 to 1.11x, where decoding is most of the time.

Wikidata-pq infers claims only where a chunk misfits its stored schema. Its own process step was
run on 6 real parts that misfit the schema from before wikidata-pq#172, and on 2 that fit
(`results/claims_step.txt`; medians of 8 paired rounds, output files byte-identical in all four
ways):

| | Inference stage | Whole step, 1 thread | Whole step, 4 threads |
|---|---|---|---|
| In place | 1.40 to 1.90x, and 1.11 to 1.57x at 4 threads | 1.01 to 1.09x | 1.01 to 1.20x |
| Streamed decoding (#335) | | 1.05 to 1.22x | 1.06 to 1.22x |
| Both | | 1.11 to 1.35x | 1.12 to 1.29x |
| In place, on the parts that fit | not run | level | level (0.92 and 0.96x, no code of it runs) |

Peak memory is the same in all. Single rounds vary by 10 to 30%, so the few percent of the first
row are at the edge of what this can show. **This will not speed up a normal release:** none of
106 parts sampled from the 23 December dump sends its claims this way under today's schema (#335).

## With M1 and M5

- **M1 (forced maps)** never meets this. M1 is for configs that force a field to be a map, and
  reading in place declines those, so there is no combined gain to state. Merging
  `research/m1-crossover-experiment` conflicts in one place in `schema.rs`: M1 kept inline the
  block that is `finish` here.
- **M5 (streamed decoding, #335 at 3ac8f9c)** merges cleanly. The gains are of separate stages,
  and the table above has them as measured together.

## Checks

- Tests compare 12,000 random sets of rows and configs with the shipped path, as text, and more
  than a third must be read in place. Others fix the order of lists and objects, `required`
  across blocks, long lists, maps of new keys, and what is left to the shipped path: errors, forced maps, `debug`,
  few strings. Four deliberate faults in the reader were each caught.
- 506 Rust tests pass (genson-core with `avro` and `parquet`, genson-cli, the bridge).
- Review by a separate agent, three passes, with its own fuzzer: about 161,000 cases read in
  place under every option, up to 8 threads, no schema different. It found the slow shapes above.
- Shipped behaviour it noticed, not changed here: with several bad rows, which one the error
  names varies between runs; and with `force_parent_field_types` naming a `record` and a `map`
  parent in one object, so can the schema.
- The three `b1_syn_*` inputs of S1's held-out set cannot be rebuilt, as their generator was
  never committed. `nested`, `mixed` and `skew` stand for them.

## Before a default

1. A release with the switch available, and wikidata-pq's own runs with it on.
2. A run on a machine with 16 or more real cores, for the last row of the costs table.
3. Then on for `infer_json_schema_only` alone. Not for forced maps, and not for the calls that
   return `processed_count`, whose number it cannot give.

## To repeat it

`scripts/gen_corpora.py` writes the synthetic inputs, and `scripts/in_place_bench.rs` is an
example to build in genson-core (once more with `alloc-stats`) for `in_place_bench.py`. The real
chunks are wikidata-pq's `bench-data` branch at e8c97e1. `claims_step.py` drives #335's `call.py`
on its misfit parts, and `python_calls.py` drives `python_call.py`; their paths are those of the
machine they ran on.
