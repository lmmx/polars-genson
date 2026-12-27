# 2026-12-27: Streaming decode with a row-level fallback, qualified on Wikidata-PQ's JSON-routed claims

The M5 checkpoint (`research/m5-streaming-typed-decode`, 4d144b8c) decodes a row's JSON straight
into Arrow columns, with no token tape, and decodes the whole batch again by the tape when any
row can't be streamed. This entry checks it on the calls that Wikidata-PQ really makes of
genson, and replaces the batch-level fallback with a row-level one.

- **Result:** with `GENSON_STREAM_DECODE=1`, decoding JSON-routed claims takes 26–38% less CPU on
  chunks that really misfit the schema, and 35–50% less on chunks that fit. The whole
  normalise call takes 9–18% and 4–20% less. Peak memory is unchanged.
- **Output:** the same as the tape's and as the published 1.6.1 wheel's: files, lookup,
  quarantine and errors.
- **Fallback:** only the row that fails is decoded again. A guard stops streaming where rows fail
  too often to pay for it.
- **Off by default.** In the release of 23 December 2026 none of the sampled chunks routes its
  claims through genson's JSON path, so this says nothing about a release's wall time.

## The receipt

On the checkpoint, `cargo test -p genson-core --lib` passed 158 tests with `m5-stream` and 149
without, with 3 ignored in each. The checkpoint has one bug, which the review below found:
`wrap_root` naming a pruned field panics (index out of bounds). The tape gives a null.

## When claims reach genson as JSON

Wikidata-PQ (afd65496) builds claims to Parquet itself while it splits the dump. A part whose claims
don't fit `claims.avsc` is left as JSON, and genson normalises it. So does a run with
`WIKIDATA_SPLIT_CLAIMS=json`. On 54 chunks of 10,000 lines from four places in the
23 December 2026 dump:

| `claims.avsc` | parts | left as JSON |
|---|---|---|
| today's | 106 | 0 |
| before wikidata-pq#172 | the same chunks | 6, each with a field the schema lacks |

The path matters when Wikidata adds a field, not in an ordinary run. Those six parts are the
"misfit" workloads below, run with the schema they misfit. A misfit chunk is decoded strictly, found
to misfit, scanned and inferred again, then decoded with the wider schema.

## Where streaming stops

On 4 cores a 10,000-row chunk is 16 batches of about 624 rows.

| Chunk | batches that abort | position in the batch, by bytes | wasted, batch fallback | wasted, row fallback |
|---|---|---|---|---|
| p50-7 | 1 of 16 | 98% | 1.95 MB | 1.4 KB |
| p50-8 | 1 of 16 | 95% | not measured | 11.6 KB |
| p50-13 | 1 of 16 | 23% | not measured | 1.5 KB |
| tail-1 | 1 of 16 | 14% | 0.69 MB | 3.5 KB |
| tail-5 | 1 of 16 | 54% | not measured | 1.1 KB |
| tail-10 | 1 of 16 | 17% | not measured | 3.7 KB |

- In each, one row aborts in the strict decode, and none after the schema widens.
- Claims and term maps that fit (head, p25 and tail of the dump) have no abort at all.
- A field that first appears mid-run (`claims_evolve`) aborts one row in the first of three passes.
- With 1% of rows quarantined, every batch aborts. The row fallback streams 99% of the bytes.

`aborts.json` holds every position. Row waste includes the cost of undoing the row, as bytes.

## The fallback

**An aborted row is undone, not the batch.** `Column::truncate` cuts each column back to the
rows finished so far. The tape then decodes that row into the same columns, and streaming goes on
from the next. A test compares the columns buffer for buffer with ones that never saw the row.

**The guard.** Streaming goes on while a call has fewer than 4 aborts, or while

    wasted <= streamed / 2 + taped / 16

in bytes, summed over the call's batches. The first term is what streaming has saved, and the
second lets a call that has stopped streaming try again now and then. `wasted` also counts what
undoing costs (cutting an Arrow null bitmap or boolean column copies its bits), so that many
short rows in one batch can't make it quadratic.

No admission test runs beforehand: rows that abort can't be told from their first bytes, and a
fitting call would pay for looking.

## CPU and memory

Medians of 6 interleaved rounds on a shared 4-core VM. Each round calls Wikidata-PQ's own process
step in a new process. Percentages are against the tape in the same build; "batch" is the
checkpoint's fallback.

| Workload | decode CPU: batch | decode CPU: row | whole call CPU: batch | whole call CPU: row |
|---|---|---|---|---|
| 6 real misfits | −22 to −43% | −26 to −38% | −7 to −17% | −9 to −18% |
| the same parts, fitting | −32 to −45% | −35 to −50% | −6 to −15% | −4 to −20% |
| head / p25 / tail claims as JSON | −47 / −41 / −33% | −47 / −49 / −44% | −19 / −12 / −12% | −19 / −19 / −16% |
| labels / descriptions / aliases | −14 / −7 / −28% | −20 / −9 / −18% | −9 / −2 / −11% | −9 / −8 / −6% |
| sitelinks (no figure for its decode alone) | | | −14% | −2% |
| field appears mid-run | −32% | −36% | −9% | −13% |
| 1% / 10% of rows quarantined | +17 / +4% | −18 / −23% | +8 / +2% | −1 / −10% |
| 1% / 10% with a repeated key | +9 / +19% | −43 / −26% | −4 / +11% | −10 / +2% |

On the real misfits the two fallbacks are level within the noise, since one batch in 16 is
decoded twice. The row fallback earns its place where failing rows are spread out: there the
batch fallback loses time and the row one keeps most of the gain.

Peak RSS moved by at most about 1% either way. Callgrind counts 688M instructions for 200 claims
rows against the tape's 1,270M (−46%), and 83M for 1,000 labels against 102M (−18%). The tape
path itself, after sharing code with the streamed one, runs 2% fewer than master on claims
and 0.2% more on labels.

## Worst cases

| Workload | decode CPU: batch | decode CPU: row |
|---|---|---|
| last row of every batch fails | +63% | −41% |
| second half of every batch fails, each at its last byte | +36%, +52% | +35%, +11% |
| 16 giant rows, all failing at the end | +26% | +16% |
| every row has a repeated key at its end | −6%, +2% | +12%, −5% |
| every row is quarantined | +4%, −4% | −2%, +5% |

Where there are two figures, the second is from 14 more rounds. The "second half" case swings
between runs (an earlier 5 rounds, before the undo cost was counted, gave −3%), so treat it as a
slowdown of up to about a third of the decode. It added 5–7% to the whole call.

Batches of 400,000–800,000 tiny flat rows that fail 1–50% of the time ran up to about 35%
slower than the tape, and usually within 15%. It stays linear.

## Checks

- **Parity:** 1.6.1, the tape and the streamed decode agree on every workload, by the SHA-256 of
  each output file, and on the error text. The timing runs above also had no differences.
- **Tests:** the Rust suite with `avro,parquet`, and the Python suite with the option off and on
  (713 passed, 3 skipped, 2 expected failures each time).
- **Fuzzing:** random schemas and rows against the tape, comparing values and buffers. About 48
  million rows and 4.5 million aborts on the final code, some with the guard bypassed, had no
  difference.
- **Review:** an independent reader found the `wrap_root` panic and the uncounted undo cost. Both
  are fixed and tested, and a second reader found no defect in the fixes.

## Not covered

- **Real quarantine rows.** The quarantined workloads have injected `error` snaks. A
  `philippesaade` part of real ones errors the same way in all three builds, so it shows only that
  errors agree.
- **One map of a million keys, then many maps of 17 or more keys in the same batch,** decodes
  about 2x slower streamed: the set of seen keys keeps its size and is cleared for each map. The
  guard can't see it, as no row aborts. The checkpoint does the same.
- **`normalise_to_json`** still uses the tape only.
- Rows over 4 GiB and columns past the 32-bit offset limit weren't run.

## Files

`2026-12-27-stream-decode/` has the scripts, with this machine's paths left in: `split_dump.py`
and `split_old.py` make the routed chunks, `json_parts.py` splits with every table left as JSON,
`make.py` perturbs them, `drive.py` times `call.py`, and `stats.py`, `parity.py` and `traces.py`
read the results. `final.jsonl` and `recheck.jsonl` are the timings. The "batch" mode and the
abort traces need an experiment build that holds both decoders, which isn't kept here.
`fuzz.rs` is the fuzzer, to be mounted as a test module of `stream.rs` (its `ALWAYS` and `STR`
hooks bypass the guard and count strings).
