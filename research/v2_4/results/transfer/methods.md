# Timing-free transfer study

[Design](design.md) · [Pre-freeze review](review.md) · [Control data](controls)
· [Input definitions](split_b.json) · [Price book](prices_ordered.json)

## Evidence and eligibility

2.5.0 wraps an unchanged 2.4.0 trace. The original stage inventory,
merge census, anchors, scheduling witnesses and checks remain mandatory.
Each additional block records key visits, previous-position key hits,
object visits, previous-position object hits, hits in the object
lookup table and members inserted in freshly interned objects. Rebuild
the same slices and require matching indices, file hashes, key counts,
object counts, states, joins and output. Match visits across pools.
No duration, observed worker assignment or target-specific price is
required for projection. Projection reports which stages changed.

Apply row prices only to the unwrapped interned default NDJSON route
with a single flat object per row, no joins, scalar-seed and object-only
state counts and positive key visits in each block, throughout the ladder
and at all P. Fall back to the locked 2.4.0 row forecast with a flag on
uncovered shapes or unidentified streaming work. Wrapped keys bypass
row_key. Keep the original pricing for these and other routes. Either
missing evidence or contradictory counts reject the trace.

For label pipelines also record the footer, group sizes, codec and page
index presence. Record the count, ordered rows and exact payload bytes
for each physical reader together with group intersections and skipped
prefixes and tails. Verify row cuts against scheduled ranges, byte cuts
against one another and against common boundaries of the logical decode
partitions. Unsplit means one serial reader and zero reader tasks.
Only Zstd and uncompressed label columns with a common codec are priced.
The original complete physical read instruction counter is retained.
It includes work outside decoding, with no direct conversion to time.
A sliced decode never replaces a physical read.

## Row controls

The [controls](probes.py) keep rows, bytes, vocabulary and type
populations fixed while changing the schema masks that repeat. At
widths 4 and 24, compare 256 masks against four per 512-row 1T
block. Divide the instruction difference by additional objects.
The two width contrasts identify 3,055 Ir per object plus 328 per
member. Separately, 8-row runs of the same 64 masks isolate previous
object lookup and permuting key positions isolates missed key reuse.
Their measured medians are 194 and 143 Ir, respectively. Lookup cost
varies with width. The width 4 and 24 rates were 104 and 284 Ir.
A [vocabulary contrast](vocabulary.py) keeps zero previous-key hits
and the same number of fresh objects at two different key cardinalities.
The average 457 Ir per new key replaces the mixed table-entry charge.
Keep the earlier seeded block setup cost.

Subtract these terms at the high anchor, extrapolate the streaming
remainder per byte, then add actual local costs at each P. Use the
low anchor as a sensitivity check. For worker time, the same creation
contrasts identify separate marginal ns per object and per member
for each pool including the measured additional table populations.
Charge remaining Ir at the median normalized rate on stable streams
and on streams with object lookups, weighted by the block's actual
previous-object hit share. New object and member charges are paid
once. In the shipped schema.rs the row marker encloses the indexed
collect. The block length is computed earlier. Each task seeds its
own RowStates. All other time in that marker is assigned to the fork.

## Reader controls

Vary codec, row groups, and page size on identical logical payloads
of 422 kB, 1.69 MB and 2.86 MB. In the [separate intervention](intervention.json)
hold the file and P fixed and request 1, 4, 8 and 16 readers. The
counterfactual only changes a disposable control build. It records
open, projection, selection and builder setup separately from collecting
batches, with seven processes per treatment and matched Arrow hashes.

For 32 compressed groups at 4T, changing from four to 16 readers
changed median summed setup from 37 to 78 µs and collection from
3.48 to 3.28 ms. At 1T, going from one group to 128 at fixed small
payload increased stage time from 0.57 to 2.89 ms. Per-reader setup
alone cannot account for this. Use the median setup per reader by P
(4.16, 4.52, 5.99 µs). [Direct markers](ordered.json) isolate planning
and array assembly around the fork. Compute the extra ordered cost
per group by differencing 128 and four groups, and the fixed term from
the median remainder across layouts. The latter is 35–40 µs here.

At 1T, divide the aggregate worker time after setup by complete physical
Ir for Zstd and by decoded string bytes for raw files, on one-group
controls. The rates are 0.1006 ns/Ir and 0.141 ns/byte. Price remaining
work per additional group by differencing matched dense and flat files
at fixed payload after removing the change in the base charge. This
gives 16.48 µs for compressed and 6.45 µs for raw. Allocate the base
charge by exact decoded bytes and the extra charge by groups touched.
The file can have several readers of one group. The charge accounts
for the total number of additional groups only. Measure changes in
aggregate body time at each P on matched split controls, separate
from setup and launch. No stretch on the body of an unsplit reader.
Reuse 2.4.0's original ordered fork and placement simulation.

## Reconciliation, uncertainty and checks

For every stage conserve total wall and worker capacity. Discard the
earlier attempt to estimate ordered work as idle gaps less modeled
fork overhead. Their difference reached −19.8 µs on 4T rows, because
one worker can execute during another worker's activation. The reader
panels and independent review led to direct markers. [Initial](crosscheck.json)
and [revised](checks_ordered.json) development checks are both retained.

Keep the original log sensitivity and decision conventions. Propagate
dispersion across the independent row controls plus half the anchor
disagreement. Re-price reader controls leaving out each logical
population in turn, retaining the separate common setup intervention.
Use 1.4826 times median absolute log error at 1T and of normalized
scales for the full reader span. Include dispersion of downstream
decode, conform and drop spans across different layouts of identical
inputs. Different physical fingerprints get independent reader terms.
Equal layouts share terms. This conservative approximation can withhold
real decisions and has no guaranteed coverage. The next score reports
the empirical tradeoff.

There are 58 stage controls with seven process observations per P.
39 enter the prices, two switching-key contrasts are diagnostic, and
the ten width-12 or width-9 and seven separate reader-population checks
are excluded from pricing. These are development checks. Some raw row
contrasts were inspected during design. They do not constitute blind
evidence. Worker prices also use the distinct vocabulary, setup and
ordered boundary probes. Median stage errors in percent follow.

| Checks | 2.4.0 at 1/2/4T | 2.5.0 at 1/2/4T |
|---|---|---|
| Rows | 38.04 / 31.46 / 20.38 | 6.28 / 11.83 / 10.02 |
| Read | 21.68 / 29.56 / 32.24 | 10.97 / 14.84 / 18.67 |

Row Ir median error fell from 3.82 to 1.44%. Reader Ir is observed
at full length for both versions. The 4T read uncertainty is material.

## Source identity and score

[Exclusion](exclusion.json) binds 731,585 distinct hashes including
the old 317,418-hash inventory, six older synthetic sets, XL seeds
2201 and 23091, both peer studies, all A sources and the B calibration
and control checks. Include canonical hashes for A and the new row
and reader probes in addition to their original byte strings. Check
every incoming arm against the exclusion set and other logical
sources. Require equal sorted logical row multisets within each source.
A different row order or key permutation is an intervention within a
pair. These tests establish exact membership for the enumerated strings.
They do not claim exhaustive semantic deduplication.

[Runner](runner.py) requires committed files and exact native identities
for the live stages. Reuse identical sample ladders only for ordered,
byte-identical known-label inputs, verifying the rebuilt slice digests.
The [scorer](scoreboard.py) uses the original evaluator with B metadata
and feeds each interval-bearing version through its wall-interval slot.
Independently aggregate the median of source medians for each metric
and median of mechanism medians for absolute delta error. Keep signed
deltas, raw run blocks, coverage and parity. The frozen hypotheses and
all stopping rules are in the design. The Git sequence demonstrates
recorded order and cannot prove that a file has never been accessed.
