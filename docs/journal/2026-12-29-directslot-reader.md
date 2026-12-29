# DirectSlot L1 reader investigation

**For the updated #336, use [the current investigation](2026-12-29-directslot-reader/current/README.md).**
See the [candidate self-review](2026-12-29-directslot-reader/current/review.md)
and [physical plan](2026-12-29-directslot-reader/physical.md).
This first series preserves the measurements against the earlier #336.

**Research only. HOLD remains in force.** Continue from [a9e69b7](2026-12-29-directslot-qualification.md)
against [#336](https://github.com/lmmx/polars-genson/pull/336) at `43610e93`.
The [measurement protocol and fixture search](2026-12-29-directslot-reader/README.md)
cover all experiments. The original score recomputed byte-for-byte for cells,
controls and counters. All ten previous wall misses, the repeated mixed Bm
failure and the absent shuffled input remain recorded. No original ablation,
L2Q or Avro work, integration PR or merge.

## 0 · Repeat the held reader and locate misses

[Stock counters](2026-12-29-directslot-reader/00-hold/cg.jsonl) ·
[compiled sites](2026-12-29-directslot-reader/00-hold/sites.tsv) ·
[parity and routes](2026-12-29-directslot-reader/00-hold/check.jsonl)

Three fresh S1 vs `28400ee2` pairs gave 42,095 vs 55,503, 42,117 vs 55,526
and 42,087 vs 55,541 simulated misses (+31.84% to +31.97%). Ir fell 6.49%.
The first pair charged 18,259 vs 33,685 misses to the recursive reader, including
inlined code. In both arms the initial token range test missed 4,569 times, the
jump table 2,764 times and the string test 2,127 times.

The held reader's whitespace test before the colon (`0x524d84`) missed 8,777
times in 12,484 visits vs seven for S1. The compact corpus has no such spaces.
The post-value comma whitespace bit test missed 1,745 times and the slot flag
test 3,589 times. The delimiter and flag paths merit separate investigation.
No inference about physical mispredictions or elapsed time follows from these PCs.

The extra [stock jump dump](2026-12-29-directslot-reader/00-hold/jumps.cg.xz)
shows the branch at `0x524d84` taken 12,484/12,484 times yet missing 8,721 times.
It shares its seven low address bits with `0x50ef04`, the equality result in
`Object::find_miss`, never taken in 9,626 visits. Sharing those bits permits
a conflict when recent history also matches. With [17 address bits](2026-12-29-directslot-reader/00-hold/jumps17.cg.xz)
the first site missed 16 times and the latter zero. This sensitivity accounts for
much of the gap. It does not isolate just one pair of conflicts. Total mixed Bm in
[the diagnostic](2026-12-29-directslot-reader/00-hold/wide-index.jsonl)
was still 2.34–2.42% higher. All six [archived replay tests](2026-12-29-directslot-reader/00-hold/replay.txt)
passed in a fresh HOLD build.

## 1 · Compact separator dispatch, rejected alone

[Code 69122c53](https://github.com/lmmx/polars-genson/commit/69122c53e448ec73ceaa7ae27ef1418e99053339)
· [screen receipts](2026-12-29-directslot-reader/01-separators)

The summary sink checks for adjacent colon and comma directly. Noncompact
members still use the ordinary JSON whitespace and punctuation checks.
Other sinks retain the original path through a compile-time constant.
Mixed Ir improved 8.10–8.11% vs S1. All three stock Bm pairs still fail
(+6.18%, +6.32%, +6.43%). The wider predictor gave +4.73% to +5.18%,
worse than HOLD in that diagnostic. Retain the reduction in actual work as
a starting point. All 18 parity and route pairs and nine targeted tests passed.
Both HOLD and this variant allocated 168,616 bytes on mixed 1T vs 177,028
for S1. Giant 1T requested 73,535,137 vs 88,257,936 bytes. All measured
allocation and live bounds passed in the screen. See [HOLD](2026-12-29-directslot-reader/00-hold/alloc.jsonl)
and [separator allocations](2026-12-29-directslot-reader/01-separators/alloc.jsonl).

The old jump dump shows a second opportunity. The wide tag comparison
at `0x50eea7` missed 5,325 times over 15,284 visits. Test four tags in one
bucket before comparing key bytes. Keep exact comparisons and the same
slot budget, then check memory independently.

## 2 · Four-lane bucket lookup

[Code 245b5854](https://github.com/lmmx/polars-genson/commit/245b5854)
· [receipts](2026-12-29-directslot-reader/02-buckets)

This experiment retains separator dispatch. A bit mask selects candidate
lanes in each four-entry bucket. A full key equality check confirms each hit.
Empty lanes terminate a search because insertion always fills the first free
lane and there is no deletion. Ten targeted tests passed, including a forced
zero-tag collision spanning three buckets and wrapping around the table.

**Reject alone.** All three stock Bm comparisons now pass (−0.32%, −0.24%,
−0.46%). The 17-bit diagnostic also improves by about 5.7%. This benefit
includes work outside the compiled lexer, whose own misses remain above S1.
The cost is material. Only 2.93–2.94% of mixed Ir is saved vs S1. That
passes the formal Ir gate but gives up more than half the prior saving.
The 18 paired parity and route checks passed. Allocation checks follow separately.

In the first mixed profile, [inclusive costs](2026-12-29-directslot-reader/02-buckets/numbers.txt)
for `number_kind` account for 424,320 Ir. A plain fraction of at most 300
bytes cannot violate the strict magnitude limit of 10^308. Preserve the
lexer’s grammar and range checks, and pass this fact directly to the sink.

The [bucket allocation control](2026-12-29-directslot-reader/02-buckets/alloc.jsonl)
passed the applicable live and allocation limits. Mixed 1T requested 168,616
bytes again. [Audit the screens](2026-12-29-directslot-reader/audit.py)
with Python 3.12 to check pair order, probe identities, hashes, routes,
coverage and allocation bounds and print all counter failures.

## 3 · Pass validated decimals to the summary

[Code 3db59cb6](https://github.com/lmmx/polars-genson/commit/3db59cb6)
· [receipts](2026-12-29-directslot-reader/03-decimal)

The lexer distinguishes a bounded fraction from a long number, integer or
exponent. Only the summary opts in to using the classification directly.
Every other sink receives the original number event. Both numeric callbacks
check bailout. All eleven focused tests passed, including comparisons to
`number_kind` around length and magnitude limits and invalid fraction syntax.

**Provisional candidate.** The three mixed pairs save 9.14–9.15% Ir and
1.61–1.76% stock Bm vs current S1. The wider diagnostic saves 5.40–5.83% Bm.
All five screening slices save Ir and all 18 reference pairs agree. The
recursive reader still has 27,116 misses vs S1's 18,259 on the first pair.
The first-byte range test, indirect jump and quote test contribute
4,951 + 2,764 + 2,349 misses. Try mapping the leading byte to a dense enum
to make one dispatch decision while retaining the same grammar.

The [allocation pairs](2026-12-29-directslot-reader/03-decimal/alloc.jsonl)
pass the screen. The [five additional input checks](2026-12-29-directslot-reader/03-decimal/stress.jsonl)
agree on hashes and routes. Against current S1 the next and last windows,
reversed rows and sorted keys all save instructions and misses. **Spaced JSON
is a counterexample.** With spaces around separators the decimal reader executes
7,919,266 vs 8,530,028 instructions but misses 65,464 vs 49,355 times (+32.64%).
HOLD missed 44,038 times. Keep this diagnostic visible outside the original gates.

## 4 · Dense leading-byte classification

[Code 6a51a888](https://github.com/lmmx/polars-genson/commit/6a51a88)
· [receipts](2026-12-29-directslot-reader/04-classes)

Classify each initial value byte with a 256-entry table derived at compile
time from the same function that other sinks use. All validation still runs
in the existing parsers. Eleven targeted tests pass. Check whether transferring
work from conditional branches to an indirect jump actually lowers total Bm.

**Reject.** Stock Bm exceeds S1 by 5.49–5.67% despite 9.34–9.35% fewer
instructions. The indexed jump alone misses 10,685 times in 12,984 visits
in pair zero. The wider predictor improves on S1 but cannot replace stock.
Return to the ordinary leading-byte match. Try a single whitespace table
in place of both compact separator branches.

Separately, the [expanded stock panel for iteration 3](2026-12-29-directslot-reader/03-decimal/panel.tsv)
has fewer Ir and Bm in all 12 available slices. Giant Ir falls 7.91% and
both arms bail. The [raw counter records](2026-12-29-directslot-reader/03-decimal/panel.jsonl)
use the original window without instruction dumps. The missing slice stays open.

Iteration 4 [allocation checks](2026-12-29-directslot-reader/04-classes/alloc.jsonl)
pass. They cannot offset the mixed counter failure.

## 5 · Classify whitespace once per byte

[Code 3e9ed1d3](https://github.com/lmmx/polars-genson/commit/3e9ed1d)
· [receipts](2026-12-29-directslot-reader/05-whitespace)

The [spaced diagnostic](2026-12-29-directslot-reader/03-decimal/space-sites.tsv)
locates 9,974 misses at a loop bound and 9,148 and 7,459 at the two whitespace
bit tests. Remove both compact separators and the value table. Build a
whitespace table from the four-byte grammar used by the ordinary sinks.
Keep the decimal and grouped lookup work. The first eleven focused tests pass.

**Advance.** All three mixed comparisons pass. Ir savings are 8.11% and
stock Bm falls 6.98–7.19%. The wider diagnostic also saves over 6% Bm.
The recursive reader now accounts for 23,776 misses in pair zero vs
33,685 at HOLD, still above S1. On [the spaced check](2026-12-29-directslot-reader/05-whitespace/space-sites.jsonl)
the result is 38,112 misses against 49,305, with 7,766,908 vs 8,529,635 Ir.
All five Ir screens pass, though PHP empties has only about 0.6% headroom.
Try retaining the original eight-byte slots and selecting the initial probe
position arithmetically. Compare complexity, savings and sensitivity.

The [allocation screen](2026-12-29-directslot-reader/05-whitespace/alloc.jsonl)
passed and [all five additional checks](2026-12-29-directslot-reader/05-whitespace/stress.jsonl)
reduced both Ir and Bm vs S1. No measured route or hash differences.

## 6 · Original slots with arithmetic probe selection

[Code 00da00d1](https://github.com/lmmx/polars-genson/commit/00da00d1)
· [receipts](2026-12-29-directslot-reader/06-home)

Keep the new whitespace and decimal paths. Instead of grouping tags, select
the second slot when the home slot is occupied by a different tag. Never skip
an empty slot or a matching tag. Continue with the original linear probe,
retaining byte equality. Twelve focused tests pass, including wraparound with
both equal and different tags and checking the four JSON spaces against
characters U+0000 through U+00FF.

The [expanded iteration 5 counters](2026-12-29-directslot-reader/05-whitespace/panel.tsv)
pass all available hard limits. The claims and deep-escape Bm increases
remain visible. They have no separate Bm bound in the freeze.

Iteration 6 improves mixed Ir by 9.43% vs S1 and Bm by 3.28–3.49%.
The wider predictor agrees on direction. The spaced case falls from
49,325 to 39,837 misses. PHP empties saves just 0.55% Ir. Compared
with iteration 5 this offers a smaller diff and better mixed Ir at
the cost of less Bm headroom. Of 24,526 misses charged to the first
mixed reader, 3,090 come from scanning digits. Test a word-at-a-time
whole-digit scan. Preserve the short integer and fractional grammar,
continue into the scalar loop for long or truncated inputs and measure
the impact on PHP's many one-digit numbers.

Iteration 6 passed the [allocation controls](2026-12-29-directslot-reader/06-home/alloc.jsonl).
The [five sensitivity cases](2026-12-29-directslot-reader/06-home/stress.jsonl)
save both Ir and Bm vs current S1. For spaced input this was 7,661,716
vs 8,530,247 instructions and 39,799 vs 49,387 misses.

## 7 · Whole-digit prefix by machine word

[Code 73c8f0f0](https://github.com/lmmx/polars-genson/commit/73c8f0f)
· [receipts](2026-12-29-directslot-reader/07-digits)

For the summary only, read the first eight bytes of a nonzero whole
part when available. An ASCII digit maps to 0 through 9 after XOR with
0x30. The high bit after adding 118 distinguishes the other low bytes.
A carry cannot cross a digit-only prefix. The test covers every byte
position, all 256 byte values and four tails. All thirteen focused tests pass.

Iteration 6 passed [all 107 available parity pairs](2026-12-29-directslot-reader/06-home/parity.jsonl)
(92 fast, 15 fallback) and the [available counter limits](2026-12-29-directslot-reader/06-home/panel.tsv).
Deep-escape Bm is +11.60%, r90 claims +2.80% and c0 claims +1.03%.
These increases remain diagnostics. The original shuffled file is absent.

**Iteration 7 advances.** All 18 screen parity pairs agree. Stock mixed
Ir improves 9.57–9.59%, Bm improves 13.39–13.49% and both directions
hold with wider indexing. The reader's exclusive Bm falls to 20,048,
down from 33,685 at HOLD. PHP empties saves only 0.28% Ir. On entry
to a nonempty array or object the lexer already consumed whitespace
before checking for an empty container. Test skipping it again only
after consuming a comma.

All [allocation checks](2026-12-29-directslot-reader/07-digits/alloc.jsonl)
passed. Every [sensitivity input](2026-12-29-directslot-reader/07-digits/stress.jsonl)
improved both counters. On spaces, Bm is 35,377 against 49,378.

## 8 · One whitespace scan on container entry

[Code 00a78392](https://github.com/lmmx/polars-genson/commit/00a78392)
· [receipts](2026-12-29-directslot-reader/08-entry)

Move the loop's whitespace scan to the comma arm, since the opening
delimiter was followed by a scan before the empty-container check.
This simplification affects the shared parser in all sinks. Require
a concrete benefit to justify the broader scope. All thirteen focused
tests pass. A [separate grammar sweep](2026-12-29-directslot-reader/grammar.rs)
on HOLD, 7 and 8 checks the summary and token tape against serde_json
including malformed numbers, truncated members and depth boundaries.
All three versions agree on 30,158 inputs (3,467 valid), within the
common supported domain.

**Reject for this task.** The entry change saves more Ir (10.72% mixed,
4.02% PHP) and clears the five screens. But the first stock mixed
comparison has 40,040 total and 23,782 exclusive misses, vs 36,495
and 20,048 for iteration 7. The wider-index results are close. Keep
the stronger repeated stock result and avoid moving whitespace scans
in the generic array and object loops. The entry change is preserved
in history. This is a scope and counter decision, not a wall-time ranking.

## Selection · Return to 73c8f0f0

The [expanded stock comparison](2026-12-29-directslot-reader/07-digits/panel.tsv)
against current S1 passes the available deterministic gates. Mixed Ir is
7,225,174 vs 7,992,094, Bm 36,446 vs 42,118. Giant churn falls 7.91% in
Ir with fallback in both arms. The 0.28% PHP Ir saving is thin. Bm on
nested empties increased 8.55%, outside the G1 Bm scope. Keep these
facts visible for physical work. The original shuffled case is still
unavailable. Proceed to full verification with no changes to this code.

### Confirmation on the unmodified window

Iteration 8's [allocation results](2026-12-29-directslot-reader/08-entry/alloc.jsonl)
pass the same limits. This does not change the selection. For iteration 7
the [parity run](2026-12-29-directslot-reader/07-digits/parity.jsonl)
agrees on hashes and routes for all 107 available pairs (92 fast, 15 fallback).
The [extended guard test](2026-12-29-directslot-reader/07-digits/guard.txt)
rejects all four giant rows after exactly 4,096 equivalent nodes. The
[code review](2026-12-29-directslot-reader/review.md) covers the new diff.

The first row below uses the primary scorer's inputs. The two [fresh repeats](2026-12-29-directslot-reader/07-digits/repeats.jsonl)
use the same binaries and window, without instruction dumps. All three pass
the original mixed limits against S1. PHP Ir stays below S1 by 0.28% in both
additional pairs. No wall time from Callgrind is scored.

| Order | S1 mixed Ir | L1 mixed Ir | S1 mixed Bm | L1 mixed Bm |
|---|---:|---:|---:|---:|
| S1 then L1 | 7,992,094 | 7,225,174 | 42,118 | 36,446 |
| L1 then S1 | 7,992,271 | 7,225,644 | 42,137 | 36,408 |
| S1 then L1 | 7,993,161 | 7,225,671 | 42,182 | 36,494 |

The [primary self report](2026-12-29-directslot-reader/07-digits/mixed-self.txt)
still charges 20,048 misses to the two recursive reader symbols vs 18,259
on S1. S1's separate member lookup has 2,578. One libc site has 9,528 on
S1 and 2,971 on L1. The 5,672 whole-window improvement cannot all be
attributed to the lexer. The 2,321 misses on the decimal-point decision
suggest testing whether the same word could cover both kinds of short
number. Require a benefit large enough to justify any additional parser logic.

The [supplemental replay](2026-12-29-directslot-reader/qualification/adverse.tsv)
is byte-identical to the HOLD receipt. All 30 available checks passed,
including forced sitelinks fallback. Eight entries depend on unavailable
files, including the original shuffled input. Neither the legacy push-run
history nor the adjacent Wikidata research branches supplied it. The
[profile archive](2026-12-29-directslot-reader/07-digits/profiles.tar.xz)
retains all 24 primary and eight repeat Callgrind outputs for iteration 7.

## 9 · Classify short integers and fractions in the same word

[Code 1d622252](https://github.com/lmmx/polars-genson/commit/1d622252)
· [receipts](2026-12-29-directslot-reader/09-two-stops)

Select the first non-digit, or the second after a dot. The second stop
can be trusted after a dot because the dot cannot cause a carry. Leave
long tokens, leading zeros, exponents and incomplete fractions to the
ordinary grammar. A single bounded-number event carries the integer
flag. Check the byte mask across all positions and suffix byte values
and compare both sinks on the grammar sweep. Separately, rerun the
selected build without per-arm feature names to check layout sensitivity.

**Reject the two-stop form.** It saves 10.08% Ir and 11.14–11.20% stock
mixed Bm vs S1. The first exclusive reader count rises to 20,491 from
20,048 on iteration 7. All 18 parity pairs match. PHP saves 0.52% Ir.
The [site report](2026-12-29-directslot-reader/09-two-stops/sites.tsv)
shows 2,166 misses at `0x5257e7`, the check for a dot before deciding
whether the fraction was empty. The slow grammar dot check contributes
another 154. Together these cost almost exactly the prior 2,321.
The [scalar oracle](2026-12-29-directslot-reader/short_words.rs) agrees on
4,194,304 candidate words. Try clearing the first stop only
when it marks a dot. A stop exactly one byte after the
first can only mean a dot with no digit.

All 18 [allocation pairs](2026-12-29-directslot-reader/09-two-stops/alloc.jsonl),
13 targeted tests and 30,158 grammar inputs passed on iteration 9. The
separate wide-index counter experiments save 11.48–11.73% mixed Bm vs S1.

## 10 · Remove an initial dot from the stop mask

[Code 93fd6b14](https://github.com/lmmx/polars-genson/commit/93fd6b14)
· [receipts](2026-12-29-directslot-reader/10-dot-mask)

After finding the first non-digit, clear its bit with `mask & (mask - 1)`
only when it marks a dot. Subtract zero for an integer. The distance
between the first and final stops distinguishes no dot (0), missing
fractional digit (1) and a fraction with at least one digit (≥2).
A successful checked lookup of the first stop proves that mask is nonzero.
The same scalar oracle passed with overflow checks enabled.

For the physical plan, the [narrow runner](2026-12-29-directslot-reader/narrow.py)
applies the frozen guards to the subset. Its [HOLD readback](2026-12-29-directslot-reader/qualification/narrow-hold.txt)
reproduces both G3, both G4 and the G1 Bm failures and missing rows in scope.

Thirteen focused tests and all 30,158 grammar cases passed. All 18
[route pairs](2026-12-29-directslot-reader/10-dot-mask/check.jsonl)
matched. Against `43610e93`, mixed Ir falls 9.92% and total Bm falls
6.98–7.39%. The first stock reader count is 23,475. The [exponent
test](2026-12-29-directslot-reader/10-dot-mask/sites.tsv) now accounts
for 6,123 misses in 6,140 visits. It shares low address bits with a
second branch in the reader. With wider indexing total Bm falls
18.43–18.59% vs S1 and reader misses are 17,319 vs 17,997. That gap in
sensitivity makes this a useful control for another build, though it
does not displace iteration 7 on the old head.

### Contract controls on the initial comparator

[Iteration 6](2026-12-29-directslot-reader/contracts/00da00d1-rust.tar.xz)
and [iteration 7](2026-12-29-directslot-reader/contracts/73c8f0f0-rust.tar.xz)
passed 180 and 181 default-feature Rust tests, respectively, including 111
and 112 library tests. Two were ignored. All six archived replay tests passed
on each, including Lean vectors and the sets of 600 and 2,000 random cases.
The extra-feature library runs passed 176 and 177 tests with three ignored.
Clippy on iteration 7 finished with pre-existing manifest warnings. All 32
[primary and repeat profiles](2026-12-29-directslot-reader/07-digits/profile-check.txt)
match the recorded summary and total event vectors.

**Discarded Python build.** With overlapping archives sharing a Cargo target
directory the first Python extension invocation for iteration 7 reused the
iteration 6 binary. Its SHA-256 matched exactly. The partial run was stopped
and [preserved](2026-12-29-directslot-reader/contracts/rejected.tar.xz) without
credit. The harness now defaults to separate target paths, touches changed
sources immediately before Cargo runs, checks for actual compilation from
the requested root and compares the copied module's digest with the build.
The rebuilt module had a different digest and contained `decimal_prefix`.
The Rust test logs identify the correct source roots independently. The
primary measurement binaries used per-revision features.

## Baseline change during the investigation

The first series used the live head `43610e93`. A later check returned
[b07d875a](https://github.com/lmmx/polars-genson/commit/b07d875aee9b0842447b80aa8f43aae10f0b5da8).
It incorporates upstream #337 behind an off-by-default feature and changes
the shared rewrite return type. Preserve the first series as historical.
Move the decision to [a new research branch](https://github.com/lmmx/polars-genson/tree/research/directslot-l1-reader-current)
directly off that #336 head. Port the L1 diff in isolation. Keep the new
upstream code untouched and `record-avro` disabled. Remeasure before
drawing any current-head conclusion. Do not run or pool an obsolete
primary lifetime comparison.

All 18 allocation controls for iteration 10 pass. The [full first-series
audit](2026-12-29-directslot-reader/qualification/screens.txt) verifies
pairing, identities and memory across all eleven screens including HOLD.
The [feature receipts](2026-12-29-directslot-reader/qualification/features.tsv)
verify every one of the 24 measurement executables against its Cargo
artifact. Each enabled exactly the expected features. In the secondary
[matched-feature build](2026-12-29-directslot-reader/common/00-hold/cg.jsonl)
the old HOLD excess was 37.62–37.95% rather than 31.84–31.97%. The S1
miss count changed more than the held reader's. These are diagnostics
on the original head.

The [iteration 7 Python rerun](2026-12-29-directslot-reader/contracts/73c8f0f0-python.tar.xz)
on the verified extension completed with 722 passes, three skips and
two expected failures **per switch combination**. Both flags independently
took the values 0 and 1. The [iteration 6 outputs](2026-12-29-directslot-reader/contracts/00da00d1-python.tar.xz)
show the same counts. Its wrapper returned 127 after all four test commands
had completed because the shell script was edited during execution.
The [receipt audit](2026-12-29-directslot-reader/test_receipts.py)
verified the four individual final summaries, the copied module digest
and the Rust compilations for [iteration 6](2026-12-29-directslot-reader/contracts/00da00d1.txt)
and [iteration 7](2026-12-29-directslot-reader/contracts/73c8f0f0.txt).
The refreshed builds use the fixed script from the start.

Using identical manifest feature names and a shared checkout location,
the [old pair's single-stop result](2026-12-29-directslot-reader/common/07-digits/cg.jsonl)
is 9.56–9.82% fewer total mixed misses on stock and 10.65–10.99%
fewer on the [wider diagnostic](2026-12-29-directslot-reader/common/07-digits/wide-index.jsonl).
All 18 routes match. Stock reader-only misses still exceed the reference
by 15.63–15.64%. Ir falls 9.59–9.60%. Keep these separate from the
per-revision feature results above.

### Closing the first-series controls

The [six matched-feature executables](2026-12-29-directslot-reader/common/binaries.txt)
cover separate plain and allocation builds of the old #336, held L1
and iteration 7. The [audit](2026-12-29-directslot-reader/common/audit.txt)
retains the held Bm failures. All 18 allocation pairs for [held](2026-12-29-directslot-reader/common/00-hold/alloc.jsonl)
and [iteration 7](2026-12-29-directslot-reader/common/07-digits/alloc.jsonl)
meet their screen checks. Mixed 1T requested 168,616 bytes for both
L1 readers vs 177,028 for the reference. Iteration 7 refused giant
churn and requested 73,535,137 vs 88,257,936 bytes at 1T and 91,546,845
vs 150,440,289 at 4T.

The first research branch keeps the exact core tree from `73c8f0f0`. All current-parent
testing, further designs and the physical plan are on the
[updated research branch](https://github.com/lmmx/polars-genson/tree/research/directslot-l1-reader-current/docs/journal/2026-12-29-directslot-reader/current).
The original gates and decision remain open there.
