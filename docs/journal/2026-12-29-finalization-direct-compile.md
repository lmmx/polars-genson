# Direct finalization after the audit

29 December 2026

**Advance only the default-off `record-avro` writer for wide, record-heavy Avro
workloads.** [Review the four-file diff](https://github.com/lmmx/polars-genson/compare/8c359c3d1eb25560b3bb33e8a8bb226d42b99e56...27dd714e75ef560275b53cb0dced58986e1781c0)
on `research/finalization-direct-opt-in`. The patch is one commit on the pinned
master. Enable `genson-core/record-avro` and request Avro. Removing the feature
restores the existing route. The larger research branch stays separate.
No production merge, release, default change or i9 dispatch.

The isolated writer uses the existing DAG after rewrite. It preflights a nonempty
record root, scalar fields, a single nullable type, records, arrays and maps.
It declines depth 16, complex unions, annotations, definition-pointer names and
unsupported shapes before emitting a partial Avro tree. It reuses the converter's
name handling, constructors and collision resolution. On refusal the current
converter runs once. JSON and debug requests retain the existing paths.
There are no dependency, lockfile, reader, decoder, CLI, Python or CI changes.
The feature is a build choice. It applies to every admitted record, regardless of width.

## What the isolated change buys

The following are elapsed milliseconds for a single Avro request on the public
API, using the repository's stock release profile. The timer includes worker
shutdown. Each comparison is the median of 16 fresh runs per arm and width.
The instruction and allocation columns come from separate measured builds on the
same inputs. All changes are relative to the writer's own parent. Negative changes
are reductions.

| Input | 1 worker, base → writer | 4 workers, base → writer | Wall change 1 / 4 | Instructions 1T | Allocated bytes 1T | Peak RSS 1 / 4 |
|---|---:|---:|---:|---:|---:|---:|
| Entities, synthetic | 399.70 → 168.30 | 382.68 → 139.70 | −57.9% / −63.5% | −63.73% | −48.59% | −44.8% / −44.3% |
| 2,000 wide fields | 70.64 → 37.41 | 67.47 → 26.06 | −47.0% / −61.4% | −49.29% | −42.37% | −35.1% / −25.1% |
| 500 colliding names | 13.80 → 8.68 | 16.04 → 10.34 | −37.1% / −35.6% | −37.50% | −38.28% | −11.1% / −5.4% |
| Real L12, default options | 26.50 → 23.00 | 27.82 → 24.90 | −13.2% / −10.5% | −18.46% | −8.48% | −6.7% / +0.1% |

The entities and 2,000-field cases won all 16 paired runs at each width.
The real L12 result is less certain.
Its four-worker savings were 6.4% and 15.2% in the two blocks. L26 saved
8.41% of instructions and 6.86% of wall at four workers, below the screen.
Synthetic claims saved 0.95% / 2.72% wall. A direct hit alone says little about
how much of the call was spent converting the schema.

With decoding included, the isolated writer saved 17.32% / 16.01% wall on
2,000 wide fields. Adding pruned-schema and configuration serialization left
13.48% / 15.06%. On real L12, pipe alone saved just 2.33% at four workers,
while the metadata consumer saved 14.55%. These are separate experiments.
The performance claim ends at the specified consumer. Parquet compression,
file I/O, Python, and Polars conversion are outside the measurement.

The isolated writer is deliberately smaller than the original C2. It preserves
the stock collision pass and misses the **historical C2** 40% end-to-end
instruction target on collisions at 37.50%. It qualifies under the separately
pinned lifetime screen. The frozen C2 result remains the result of the larger
implementation.

## Which increments pay for themselves

The [decision protocol](../../research/finalization_compile/LIFETIME-PLAN.md)
was committed at `be1759f` before the new pricing. Exactness is a veto.
For each increment, seek at least 10% fewer lifetime instructions and 10%
lower median wall at **both** widths with at most 5% higher peak RSS on
two relevant inputs. A repeated consumer on the same input gets one vote.
The screen uses unrounded medians. The supplemental cases never earn credit.
The full [Avro and decode comparisons](2026-12-29-finalization-direct-compile/research/summary.csv)
include both parent and cumulative results. Do not sum the incremental percentages.

| Increment and input | Consumer | Instructions 1T | Wall 1T / 4T | Decision |
|---|---|---:|---:|---|
| C1 vs base, 30-row claims | Avro | −14.45% | −17.60% / −11.16% | Useful |
| C1 vs base, real claims Parquet input | Avro | −20.55% | −15.81% / −18.74% | Useful |
| C1 vs base, synthetic claims | Avro | −20.57% | −17.79% / −34.41% | Useful |
| C2 vs C1, entities | Avro | −64.09% | −61.30% / −63.64% | Useful |
| C2 vs C1, 500 colliding names | Avro | −67.96% | −62.36% / −59.97% | Useful |
| C2 vs C1, 2,000 wide fields | Avro | −50.12% | −51.59% / −63.72% | Useful |
| C3 vs C2, 2,000 wide fields | Pipe | −15.94% | −10.43% / −12.67% | Narrow win |
| C3 vs C2, 2,000 wide fields | Metadata | −16.45% | −10.81% / −9.9952% | Borderline miss |
| C3 vs C2, three sensors | Metadata | −25.74% | −10.43% / −42.53% | Tiny control |

- **C1, typed DAG.** Four distinct claims inputs clear the numeric screen. The
  effect also survives decoding on the real Parquet and synthetic claims inputs.
  Retain this result for claims. Replacing the DAG and its builder path would
  expand this patch and overlap the separate summary-to-DAG work. The small
  integration candidate needs neither change.
- **C2, direct Avro on C1.** Six non-guard inputs clear the screen including
  the tiny control. Wide schemas dominate. On the three claims cases above and
  L12 with Wikidata options, incremental Avro savings are under 1% of instructions.
  Isolating the common record case on the stock DAG captures most of the wide
  benefit without depending on the whole research compiler.
- **C3, direct Arrow on C2.** Keep this experimental. Two inputs cross the
  arithmetic thresholds, but the second is a three-row control with submillisecond
  timing variation. There is only one substantial qualifying input. The metadata
  result on that input rounds to −10.00% in the CSV and misses before rounding.
  On the seven-row positive pruning control C3's additional metadata instruction
  saving falls from 17.50% to 8.37% when it has to emit and prune Avro.
  The isolated writer saves 24.29% on that active treatment against its own base.

Only the isolated writer is proposed for integration. The research branch is
based on the earlier campaign and is unsuitable as an integration diff.

## Timing and regression checks

The primary comparison uses a four-CPU cloud container. Inputs, borrowed views
and the pool are prepared before timing. The measured call includes rows, merge,
DAG creation and rewrite, admission or refusal, fallback, consumption, and all
destruction through the last deferred builder drop. One worker yields into its
own queue. At four workers polling can consume CPU while another worker drops a
builder. Process CPU includes this cost. The independent stock-release example
uses scoped worker joins with no library edits or admission counter. Calibration,
verification IPC, file writes and hashes stay outside the timed calls.

[Research](2026-12-29-finalization-direct-compile/research/summary.csv),
[isolated](2026-12-29-finalization-direct-compile/isolated/summary.csv),
[stock release](2026-12-29-finalization-direct-compile/public/summary.csv) and
[active pruning](2026-12-29-finalization-direct-compile/pruning/summary.csv)
cover 8,608 fresh processes. The [two blocks](2026-12-29-finalization-direct-compile/blocks.csv)
show both medians and matched wins. The second block repeats the entire matrix
after a large first-block fluctuation. RSS is process high water including input
preparation. Cumulative requested bytes, live bytes, instruction counts, process
CPU and elapsed time answer different questions. Percentage changes are never
added across stages or consumers.

**Claims and C3.** The historic 1.4–2.3% pipe instruction regression compared
different boundaries. The new common path prepares row views outside, charges
schema serialization only for a consumer that requests it and drains every
destructor. On real claims, L12 Wikidata and synthetic claims the incremental
pipe instruction changes are +0.39%, −0.03% and +0.61%. The associated four-worker
wall changes are +1.28%, +3.28% and +1.23%. There is no case for a claims-specific
Arrow optimization here.

**Required keys and C1.** The frozen +60.96% allocation result concerns the
local DAG stages. The new L26 Avro lifetime adds 0.88% at one worker. The first
four-worker sample added 6.60%. Eight forward/reverse samples per arm give
medians of 339.00 and 342.37 MB, a 0.99% rise with overlapping ranges.
[Reusing a symbol scratch buffer](2026-12-29-finalization-direct-compile/scratch/f1.jsonl)
cuts L26 F1 bytes from 4.93 to 3.12 MB while increasing F1 instructions from 74.91
to 81.84 million. Lifetime bytes at one worker fall only 0.78% and instructions
rise 0.58%. On real Parquet claims instructions rise 0.99%. On synthetic claims
the scratch trims F1 from 193.41 to 186.30 million instructions, still above
the base at 182.60 million. That saves 0.38% of lifetime instructions and 1.41%
of one-worker bytes.
Reject the trade. The first trial reused C1's allocation executable. A hash
check caught it. The archived measurements come from the private rebuild.

**Small-schema and fallback costs.** The [rotated controls](2026-12-29-finalization-direct-compile/order.csv)
are 4,480 additional fresh processes, outside the primary medians. The cloud
session restarted during that check. The incomplete run was discarded, the
binary hashes were rechecked, and the whole control was rerun on the same CPU
model and limits. The percentages below use the ratio of medians. The table
also gives the median of paired ratios, CPU and win counts.

- C1 on three sensors is a real caution. Pipe wall rose 71.75% / 25.76%,
  from 0.32 / 0.76 ms to 0.56 / 0.95 ms. The direction persisted with rotation
  (+49.72% / +71.48%). The preallocated typed DAG is paid for even here.
  Cumulative bytes rose 5.08% / 5.06%, about 13 KB, despite lower instruction
  counts. This does not establish the cause of the latency spread. Keep C1
  out of the small-schema path. The isolated writer uses the stock DAG.
- C2 on synthetic claims at four workers rose 20.18% in block one, 2.40% in
  block two and 11.42% pooled relative to C1. The rotation gave +2.62% wall
  and −0.36% CPU. The events pipe slowdown of 7.14% / 7.50% became
  0.96% / 2.11%. These are weak targets for direct Avro. No incremental claims or events
  speedup is assumed for C2. On the wide C3 pipe comparison rotation gave
  −11.18% / −9.08%, confirming sensitivity near the cutoff.
- The isolated writer's three ordinary declines added 0.006–0.059% instructions.
  Their one-worker allocation increments were 52–300 bytes. The primary public
  early refusal showed +23.74% / +13.81% wall against the parent, including
  +17.6% / +19.7% with the writer compiled out. With all six permutations and
  72 runs per arm and width the enabled change was −7.47% / +3.12% against the
  parent and −3.18% / +0.37% against the disabled child. Against the parent,
  late refusal was +2.07% / +0.25% and depth refusal was −7.73% / +2.30%.
  Four-worker late and depth refusals still cost 9.30% and 6.22% against the
  disabled child. These small calls do not justify a guarantee of free fallback.
- The isolated series has no wall or allocation regression above 5% at both
  widths on the same input and consumer. Single-width outliers remain. For
  example, the 10.94% one-worker real claims Avro slowdown was 0.40% on
  rotation. The four-worker labels pipe went from +12.27% to −0.73%.
  Rotated L12 Wikidata Avro was +7.84% / +4.62%, while the scoped public
  build was −5.73% / −1.58%. Use the opt-in for workloads where conversion
  dominates. There is no evidence for a default switch.

## What was checked

The [original campaign](https://github.com/lmmx/polars-genson/blob/de76dd229782bf244b28e9a439e0e47cd99a27fd/docs/journal/2026-12-28-finalization-direct-compile.md)
ends at [CP4](https://github.com/lmmx/polars-genson/commit/7658539082610715368cf4d2c6f4cfaf1ad03fdc).
The original five pinned hashes, ladder, raw archive, prediction bands, gates, model and
independent audit remain intact. Its old pipe hash establishes batch geometry only.
The [matched historical view](2026-12-29-finalization-direct-compile/matched_summary.json)
omits two baseline-only entries from each of the Avro and pipe tables. All remaining
fields match the old summary. The lifetime series is separate.

[Audit closures](../../research/finalization_compile/AUDIT-FOLLOWUP.md) include the
following changes.

- An error in the selected union branch unwinds immediately. On success the traversal
  visits ignored and pruned definitions to keep name resolution aligned. Nested bytes
  failures, later duplicate references, generic aliases, and both map encodings have
  regression tests. There is no attempt to resume a partially consumed cursor.
- The proof now records the actual root `anyOf`, depth and nullable behavior. Arena
  checks cover ID exhaustion and span ends. The checks preserve the reserved sentinel
  and do not rely on allocating a multigigabyte test object.
- Differential probes found additional cases involving punctuation and Unicode,
  branch ordering, non-object children, reference-like names and misleading depth
  resets. Corrections or conservative fallback preserve the current converter
  contract. The separate semantic corrections remain disabled.

The verification runs match **ordered bytes** against the base in each configuration.
The IPC stream contains the entire Arrow struct as a column, including root validity,
nested values, offsets, ordering and nulls. The frame also records plan availability,
per-batch typed or fallback execution and ordered pruned values with absolute indexes.
The runner directly compares files and retains independent SHA-256 receipts.
Same-size changes to data, order or nullity must change the evidence.

Each campaign covers 22 original inputs and four controls at one and four workers.
The six comparisons per input and width are JSON, Avro, and both map encodings for
each decode consumer. The 312 cells include 208 decode cells and 1,170,528 row
visits per arm, counting repeated treatments. The underlying inputs have 146,316
rows per pass. All corpus conversions succeeded. C3 compiled 184 of the 208 decode
cells directly. The isolated writer compiled 160, including all ten real inputs.
The two reference builds also matched one another. The targeted one-worker
release differential ran 10,000 direct attempts across both map encodings,
with 9,744 full decodes and 256 matching errors. The suite also ran with two workers.
Errors receive no performance credit.

The three-row sensors input has an empty prune set. Even the named claims
configurations exercise the nonempty-set branch without changing their metadata
schema. The additional [pruning control](2026-12-29-finalization-direct-compile/pruning/verify.jsonl)
uses the same seven CLI rows with pruning off and on. All 96 outputs agree on
four removed values at zero-based rows 1, 2, 4 and 5, with their full paths and
payloads, or zero removals when disabled. Active pruning reduces the metadata
schema from 2,148 to 1,843 bytes. The original unpruned schema remains available
for normalization.

## Independent review and ownership

The reviewer signed off on correctness and feature isolation of
[`27dd714`](https://github.com/lmmx/polars-genson/commit/27dd714e75ef560275b53cb0dced58986e1781c0)
against [`8c359c3`](https://github.com/lmmx/polars-genson/commit/8c359c3d1eb25560b3bb33e8a8bb226d42b99e56).
The writer blob is `dab4115bf5a14211602c6644866f54980df6da63`.
Their seeded replay matched ordered Avro for 3,002 accepted schemas and verified
18 expected refusals. A separate Cargo rerun reproduced it. Those refusal probes
checked admission only. Integration tests and measured controls exercise the
complete converter fallback. The review also checked that `materialise` accounts
for the compiler attempt and any fallback materialisation once.

A separate read-only measurement review at `62dfae3` found no blocker to collecting
elapsed times. It flagged the sensors prune set, polling during the four-worker drain
and the difference between comparing schema bytes and charging configuration
serialization. The performance judgments in this journal are separate from both
reviews. [Test results](2026-12-29-finalization-direct-compile/tests.txt) include
the research, feature-only, opt-in, default and handoff runs.

The [DirectSlot handoff](https://github.com/lmmx/polars-genson/blob/28400ee2314474b82be7bc607ce72c06212f94ac/docs/journal/2026-12-29-directslot-integration.md)
owns the in-place reader, summary and DAG emission on #336 at `43610e9`. Its
code pin is `c794551d`. A disposable composition at `28400ee` hooks the writer
into the shared `rewrite_on_dag` and consumes the completed Avro record once
in `finish`. All ten filtered tests passed with `GENSON_IN_PLACE=1`. No changes
were made to that branch. Reuse that hook if integrating on top of the handoff.
The patch against the pinned master targets its existing counted path. No DirectSlot,
streaming decoder or forced-map speedup is included or added to these results.

## Replay

The [replay guide](../../research/finalization_compile/LIFETIME-REPLAY.md) records
the pins, feature sets, independent generator, supplemental controls and commands.
See [provenance](2026-12-29-finalization-direct-compile/provenance.txt) for tool
versions and input digests. Each directory includes binary hashes and raw
process receipts. From this branch with full Git history the following command
validates the archive and recomputes all decision tables.

```bash
python3 research/finalization_compile/scripts/audit_evidence.py
```
