# DirectSlot L1 reader on updated #336

**Research only. HOLD remains.** This comparison starts at
[b07d875a](https://github.com/lmmx/polars-genson/commit/b07d875aee9b0842447b80aa8f43aae10f0b5da8).
It continues [the first reader series](../../2026-12-29-directslot-reader.md)
and [the original HOLD](../../2026-12-29-directslot-qualification.md). The
previous ten wall failures, repeated mixed excess and missing input stand.
Keep [all historical code and receipts](https://github.com/lmmx/polars-genson/tree/research/directslot-l1-reader).
No integration PR, merge or deployment.

## Decision

Keep **[f74dbb59](https://github.com/lmmx/polars-genson/commit/f74dbb59971491f47dfc6668eda915b9e574339b)**
for a [narrow physical check](../physical.md). Its core tree is
`6fd551a8b140bde798166ef407cd28c2d7397b23`. The branch tip restores
exactly that tree. This [self-review](review.md) covers the delta from
held L1. An independent reviewer has not signed off on this reader.

### Instruction and branch evidence

[Primary](12-boundaries/panel.tsv) and [reversed and repeated pairs](12-boundaries/profile-check.txt)
use stock Callgrind on one worker. Counts include only the call through
drop drain. Ir counts executed instructions. Bm counts simulated
conditional plus indirect misses. Each observation uses its own paired S1.

| Mixed 500 | S1 Bm | L1 Bm | Bm change | Ir change |
|---|---:|---:|---:|---:|
| [HOLD at a9e69b7](../../2026-12-29-directslot-qualification.md#g1-branch-misses), three pairs | 42,089–42,257 | 55,549–55,593 | +31.54 to +32.08% | −6.49% |
| Fresh reproduction on earlier #336, three pairs | 42,087–42,117 | 55,503–55,541 | +31.84 to +31.97% | −6.49% |
| Held port vs current #336, three pairs | 40,168–40,249 | 53,918–53,962 | +34.06 to +34.24% | −6.49% |
| Boundary reader, primary | 40,220 | 32,157 | −20.05% | −9.32% |
| Boundary reader, L1 first | 40,265 | 32,077 | −20.34% | −9.33% |
| Boundary reader, S1 first | 40,261 | 32,099 | −20.27% | −9.33% |

The [ordered trace](trace/README.md) explains the hottest conflict.
In held L1 the key comparison trained the same simulated counter in
the opposite direction before 8,655 of 8,706 misses at the pre-colon
whitespace check. The candidate uses a shared separator routine, a
byte table for whitespace and verified number endings, a checked
eight-byte number scan and a collision test at the first key slot.
There are no branch hints, alignment changes or unsafe loads in the
delta. Against held L1, the two exclusive `Lexer::value` contexts account
for [16,355 of the 21,841 misses saved](compare-costs.tsv) in a separate
jump trace. Against S1 most of the gain is in byte comparisons, which
had already improved on held L1.

The candidate executes fewer instructions in all 12 available primary windows.
Giant churn falls back and saves 8.63% Ir. PHP saves 1.75% Ir but
costs 5.16% more simulated misses. The [smaller public caller](public/observations.tsv)
confirms the mixed reader improvement with a different layout. Reader
Ir alone exceeds S1's by 4.68% while the whole call saves 744,979 Ir.
These counts cannot establish a physical speedup.

### Correctness and coverage

Both arms match counted inference in [107 of 109 cells](12-boundaries/parity.jsonl),
with 92 fast paths and 15 expected fallbacks. [30 of 38 supplemental
cells](12-boundaries/adverse.tsv) are available. The [contract matrix](contracts/f74dbb59.txt),
[summary comparison](12-boundaries/differential.txt), [callback checks](12-boundaries/callbacks.txt)
and [word oracle](12-boundaries/word-test.txt) agree. The original
`adv_shuffled_key_order.ndjson` remains unavailable after the [search](#additional-fixture-search).
The two full G1 cells and one 500-row window remain open. The 40-field
shuffle fails the [original census check](#missing-shuffle-identification).

[Primary allocations](qualification/cells.tsv) use separate executable
pairs. On mixed 1T, calls fall from 2,315 to 2,104 and requested bytes
from 177,028 to 168,616. Giant churn requests 73,535,137 vs 88,257,936
bytes at 1T and 91,283,905 vs 150,428,465 at 4T. Peak live bytes match
on both giant pairs. G5 covers 75 of 77 cells. All 75 available live
and RSS limits and all 49 applicable allocation limits pass.

### Cloud wall results · HOLD

[Seven wall failures](#serial-cloud-replay) remain among the 44 measured
cells with individual wall limits. All [ten earlier failures](held-walls.tsv)
also stand. These are different comparison pairs. No samples are
pooled between them. The geometric mean for the previously seen second panel
is 0.900905, with three individual failures. No claim of physical
speed follows. Prioritize the 1T giant and s90 descriptions on a real
machine. Both ran over the corresponding limit in every primary round.

[All screens](screens.tsv) · [Raw primary records](qualification/raw.jsonl) ·
[Independent score](qualification/verification.txt) · [Offline checks](#offline-checks) ·
[Candidate review](review.md) · [Physical plan](../physical.md)

## Subjects and scope

The initial comparator `43610e93` was superseded on #336 during the
investigation. The new head inherited #337, which introduced a gated
compiler and changed the type returned by the shared rewrite. Leave this
upstream code unchanged. Keep `record-avro` off in both arms and use the
ordinary pre-existing output formats for the same parity and cost checks.

| Role | Current research code | First-series code |
|---|---|---|
| #336 | [b07d875a](https://github.com/lmmx/polars-genson/commit/b07d875a) | `43610e93` |
| Held L1 | [f82d65e0](https://github.com/lmmx/polars-genson/commit/f82d65e0) | `28400ee2` |
| Whole-digit prefix | [0ddd1893](https://github.com/lmmx/polars-genson/commit/0ddd1893) | `73c8f0f0` |
| Decimal mask | [26cdb83c](https://github.com/lmmx/polars-genson/commit/26cdb83c) | `93fd6b14` |

The three-file held patch applied directly. Only `summary.rs` and
`tape.rs` differ between the held and experimental readers. For the
three ports in this table those files match the named first-series
commits exactly. Iterations 11–16 extend the ports on `b07d875a`. Retain the
one-worker drop behavior in all L1 arms. No change to the Avro paths,
feature list, default settings, dependency versions or public API.

The first-series winner saves the most mixed misses under stock Callgrind.
The decimal mask is included for its stronger result with a larger predictor
index. Repeat the held reader and the two distinct finalists on the new head
before deciding. Compare using the same screens, additionally checking
that stock behavior survives the change of binary. Revisit a design if
these controls expose a regression. Preserve every miss. The wider index
is diagnostic only. No historic ablation is rerun.

## Running each side

Run from the repository root. Use the [original setup](../../2026-12-29-directslot-qualification/README.md#collect-independently)
through verification of the input manifest. Have both research branches,
the historical objects listed there and #336 available locally. Use a fresh
scratch path at least three levels deep for the old cost-model generator,
for example `q=$(mktemp -d)/study` followed by `mkdir "$q"`.
Set the baseline explicitly. Leaving the selector unset reproduces the
first series. [subjects.py](../subjects.py) only accepts the two pinned pairs.
It redirects the two source identities. The frozen build helpers, runner,
panels and score functions are unchanged.

```sh
set -eu
export DIRECTSLOT_BASE=b07d875a CPUS=0-3 PYTHONDONTWRITEBYTECODE=1
d=docs/journal/2026-12-29-directslot-reader
for rev in b07d875a f82d65e0 0ddd1893 26cdb83c 5f16347c f74dbb59 \
           aa8d75c9 54090508 0ac6bcad 729f7d78; do
  python3 "$d/probe.py" "$q" "$rev" plain
  python3 "$d/probe.py" "$q" "$rev" alloc-build
done
```

For each experiment use the [screen](../README.md#method-fixed-before-measuring-the-alternatives)
with the already built executables and new, distinct output directories.
Keep the alternative predictor out of the physical plan and frozen gates.
The same JSON, Avro and two Arrow comparisons, panel membership, route
expectations, guard thresholds and absence checks apply on this head.
The compiled-in feature names are distinguished per revision to protect
against stale Cargo outputs. A separate matched-feature diagnostic checks
the effects of those names. Independent wall results will use the new
pair only, in a fresh runs directory.

[Source check](identity.py) and [digests](identity.tsv) compare each
selected commit's complete changed-file set, the ported drop edit and
the exact reader sources against their first-series counterparts. The
check derives the drop edit independently from `43610e93` and `28400ee2`
and applies just that edit in memory to the updated parent schema.
Recompute with `python3 "$d/current/identity.py" | diff -u "$d/current/identity.tsv" -`.

For the full comparison use the actual selected revision, keep a fresh
`$q/runs` and set `out` to a new directory. Collection and scoring remain
separate. All the commands below use the exported baseline above.

```sh
mkdir "$out"
python3 "$d/probe.py" "$q" "$rev" forced
python3 "$d/probe.py" "$q" "$rev" adverse > "$out/adverse.tsv"
for stage in check cg; do
  python3 "$d/probe.py" "$q" "$rev" run "$stage"
done
# Complete the untimed checks, builds, simulations and tests before timing.
for stage in wall control; do
  python3 "$d/probe.py" "$q" "$rev" run "$stage"
done
python3 "$d/probe.py" "$out" "$rev" score "$q/runs"
python3 "$d/verify.py" "$out" "$rev"
python3 "$d/narrow.py" "$out/raw.jsonl" "$rev" report
```

Use eight hex digits for `rev`. Keep plain and allocation measurements
separate. For an offline recalculation copy just `raw.jsonl` into a new
results directory and omit `"$q/runs"` on the scoring line. Compare
`cells.tsv`, `counters.tsv` and `controls.tsv` byte-for-byte with the saved
tables. The verification script independently evaluates the original
limits using unrounded samples. It requires the same missing-data
inventory as the preserved comparison.

## Reference change

All [29 input digests](inputs.txt) passed again in the [recorded environment](environment.txt).
The [reference-only comparison](references/cg.jsonl) holds reader design
constant. The older head went first, then second, then first. Stock
mixed Bm changed from 42,191 to 40,287, 42,117 to 40,187 and 42,100 to
40,140. Ir changed by less than 0.005% in each pair. The [two compiled
reader contexts](references/sites.tsv) together fell from 18,259 to 17,998
misses. The parent revision and probe fingerprint both changed, so the
cause cannot be assigned to a particular upstream line. This difference
justifies fresh pairs. The 1.02× limit still uses the actual S1 of each
pair. No substitution of older, more favorable counts.

Run the reference-only comparison as a separate initial-series screen
with `DIRECTSLOT_BASE` unset and `rev=b07d875a`. For the new reader
screens restore `DIRECTSLOT_BASE=b07d875a`.

Prefer an implementation that keeps or improves the held instruction
saving and reduces mixed misses across the two builds. Look at both
the compiled reader and the full inference window. Prefer the smaller
grammar change if the extra work in the mask version has no consistent
benefit. Only the stock, current-head full comparison decides gates.
Keep paired exploratory and sensitivity data separate from the primary.

The [wider predictor](references/wide-index.jsonl) measured 17,997
exclusive reader misses on both #336 versions in every pair. The
whole-window Bm difference in this diagnostic was between −0.21%
and +0.25%. The [18 parity pairs](references/check.jsonl) matched.
Taken with the primary difference this is consistent with sensitivity
to branch placement. It gives no hardware timing estimate.

For the independent build controls use [common.py](../common.py)
with the same environment. Only dependencies can be reused. This run
started with a copy of the release dependency cache excluding genson-core,
Cargo locks and `l1_window`. All ten builds use the identical checkout
path in turn. Their manifests have no per-arm feature names. Collect the
same stock, parity, allocation and alternate predictor controls on each
candidate in separate folders. Pass `"$common"` as the root to the
screen commands. The executable names follow the regular convention.

```sh
common="$q/common-b07d875a"
mkdir "$common"
ln -s "$(realpath "$q/inputs")" "$common/inputs"
ln -s "$(realpath "$q/bench-data")" "$common/bench-data"
python3 "$d/common.py" "$common" 0ddd1893 26cdb83c f74dbb59 5f16347c \
  aa8d75c9 54090508 0ac6bcad 729f7d78 > "$common/identities.txt"
```

Here the first four subjects, the next five and the last were built in
three batches using the same `compile_at_common_path` routine. The
inventory uses one row per revision and probe kind. Order is immaterial.

## Held L1 on the updated parent

[Receipts](00-hold) · [directions](00-hold/directions.tsv) ·
[stock jump dump](00-hold/jumps-stock.cg.xz) ·
[alternative jump dump](00-hold/jumps-wider.cg.xz)

| Order | S1 Ir | Held Ir | S1 Bm | Held Bm | Excess |
|---|---:|---:|---:|---:|---:|
| S1 first | 7,991,959 | 7,472,909 | 40,168 | 53,918 | 34.23% |
| Held first | 7,991,880 | 7,472,712 | 40,249 | 53,959 | 34.06% |
| S1 first | 7,991,820 | 7,472,799 | 40,198 | 53,962 | 34.24% |

The 6.49% instruction saving remains. **All three G1 Bm comparisons fail.**
The exclusive recursive reader contributes 33,130 vs 17,998 misses
in pair zero. On the independent jump dump, `0x524d84` before the colon
was taken 12,484/12,484 times and missed 8,739 times. The key equality
site `0x50ef04` at the same low-seven-bit index took 0/9,626 and missed
1,150 times. With wider indexing the two miss counts fell to 17 and
zero. The post-value whitespace site fell from 1,745 to 12. This
accounts for much of the gap without assuming just two colliding sites.

The larger-index mixed excess is still about 2.2%. On the stock screen,
the 40-key shuffle, sparse and required-drift slices show diagnostic
increases of 40.14%, 12.54% and 27.82% Bm despite lower Ir. All 18 screen
checks match on routes and hashes.

To regenerate directions, add `--collect-jumps=yes` to the mixed screen
twice as in the [original diagnostic](../README.md#predictor-sensitivity-diagnostic).
Save the compressed stock and alternate profiles under the names used here.
Run `python3 "$d/current/directions.py" "$d/current/00-hold" f82d65e0 0x50ef04`.
The directions table includes zero-miss contexts for the listed conditional
sites. The disassembly table lists only costs from contexts with misses.

## Single-stop reader on the updated parent

[Stock counters](07-digits/cg.jsonl) · [sites](07-digits/sites.tsv) ·
[parity](07-digits/check.jsonl)

All three pairs clear the unchanged mixed Ir and Bm limits. Stock mixed
misses are 36,354 vs 40,221, 36,340 vs 40,293 and 36,399 vs 40,182.
The mixed instruction saving is 9.59%. The stock reader still incurs
20,814 misses vs 17,998 in the first pair. The revised PHP Ir margin
is only 0.28%. Sparse, shuffled-40 and required-drift Bm change by
−10.37%, −20.25% and −36.06% vs this S1. The 18 reference pairs agree
on all hashes and routes. The 40-key shuffle cannot fill the G1 gap.

As an additional comparison, test a single separator routine for both
arrays and objects on top of the decimal mask. It consumes the whitespace
between comma and next value or member, eliminating the redundant scan
before the first entry. This addresses the small PHP margin while testing
the short-number representation with a different container loop. Keep
the ordinary tape and other sinks under the same syntax tests.

The [independent jump collection](07-digits/directions.tsv) confirms that the
large always-taken error no longer dominates. At the post-value check
`0x524e59`, 12,484 jumps were taken in 12,484 visits with 16 misses.
One new conflict is visible at `0x5244d9`, the depth check. It shares low
index 89 with that post-value check and missed 498 of 2,510 visits despite
never taking the jump. It missed zero in the [wider diagnostic](07-digits/wide-index.jsonl).
Total mixed Bm there was 10.76–10.84% below its reference. Reader-only
misses in this diagnostic were 20,299 vs 17,997. The big remaining conditional
sites concern the initial token class, member lookup, delimiter and decimal
point. The last of these still costs 2,321 misses.

The [full parity run](07-digits/parity.jsonl) matches all 107 available pairs
and the historical reference hashes. Both arms accepted 92 and both fell
back on 15. The focused [single-stop](07-digits/tests.txt),
[decimal-mask](10-dot-mask/tests.txt) and [shared-separator](11-separators/tests.txt)
tests passed on all three revisions including the grammar sweep.

## Decimal mask on the updated parent

[Stock counters](10-dot-mask/cg.jsonl) · [sites](10-dot-mask/sites.tsv) ·
[alternative indexing](10-dot-mask/wide-index.jsonl) · [parity](10-dot-mask/check.jsonl)

Stock mixed misses fell only 1.06–1.29% across the three orders, with
9.91–9.92% fewer instructions. All 18 parity checks match. The mixed
reader itself contributed 23,476 vs 17,998 misses in pair zero. The
exponent check at `0x524684` still misses 6,123 times in 6,140 visits.
In the wider-index experiment, mixed Bm fell 18.45–18.54% and reader
misses were down to 17,315 vs 17,997 in the first pair. PHP Ir fell only
0.25%. Prefer the single-stop reader so far on the strength of the stock
comparison and the smaller change to the number grammar.

Iteration 11 uses [5f16347c](https://github.com/lmmx/polars-genson/commit/5f16347c).
For iteration 12 extend its whitespace table to distinguish legal number
boundaries. Accept short numbers directly only on JSON whitespace, comma
or a closing delimiter. The caller must still check the actual delimiter.
Everything else, including exponents, uses the ordinary grammar. This tests
a positive terminator classification in place of an exponent exclusion.
Compare both changes against S1 independently of the still pending
matched-feature build and allocation checks.

### Untimed confirmation for 0ddd1893

The [full stock panel](07-digits/panel.tsv) saves instructions in all 12
available counter windows. Giant churn still bails and saves 7.91% Ir
against its 5% minimum. Two diagnostic Bm increases remain, 7.14% for
nested empties and 1.68% for r70 sitelinks. All available gated Ir and Bm
checks pass. Missing shuffled remains open. See [raw profiles](07-digits/profiles.tar.xz),
[the exclusive breakdown](07-digits/mixed-self.txt) and the independent
[profile readback](07-digits/profile-check.txt).

| Stock order | S1 Ir | Reader Ir | S1 Bm | Reader Bm | Mixed Bm ratio | PHP Ir ratio |
|---|---:|---:|---:|---:|---:|---:|
| S1 first, primary | 7,991,788 | 7,225,471 | 40,229 | 36,341 | 0.903353 | 0.997153 |
| Reader first | 7,991,655 | 7,225,161 | 40,226 | 36,327 | 0.903073 | 0.997174 |
| S1 first | 7,991,610 | 7,225,330 | 40,278 | 36,366 | 0.902875 | 0.997187 |

Only the primary counts towards qualification. To replay the two extra
pairs, run `python3 "$d/repeat.py" "$q" 0ddd1893 "$d/current/07-digits"`
in a fresh experiment directory with its `panel.jsonl` already collected.
The [extra receipts](07-digits/repeats.jsonl) contain no instruction dumps.

The [decimal-mask jumps](10-dot-mask/directions.tsv) confirm that the
exponent branch took the same direction on all 6,140 visits. The site
sharing low seven bits at `0x524e04` went the opposite way on all 12,484
visits. With wider indexing the first site missed twice and the second
site did not miss.

Iteration 12 [f74dbb59](https://github.com/lmmx/polars-genson/commit/f74dbb59)
passed 15 [targeted tests](12-boundaries/tests.txt), including 30,158 grammar
cases, and 4,194,304 [suffix combinations](12-boundaries/word-test.txt).
Reproduce the latter with overflow checks. The [scalar implementation](boundary_words.rs)
tests the legal boundary bytes directly.

```sh
{ git show f74dbb59:genson-core/src/tape.rs | sed -n '/^const fn is_space(/,/^struct Lexer/{/^struct Lexer/!p;}'
  cat "$d/current/boundary_words.rs"
} >"$q/boundary_words.rs"
rustc --edition 2021 --test -O -C overflow-checks=yes "$q/boundary_words.rs" -o "$q/boundary_words"
"$q/boundary_words"
```

## Identical-binary and allocation controls

The [reference-only allocations](references/alloc.jsonl) for `43610e93`
then `b07d875a` are identical at 1T on mixed (177,028 bytes) and giant
(88,257,936). The 4T giant request rose by 9,752 bytes, from 150,432,289
to 150,442,041. **Applying the strict G3 rule to this cross-parent
diagnostic fails**, as the [unaltered audit](references/audit.txt) shows.
Neither arm is L1. Do not fold this into a candidate pair or adjust G3.

[Six fresh processes](references/self.jsonl) per cell of unchanged
`b07d875a` quantify [repeatability](references/self.tsv). The single-worker
allocation calls, requested bytes and peak tracked live usage were identical
for both mixed and giant. The range of requested bytes at 4T was 9,952
on mixed and 15,648 on giant. The earlier difference fits inside this
range, which is insufficient to identify a cause. Even at 1T the observed
mixed Ir range was 622 instructions (0.0078% of the lowest count) and Bm
varied by 161 (0.40%). Report counts separately and avoid claims of exact
process-to-process determinism. The 4T allocator results retain their
strict original thresholds.

Run [repeatability.py](repeatability.py) with output JSONL path, arm and
scratch path, in that order. Omit the scratch path to audit existing
records. Keep these checks separate from the ordinary primary collection.
The cross-parent audit can be reproduced by running
`env -u DIRECTSLOT_BASE python3 -u "$d/audit.py" "$d/current/references"`.

### Build path and allocation checks on the held revision

The [same-manifest control](common/00-hold/cg.jsonl) fails G1 Bm in all
three pairs, +37.53–37.95% despite 6.49–6.50% fewer instructions. The
[reader sites](common/00-hold/sites.tsv) cost 33,649 vs 17,998 misses
in the first pair. Even the [wider-index check](common/00-hold/wide-index.jsonl)
is 2.40–2.62% over S1. The 18 route pairs match.

On the per-revision binaries the [held allocation checks](00-hold/alloc.jsonl)
request 168,616 vs 177,028 bytes for mixed 1T. Giant churn requests 73,535,137
vs 88,257,936 at 1T and 91,032,797 vs 150,446,041 at 4T. Both fall back,
as required. The combined [screen audit](00-hold/audit.txt) retains the
three stock Bm failures.

### Additional fixture search

The exact name was also searched across the GitHub default branches
available under `lmmx`. Only the published report, forecast and census
matched. [All 312 asset names on 145 releases](search/release-assets.tsv)
and [60 compressed Git objects](search/archives.tsv) had no match.
For tar archives the scan checked file names and member lengths. For
standalone compressed streams it checked payload lengths and the names
of the four missing inputs inside the decompressed bytes. The size band
included all lengths from 4,363,120 through 4,383,120. The scan excluded
the DirectSlot receipt archives created here. These are negative results
within the searched sources. There is still no provenance-backed fixture.

```sh
gh api --paginate 'repos/lmmx/polars-genson/releases?per_page=100' \
  --jq '.[] | [.tag_name, (.assets[]?.name)]|@tsv'
python3 "$d/current/search/archives.py"
```

### Additional semantic and memory controls

The [side-by-side test](differential.sh) adds both the held lexer and its
original summary, with the import pointed to that lexer, to a disposable
archive. It derives Debug for internal fields and compares formatted
token vectors, including offsets and escape flags, then refusal index and
the entire summary after each group. This exercises the optimized summary
and the ordinary tape separately. The [case generator](differential.rs)
includes numeric lengths at the signed limit and the validation cutoffs,
all byte-valued characters in selected positions, duplicate and escaped
keys, permutations across 16 and 64 slots, nested values and malformed
last rows. Run `bash "$d/current/differential.sh" "$q" 0ddd1893` in the
repository root with the named commits available.

For [0ddd1893](07-digits/differential.txt) all 29,952 numeric rows and
288 multirow groups (3,600 rows) agreed, including partial state on
refusal. The held lexer accepted 4,340 of the numeric inputs for the tape
and 4,148 through the stricter summary path. Both accepted exactly the
same cases as their new counterparts.

The [single-stop allocation screen](07-digits/alloc.jsonl) passes. Mixed
1T went from 2,315 calls and 177,028 bytes to 2,104 calls and 168,616
bytes. Giant requests fell from 88,257,936 to 73,535,137 bytes at 1T
and from 150,436,289 to 90,784,401 at 4T. Both probes report the same
giant peak live usage in each pair. All 18 routes and memory checks passed.

The [six-run control](07-digits/self.tsv) for 0ddd1893 spans 7,225,127
to 7,225,575 Ir and 36,295 to 36,374 Bm on mixed. The 1T requested bytes
are identical across runs for both workloads. At 4T all six giant
observations are between 90,776,753 and 90,784,401 bytes. These are
sensitivity data only. [All 30 available supplemental pairs](07-digits/adverse.tsv)
match HOLD, including forced sitelinks, with [separate executables](07-digits/parity-binaries.sha256).
The other eight entries are missing, including the three additional
historical inputs outside the standard matrix.

[All five perturbations](07-digits/stress.tsv) save 9.59–10.33% Ir
and 8.93–21.74% Bm. Requested and peak live bytes are unchanged from
held L1 on each input. This includes the two additional blocks of rows,
reverse row order, whitespace around separators and sorted keys.
To audit [the observations](07-digits/stress.jsonl) run
`python3 "$d/current/stress_report.py" "$d/current/07-digits"`. This
[check](stress_report.py) matches the input digests and output hashes
against the first series and the binaries against the current screen.

The [decimal-mask state comparison](10-dot-mask/differential.txt) also
matches the held reader, including all tape offsets, on the same groups.

The [matched-feature single-stop build](common/07-digits/cg.jsonl)
also reduces mixed Bm by 9.61–9.74% on stock, with 9.59–9.61% lower
Ir. Self misses are still 20,813 vs 17,998. The same arm passed
[181 default Rust tests, 6 replays and 177 additional tests](contracts/0ddd1893.txt)
and [all four Python configurations](contracts/0ddd1893.tar.xz) with 722
passes, three skips and two expected failures each. The extension was
compiled from the exact archived source and the loaded copy matched the
new digest. Run [contracts.sh](../contracts.sh) then
`python3 "$d/test_receipts.py" "$q/contracts-0ddd1893"` for the audit.

## Iteration 11 · Shared container separators

[Code 5f16347c](https://github.com/lmmx/polars-genson/commit/5f16347c)
· [stock](11-separators/cg.jsonl) · [disassembly](11-separators/sites.tsv)
· [direction counts](11-separators/directions.tsv) · [wider index](11-separators/wide-index.jsonl)

The new loop clears the mixed limits in all three pairs, saving
10.39–10.41% Ir and 10.87–11.13% total Bm. PHP Ir improves 2.87%.
All 18 screen pairs match. The residual reader misses are 19,974 vs
17,998 in pair zero. The exponent check from iteration 10 is gone from
the list of costly sites. The maximum nesting check at `0x5244c3`
misses 2,013 of 2,510 visits despite zero taken jumps, falling to zero
misses in the wider diagnostic. The latter reduces total Bm by
18.08–18.24% and exclusive reader misses by 3.05–3.07%. Extend this
variant to the full counter panel. The internal-state differential
passes on [11](11-separators/differential.txt) and
[12](12-boundaries/differential.txt).

Try sharing the start of a container as well as the end transition,
directly from 11, separately from 12. The first-byte range check,
indirect jump and string discriminator account for another 9,746
misses on the first stock run. Check depth and consume the opener
and initial whitespace before dispatching to the object or array
body. Compare the new dispatch on all five slices. Avoid a change
that merely moves misses across functions.

The shared separator implementation matched all 107 [available parity
pairs](11-separators/parity.jsonl) including 15 common fallbacks. The
[decimal-mask allocation screen](10-dot-mask/audit.txt) passed with the
same 168,616 mixed 1T requested bytes as the single-stop and held arms.

## Iteration 13 · Group container opening

[Code aa8d75c9](https://github.com/lmmx/polars-genson/commit/aa8d75c9)
· [16 tests](13-openers/tests.txt)

Return to the numeric classification from iteration 11. Both opening
delimiters now share the limit check, opener consumption and padding
scan. Test the 127-container boundary with alternating lists and objects
and different scalar leaves. A scalar at depth 127 remains valid. A new
container there would be the 128th and must be rejected.

[variants.py](variants.py) checks iterations 11 through 13 each change only the
lexer from their immediate parent, retain the held schema and test files,
and keep the same summary as iteration 10. It checks the complete file
set outside the three journals and verifies the unmodified HOLD and
integration evidence against a9e69b7. Compare with [the core trees and
diff digests](variants.tsv) using
`python3 "$d/current/variants.py" | diff -u "$d/current/variants.tsv" -`.
Pass the selected revision and the final research head instead to check
that selection restores the measured code exactly.

The [same state and offset checks](13-openers/differential.txt) passed
with grouped entry. On [iteration 10's five sensitivity cases](10-dot-mask/stress.tsv),
the narrowest Bm improvement is just 34 of 40,290 misses with sorted
keys. On the same sorted input the single-stop design saves 3,606 of
40,363. Neither input is the pinned shuffled fixture.

Rustfmt 1.12.0 under the pinned compiler [accepts the reader and schema
files](contracts/fmt.txt). A check including the inherited `tests/in_place.rs`
exits 1. Its [11 formatting differences](contracts/fmt-inherited.diff.txt.xz)
are identical to `f82d65e0` across all four refreshed alternatives tested.
The file is unmodified after the held patch. Reproduce by exporting
each revision of the four files into the same directory and using
`rustfmt --edition 2021 --check --config skip_children=true`. Keep the
failure visible and avoid an unrelated formatting sweep.

## Wall tests remain separate

[wall_review.py](wall_review.py) reconstructs each full-lifetime bound
from raw observations, using the unrounded median of calls. It verifies
the flag independently and never pools machines or arms. Minimum and
maximum refer to individual full calls. The other durations are medians.
[Historical values](held-walls.tsv) reproduce all ten wall failures in
44 measured cells with explicit wall thresholds, plus two missing.
This table excludes diagnostic cells without a per-cell wall bound.
Regenerate with the `times` argument and the path of the archived
qualification folder. The `priority` argument on the new results will
list first-pass and follow-up cells without counting a previous loss
as recovered by an unrelated cloud run.

## Which conditional branches still miss?

The additional [jump samples](attribution.tsv) distinguish conditional
instructions that went only one way from those observed going both
ways. Include all recursion contexts at each PC, even those with zero
misses. An invariant direction here describes one particular input
window. It is not a property asserted of the source. The [reference
dumps](references/directions.tsv) have the same window and row limit
as the other jump samples. These are separate from primary qualification.

| Arm | Window Bm | Reader Bm | One-way Bcm | Two-way Bcm | Reader Bim |
|---|---:|---:|---:|---:|---:|
| Current S1 | 40,187 | 17,998 | 76 | 15,156 | 2,766 |
| Held | 53,952 | 33,148 | 10,579 | 19,298 | 3,271 |
| Single-stop | 36,387 | 20,814 | 640 | 17,404 | 2,770 |
| Decimal mask | 39,723 | 23,475 | 6,266 | 14,439 | 2,770 |
| Shared separators | 35,836 | 19,975 | 2,147 | 15,058 | 2,770 |

The 1,977 residual reader misses in iteration 11 decompose into +2,071
at one-way sites, −98 at two-way sites and +4 indirect. The 2,013 depth
misses alone exceed that residual. The single-stop design has more
misses on sites actually taking both paths. In the [reconciliation](attribution.py),
require equal visits and taken counts under both predictors and agreement
of profile summaries with totals. The wider index changes conflicts and
training. Its contribution to the decision score is zero. Neither profile
establishes the behavior of a physical predictor.

[Single-stop lint log](07-digits/lint.txt.xz) includes the inherited
rustfmt diff followed by the separate Clippy run. Clippy succeeds with
a single-pattern match warning in the unchanged upstream rewrite at
`schema.rs:861`, plus manifest warnings. The gated arm is disabled.
Do not rewrite the inherited output conversion in this investigation.

### Iteration 11 confirmation

The shared separator design meets all 12 available instruction
comparisons in the [stock panel](11-separators/panel.tsv), with
9.09% fewer giant instructions and the same refusal. The largest
diagnostic concerns are nested empties (+16.84% Bm), deep escape
(+8.98%) and r70 sitelinks (+14.18%). They are worse than on iteration
7, even though Ir falls more on all three. Keep these in the follow-up
review. The repeated gain on mixed is approximately 11% Bm for a
10.4% reduction in Ir. This is no prediction of end-to-end speed.

| Primary or repeat | Mixed Ir | Mixed Bm | PHP Ir |
|---|---:|---:|---:|
| S1 then reader, primary | 7,991,839 → 7,160,584 | 40,249 → 35,812 | 5,769,815 → 5,604,448 |
| Reader then S1 | 7,992,023 → 7,160,420 | 40,201 → 35,792 | 5,770,137 → 5,604,645 |
| S1 then reader | 7,991,958 → 7,160,885 | 40,265 → 35,843 | 5,769,802 → 5,604,471 |

Columns always show S1 first. See [raw panel](11-separators/panel.jsonl),
[repeats](11-separators/repeats.jsonl), [exclusive costs](11-separators/mixed-self.txt)
and [32 checked profiles](11-separators/profiles.tar.xz). The [readback](11-separators/profile-check.txt)
agrees with every event field.

The [unmodified-manifest check of iteration 10](common/10-dot-mask/cg.jsonl)
confirms the lower margin. Mixed Bm improves 1.22–1.28% with unchanged
feature names, vs 9.61–9.74% for the single-stop reader built the same
way. The alternate index improves 18.24–18.47%, but the stock reader
alone is still 30.44% higher than S1. Reject iteration 10 as the
candidate despite all 18 parity pairs matching.

[Iteration 11's lint run](11-separators/lint.txt.xz) has the same inherited
format differences and Clippy warnings as iteration 7. Export the pinned
workspace packages, manifests, lockfile and vendor directory with
`git archive` into a fresh directory for each revision. Run
`cargo clippy --locked --offline -j1 -p genson-core --lib --tests --message-format=short`
there with the locked dependencies cached. Check the `Checking genson-core`
path in the log against that revision's checkout.

## Iteration 12 · Positive number boundaries

[Code f74dbb59](https://github.com/lmmx/polars-genson/commit/f74dbb59)
· [raw counters](12-boundaries/cg.jsonl) · [sites](12-boundaries/sites.tsv)
· [routes](12-boundaries/check.jsonl) · [differential](12-boundaries/differential.txt)

This is the first refreshed implementation below the reference for
both the full mixed window and the sum of the two exclusive reader contexts.
The three stock pairs save 9.32–9.33% Ir, preserving the 6.49% held
saving with additional headroom. Whole-window Bm falls 20.19–20.24%.
Reader-only misses fall from 17,998 to 16,793, 16,794 and 16,793.
The dominant remaining sites are the leading-byte range branch
(4,569), slot eligibility (3,289), indirect value dispatch (2,764),
comma (2,234) and string discriminator (2,129). All 18 route pairs
agree. PHP Ir falls 1.75% with a diagnostic 5.19% Bm increase.
Wide sparse, 40-key shuffled and required drift save 12.44%, 20.00%
and 36.48% Bm. Advance to the full panel and the separate build.

Both [iteration 12](12-boundaries/lint.txt.xz) and
[iteration 13](13-openers/lint.txt.xz) complete Clippy successfully
with the same inherited diagnostics. Their reader files are clean
under rustfmt. The test-file formatting exception above remains.

**Context clarification for 641906d.** The reader result is the sum over
both contexts. They did not both decline individually. In [stock pair
zero](12-boundaries/cg.jsonl) the outer `value` is 3,344 vs 1,702 Bm and
`value'2` is 13,449 vs 16,296. The outer context contains a slot
eligibility check with 1,603 misses. S1's separate lookup code and
different inlining matter here. Never compare just the better context.
The [alternative index](12-boundaries/wide-index.jsonl) has 18.92–19.10%
lower full-window Bm and 5.19% lower combined reader Bm. In the [jump
dump](12-boundaries/directions.tsv) only 137 conditional misses came
from sites going one way, vs 10,579 for the held reader.

Try one more materially different dispatch based on iteration 12.
Select a key reader once in the open object frame instead of testing
slot eligibility on every key. Preserve the same eligibility policy
and switch that frame to general lookup on a wide miss. Account for
the extra stack word, indirect call and work moved outside the compiled
reader. Require a meaningful whole-window improvement over 12 to
justify this added state. A smaller reader symbol alone cannot win.

### Parity and memory update

Iteration 11 [matches the archived supplemental panel](11-separators/adverse.tsv)
byte for byte, including 30 available checks and eight missing. All 18
[allocation pairs](11-separators/alloc.jsonl) pass their screen. Giant
requests are 88,257,936 → 73,535,137 at 1T and 150,442,041 → 90,782,473
at 4T. Both arms refuse giant churn. The [five diagnostic inputs](11-separators/stress.tsv)
save 9.41–28.94% Bm and 10.35–11.35% Ir, with the same allocation figures
as the held reader. Iteration 12 [agrees on all 107 pairs](12-boundaries/parity.jsonl),
92 accelerated and 15 fallbacks. Recheck with
`python3 "$d/parity.py" "$d/current/12-boundaries" f74dbb59`.

## Iteration 14 · Select the key reader per open object

[Code 54090508](https://github.com/lmmx/polars-genson/commit/54090508)
· [focused tests](14-reader/tests.txt)

This variant changes only the summary from iteration 12. The
[source audit](variants.py) verifies the restoration of 12's lexer in
the same commit. The new frame stores a function pointer. It selects
the home-slot path for eligible objects, calls ordinary lookup otherwise
and updates on the first miss after the table becomes too wide. Test
this against both the held reader and the simpler iteration 12.

[receipts.py](receipts.py) verifies the nine archived logs per contract
run, including the exact source directory in each compilation, the replay
and churn test names, the loaded extension path and all four Python
outcomes. It checks digests are distinct across tested subjects. Run
`python3 "$d/current/receipts.py"` after collecting the archives.

### Iteration 12 on the complete counter panel

[All 12 available inputs](12-boundaries/panel.tsv) save instructions.
The tightest margin is PHP at 1.75%. Giant churn falls from 1,283,365,728
to 1,172,616,080 Ir (−8.63%) and bails out. Only PHP has higher Bm
(+5.16%). Nested empties, deep escapes and r70 sitelinks improve on both
metrics. The shuffled G1 slice is missing. The two claims counters
are diagnostic. See the [raw panel](12-boundaries/panel.jsonl),
[repeats](12-boundaries/repeats.jsonl), [32 stock profiles](12-boundaries/profiles.tar.xz)
and [independent cross-check](12-boundaries/profile-check.txt).

| Order | S1 Ir | 12 Ir | S1 Bm | 12 Bm | Bm change |
|---|---:|---:|---:|---:|---:|
| S1 first, primary | 7,991,957 | 7,246,978 | 40,220 | 32,157 | −20.05% |
| 12 first | 7,992,052 | 7,246,584 | 40,265 | 32,077 | −20.34% |
| S1 first | 7,991,943 | 7,246,529 | 40,261 | 32,099 | −20.27% |

On the [primary](12-boundaries/mixed-self.txt) 1,205 of the 8,063
fewer misses relative to S1 are in the two reader symbols. The remaining
6,858 fewer misses are outside them. In particular the same libc offset
accounts for 9,565 vs 2,992 misses. Compare separately against the
**held** reader. In the [jump runs](attribution.tsv), 16,355 of 21,841
fewer misses are in the reader. One-way conditional misses fell from
10,579 to 137, varying ones from 19,298 to 13,886 and indirect misses
from 3,271 to 2,770. On the wider index the improvement against held
is 5,145 in the reader, including 5,148 fewer varying-direction misses.
This accounts for both site conflicts and substantial changes on
branches observed going both ways. Context and inline decisions still
differ between the executables.

Check sensitivity to longer streams in a separate [diagnostic](whole.py).
Use the entire 5,000-row mixed input, the 10,000-row PHP input and the
4,000-row shuffled-40 input. Rotate the order of the three executables
and retain the full instruction profiles. No thresholds or substitutions.
Run from the repository root with the same pinned inputs and stock
simulator. Omit the scratch argument to verify already saved receipts.

```sh
python3 "$d/current/whole.py" "$d/current/12-boundaries/whole" f74dbb59 "$q"
```

### Iteration 13 decision

Reject grouped openers. The [three stock pairs](13-openers/cg.jsonl)
improve mixed Ir by 10.15–10.16% and Bm by 13.72–13.82%,
but the compiled reader alone remains 7.54–7.55% above S1.
[All 18 route and hash pairs](13-openers/check.jsonl) agree.
PHP Bm improves by 12.06%, with only a 0.83% Ir margin. Of 2,032
one-way conditional misses on the [jump replay](13-openers/directions.tsv),
1,922 are on a four-byte availability check at
[`0x524383`](13-openers/sites.tsv) that never branches in 1,926 visits.
The [wider index](13-openers/wide-index.jsonl) removes this conflict
and reduces mixed reader misses to 17,441 vs 17,997. Both the window
and the compiled reader still cost more Bm than iteration 12 in this
diagnostic. Carry forward the simpler container entry.

[Iteration 14's side-by-side tests](14-reader/differential.txt) agree on
the same 29,952 numbers and 288 multirow groups, including 144 rejected
groups. Its [Clippy and formatting logs](14-reader/lint.txt.xz) have the
same inherited diagnostics. These tests do not cover dispatch cost.

### Whole-input sensitivity and further dispatch question

[Full profiles](12-boundaries/whole) · [checked totals](12-boundaries/whole.tsv)
· [instruction sites](12-boundaries/whole-sites.tsv)

| Full input | S1 Bm | Held Bm | 12 Bm | 12 Ir vs S1 | 12 reader Bm vs S1 |
|---|---:|---:|---:|---:|---:|
| Mixed | 323,143 | 464,459 | 244,074 | −9.77% | −7.30% |
| PHP | 509,176 | 509,364 | 534,430 | −2.28% | +5.27% |
| Shuffled-40 | 318,687 | 514,395 | 212,658 | −10.38% | +0.09% |

All nine records match their full row counts, byte lengths, hashes and
routes. The mixed gain extends past the 500-row prefix. Shuffled-40 Bm
falls 33.27% mainly outside the reader. PHP Bm increases 4.96%, and 12
executes 449,937 more instructions there than held L1. This cost matters
despite clearing the original PHP Ir threshold. The [whole-input site
resolver](whole_sites.py) uses the same symbol boundary and executable
checks as the original screen. Pass the scratch directory and the folder
containing the full profiles.

For PHP, 114,994 misses in 250,000 visits occur at the comma test
`0x524fbb`. Of those, 114,992 are in the recursive context. The two-key
objects exercise a comma followed by an end delimiter. The [wider-index
500-row run](12-boundaries/wide-index.jsonl) is 17.17% higher on PHP Bm
than its own S1. Investigate a distinct first-member exit so the first
separator and the continuation loop use different control flow. Retain
the original sink call order and the required value after every comma.
Price the entire window, including calls outlined by the compiler, on
the existing mixed and PHP controls. A change must preserve the mixed
instruction and miss gains and warrant any added complexity.

The supplemental search of public GitHub gists found no relevant file
name in the 300 most recent entries inspected. Three Wikidata samples
were last edited in 2025. No entry there was updated during the original
December 2026 experiment. This search cannot exclude private or unlisted
artifacts. The original input remains unverified.

### Missing shuffle identification

[fixture.py](search/fixture.py) checks twelve counts and four prediction
rates from [the original structural census](https://github.com/lmmx/polars-genson/blob/c033a83072bc3988013b69c4d5ecc243172501ac/research/exact_ir/data/structural_census.json).
It walks keys in encounter order, including nested keys at their original
positions. For object-only rows it keeps the previous global key by
position, the first-seen slots by path, the most recent predicted next
key by ordered prefix and the first key of previously visited objects.
Numbers are compared to the recorded census precision. This is a
rejection test. It cannot recover or authenticate the bytes.

[Two calibration inputs](search/controls.txt) match all 16 fields.
Reversing either input preserves its size and key sets but fails the slot
prediction check. In the [negative control](search/shuffled-40.txt), the
second-panel input has 40 root properties vs 24 and the slot predictor
hits 2.54375% vs 42.53225%. For any proposed copy still require the source,
file digest, all original hashes and full checks.

```sh
python3 "$d/current/search/fixture.py" --controls "$q/extra"
python3 "$d/current/search/fixture.py" "$q/inputs/adv_shuffled_key_order.ndjson"
```

### Iteration 12 memory and routing

All 18 [allocation checks](12-boundaries/alloc.jsonl) pass. Mixed 1T
requests 168,616 vs 177,028 bytes. For giant the counts are 455,158
allocations and 73,535,137 bytes vs 486,439 and 88,257,936 at 1T.
At 4T the requests total 90,782,473 vs 150,442,041 bytes. Both routes
fall back with equal peaks of 52,940,903 and 61,561,183 in their
respective pairs. [Adverse checks](12-boundaries/adverse.tsv) are
byte-identical to HOLD for [this build](12-boundaries/parity-binaries.sha256)
with eight absences retained. [Five perturbations](12-boundaries/stress.tsv)
save 9.26–10.22% Ir and 18.78–31.29% Bm. Calls, requested bytes and
live bytes agree exactly with held L1 on each input.

## Iteration 15 · A separate first member

[Code 0ac6bcad](https://github.com/lmmx/polars-genson/commit/0ac6bcad)
· [focused tests](15-first/tests.txt) · [state differential](15-first/differential.txt)

This uses iteration 12's original summary again. Only the lexer differs
from 12. Factor out the member read, handle a possible empty object first
and keep the repeated body separate from the first element. Check the
first and subsequent separator paths, including escaped keys in each
position, malformed tails, and length and escape tracking. The [source
check](variants.tsv) covers the two-file restore in the immediate history
and single-file difference from 12.

### Repeatability before the wall replay

The [same-build control](12-boundaries/self.jsonl) ran six independent
processes for each diagnostic. Mixed 1T spans 7,246,632–7,246,885 Ir
and 32,087–32,150 Bm. The [matched S1 control](references/self.tsv)
spans 7,991,799–7,992,421 and 40,171–40,332 respectively. PHP Bm
ranges from 30,951 to 31,016 on 12. All 1T requests are identical
within each binary and case. Giant 4T varies from 90,776,753 to
91,290,769 bytes on [12](12-boundaries/self.tsv) and 150,428,465 to
150,444,113 on S1. Mixed 4T requests vary more in percentage terms,
287,208–299,456 vs 320,912–330,864. These ranges describe separate
processes. Do not pair extremes or replace primary observations.

The [same-manifest held allocation checks](common/00-hold/alloc.jsonl)
also pass. The three stock Bm misses on that build still fail G1.
[Iteration 15's lint log](15-first/lint.txt.xz) shows the same inherited
test formatting and Clippy warnings.

The `controls` mode of [wall_review.py](wall_review.py) recomputes
each smoke diagnostic from all six alternating pairs and its primary,
checks the reference order and all reported fields, and exports the
individual deltas. The [eight preserved controls](held-controls.tsv)
match the original qualification. Mixed 4T had five of six slower by
over 2% alongside a faster primary. The decision rule did not confirm
that flag. The preceding ten failed wall limits remain failed.

### Iteration 14 decision

Reject the frame function pointer. The [stock screen](14-reader/cg.jsonl)
**fails G2 Ir** on PHP, 5,940,320 vs 5,769,713 (+2.96%). Mixed still
saves 9.72–9.73% Ir and 10.89–11.24% Bm overall, but the reader alone
has 8.01% more misses than S1. [All 18 parity pairs](14-reader/check.jsonl)
agree. Keep this guard failure on record.

| Pair zero, stock mixed | Reader Bcm | Reader Bim | Window Bcm | Window Bim |
|---|---:|---:|---:|---:|
| [12 profile](14-reader/pair0-f74dbb59.cg.xz) | 14,023 | 2,770 | 28,418 | 3,699 |
| [14 profile](14-reader/pair0-54090508.cg.xz) | 12,304 | 7,135 | 27,672 | 8,065 |

The new [indirect call](14-reader/sites.tsv) at `0x524e1a` misses
4,367 times in 12,484 calls. The value dispatch jump still contributes
2,764. The 1,719 fewer conditional misses in the reader cannot cover
the indirect cost. See the [exclusive costs](14-reader/lookup.txt)
including the two extra lookup routines. The full windows count all
their work. The two raw profiles agree with the event fields and
reader instruction lists in the respective original screens. Use
`callgrind_annotate --show=Bcm,Bim,Ir --sort=Bcm --inclusive=no --threshold=100 --auto=no`
on the uncompressed files and check the rows for `Reading` and the
lookup functions.

[Alternative predictor](14-reader/wide-index.jsonl) measurements for 14
retain the PHP Ir failure (+2.96%). The [jump breakdown](attribution.tsv)
still shows 7,135 indirect misses inside the mixed reader under both
configurations. Whole mixed Bm with the wider index improves by
17.13–17.20%, short of 12's improvement under the same diagnostic.

A [code review of the leading design](review.md) covers the exact core
tree and both full-index patch digests. Its scope includes the generic
tape and interned sink, the private summary sink, required-key tracking,
the two numeric exits, held guard and lifetime behavior. It is separate
from the independent review of the original handoff.

### Offline checks

Run [check.sh](check.sh) with Bash at the repository root. It uses
Python 3.12 with assertions enabled and does not measure new samples.
Have the current and first research branches plus the two archived
experiment heads in the Git object store. Fetch any missing histories
from `origin` using their full names.

```sh
git fetch origin refs/heads/research/directslot-l1-reader-current \
    refs/heads/research/directslot-l1-reader \
    refs/heads/research/exact-ir-discovery \
    refs/heads/research/perf-swarm-5-cost-model
bash docs/journal/2026-12-29-directslot-reader/current/check.sh
```

This replays the original score against the held raw observations and
requires identical tables. It also compares the port and diff digests,
the earlier wall flags, the eight controls and the historical subset.
For 7, 11 and 12 it checks the 107 available route and hash records,
the supplemental reports and all 96 archived profile totals. It checks
the perturbation results, six-run controls, full-input profiles and
available contract archives directly from the committed observations.

Iteration 13 [passes all allocation comparisons](13-openers/audit.txt)
with the same mixed 1T requests as the held port. Its [sensitivity
results](13-openers/stress.tsv) show 12.34–31.45% lower mixed Bm, with
the strongest result on added spaces. On each of the remaining four
checks the boundary reader has fewer misses. The original decision stands.

An unrestricted GitHub default-branch search for the original shuffled
name, its generator directory and the unique and duplicate adverse file
names returned only this project's published records. At master
`ae35c7a0` the three shuffled hits are the report, forecast and census.
No fixture, seed or generation recipe surfaced.

## How much of the change belongs to the reader?

Use [compare_costs.py](compare_costs.py) to recompute the [partition](compare-costs.tsv)
from the original primary and separate jump profiles. Sum exclusive
costs for every symbol and check that Ir, Bcm and Bim each reconcile
with the whole window. At libc offset `0x162120` sum the incoming call
records independently. They account for all exclusive events at that
target. [Disassembly and relocations](byte-comparisons.txt) identify
`bcmp` at the relevant key comparison sites. The default S1 `key` call
uses a register loaded from that relocation. The offset depends on
the exact libc build. Never add caller-edge costs to the exclusive sum.

| Primary mixed 500 | S1 Ir | 12 Ir | S1 Bm | 12 Bm | Bm delta |
|---|---:|---:|---:|---:|---:|
| Both `value` symbols | 2,253,624 | 2,359,081 | 17,998 | 16,793 | −1,205 |
| libc byte comparisons | 360,528 | 237,916 | 9,565 | 2,992 | −6,573 |
| Remaining code | 5,377,805 | 4,649,981 | 12,657 | 12,372 | −285 |
| All | 7,991,957 | 7,246,978 | 40,220 | 32,157 | −8,063 |

The S1 `member_key` path makes 11,063 calls to that comparison and
accounts for 8,618 misses in it. Iteration 12 uses 9,626 comparisons
from `find_or_slot` and 3,306 from the two reader contexts. Those
produce 216 and 2,530 misses respectively. The S1 reader alone executes
105,457 fewer instructions than 12's reader in this build. Work is
distributed differently across the executables. The full-call saving
is 744,979 instructions.

Most of the byte-comparison advantage already exists on held L1. In
the **separate stock jump sample**, changing from held to 12 saves
16,355 Bm in `value`, 74 in libc at this offset and 5,412 elsewhere.
Exclusive reader Ir falls from 2,469,445 to 2,359,081. These comparisons
describe the change in the actual integrated reader more closely than
a comparison of dissimilar S1 and L1 symbols alone.

[Iteration 11's contract run](contracts/5f16347c.txt) passed 182 default
Rust tests, six replays and 178 additional library tests. The default
and additional runs ignored two and three tests respectively. The four
Python configurations each had 722 passes, three skips and two expected
failures. The [nine raw logs](contracts/5f16347c.tar.xz) identify a fresh
extension build distinct from the earlier reader and verified by digest
at import. The [matched-feature iteration 7 allocation run](common/07-digits/alloc.jsonl)
also passes all 18 memory checks, with the same 168,616 bytes on mixed 1T.

### Iteration 15 decision

Reject the separate first member. [PHP Bm](15-first/cg.jsonl) falls
18.06% but **G2 Ir fails** at 6,166,959 vs 5,769,756 (+6.88%).
Mixed saves just 5.00–5.01% Ir vs the held saving of 6.49%.
The three mixed Bm increases are 0.70%, 0.41% and 0.49%. All three
are inside the original 2% limit. [All 18 parity pairs](15-first/check.jsonl)
agree. The wider predictor [also shows the G2 failure](15-first/wide-index.jsonl)
despite improving mixed Bm by 23.29–23.42%. In the
[stock jump profile](15-first/directions.tsv) the one-way site
`0x52522c` alone misses 5,434 times in 9,974 visits.

LLVM emits a separate [read_member routine](15-first/member.txt).
Together the two `value` contexts cost 21,091 mixed Bm and the two
`read_member` contexts cost another 3,640. The combined 24,731
compares to 16,793 for iteration 12. Reproduce using the exclusive
annotation command above on the [mixed profile](15-first/pr336_mixed_500-0ac6bcad.cg.xz)
and the PHP profiles for [12](15-first/php_empties_500-f74dbb59.cg.xz)
and [15](15-first/php_empties_500-0ac6bcad.cg.xz). Run `nm -SC` on
the matching executables for function sizes.

Keep the original object loop. A further opportunity in 12's full
PHP profile is the word-length check, which misses 19,998 times in
110,000 visits. Try a two-byte test for a single integral digit and a
verified numeric terminator after any sign. Widths, fractional syntax,
malformed prefixes, exponents and truncation must still pass through
the usual grammar when this positive proof fails. Check mixed as well
as PHP against 12, with the same conditions on instructions and misses.

[Matched-feature allocation probes for 10](common/10-dot-mask/alloc.jsonl)
also agree on all 18 routes and pass the memory screen.

## Iteration 16 · A single digit and a terminator

[729f7d78](https://github.com/lmmx/polars-genson/commit/729f7d78)
restores iteration 12 and adds one positive test. If two bytes are
available after an optional sign, check for a digit followed by space,
tab, CR, LF, comma or a closing delimiter. The enclosing grammar still
owns that delimiter. Everything else goes through 12's code. Compare
`git diff f74dbb59 729f7d78 -- genson-core` to see this change alone.
[Source and patch digests](variants.tsv) include all six new designs.

For selection, look for a reduction of the PHP branch cost with the
instruction and mixed branch savings intact, including exclusive reader
misses. Check the second build and stress inputs for sensitivity.
Additional paths should earn their place. Prefer the simpler reader in
the absence of a clear improvement. Select using the untimed evidence
before collecting cloud walls. Keep every original guard.

The [15 focused tests](16-single/tests.txt) pass. [Allocation checks
for iteration 14](14-reader/audit.txt) are complete. They confirm the
same 168,616 bytes on mixed 1T and all required fallbacks. On [five
other inputs](14-reader/stress.tsv), mixed Bm falls 9.51–24.53% from
S1. Every one still costs more misses than 12. The PHP G2 instruction
failure remains.

[State comparison for 16](16-single/differential.txt) matches on all
groups and [Clippy](16-single/lint.txt.xz) completes with the inherited
diagnostics. [Iteration 15's allocations](15-first/audit.txt) pass.
[Sorted keys](15-first/stress.tsv) add a diagnostic 2.87% Bm increase
despite the added-whitespace case saving 18.96%. Retain the G2 failure.

### Identical features for iteration 12

[Stock receipts](common/12-boundaries/cg.jsonl) save 9.32–9.33% mixed Ir
and 19.70–20.02% Bm from the corresponding S1. The two reader contexts
together have 16,790–16,791 misses vs 17,998. [All 18 screen pairs](common/12-boundaries/check.jsonl)
match. [Wider indexing](common/12-boundaries/wide-index.jsonl) yields
17,063–17,066 vs 17,997 reader misses. This confirms the direction
across both builds.

### Confirming the address conflict

The [independent predictor replay](trace/README.md) reproduces every
recorded prediction from more than four million ordered branches across
three binaries. In 8,655 of 8,706 misses at the held whitespace exit,
key comparison last updated that exact predictor entry. Separating only
that key site saves 9,871 Bm on the unchanged held stream. The third
frequent site at the same address index has almost no effect. With full
instruction addresses and separate counters, the boundary reader still
saves 19.37% whole-window Bm and 5.19% reader Bm vs S1. These are
diagnostics only. [All streams](trace/raw) include pre-window training.

[Matched-feature iteration 11](common/11-separators/cg.jsonl) saves
10.40–10.41% mixed Ir and 10.49–10.94% Bm. It leaves 19,974 reader
misses vs S1's 17,998, consistent with the earlier concern.

### Iteration 16 decision

Reject [729f7d78](16-single/cg.jsonl). PHP Ir saves 4.42%, but Bm
rises 14.33%. Mixed Ir saves 9.55% and total Bm saves 7.41–7.53%.
All three mixed reader comparisons rise 19.81–19.82%. The [new
test of the second byte](16-single/sites.tsv) at `0x52442b` misses
2,334 times in 6,553 visits. The [one-way site](16-single/directions.tsv)
at `0x524d7a` costs another 2,005 misses. With [wider indexing](16-single/wide-index.jsonl)
that drops to six in the separate jump profile. The new test still
misses 2,334 times. PHP Bm still rises 12.17% and mixed reader misses
are 8.54–8.56% above S1. [All 18 route pairs](16-single/check.jsonl)
match. Preserve the arm and complete the same allocation and build
controls on it.

### Choice before any cloud timing

Restore **iteration 12** from `f74dbb59971491f47dfc6668eda915b9e574339b`.
The candidate is the core tree at that measured commit. All the rejected
versions remain in the ancestry. Check it with
`python3 "$d/current/variants.py" f74dbb59 HEAD`.
Iteration 11 still has a small advantage in instructions, but leaves an
excess in the mixed reader. Iteration 12 has the strongest total mixed
branch result on the refreshed baseline, including both build paths.
It keeps more instruction savings than the held code. Its PHP branch
cost is a physical risk to measure. Keep the original full panel,
including the missing cells, and report cloud failures independently.
The decision is a research HOLD pending the remaining controls, the
missing G1 input and a clean qualification.

## Candidate contract checks

[Default, replay, expanded and Python results](contracts/f74dbb59.txt)
and [all nine logs](contracts/f74dbb59.tar.xz) are for the restored
candidate. 182 default tests pass (113 library tests, two ignored).
All six replay tests pass. The expanded library suite has 178 passes
and three ignores. The two ignored schema diagnostics and one large
Parquet case retain their upstream annotations. Each combination of
the two Python switches passes 722 tests, with three skipped and two
expected failures. [The receipt checker](receipts.py) matches the
loaded extension digest to this run. All three tested reader extensions
differ by digest. No `record-avro` build was used.

### Parser callbacks

Run `bash "$d/current/callbacks.sh" "$q"` with a fresh output directory.
An [observer](callbacks.rs) implements both sink interfaces. Each value
is represented by its event index. Compare every argument, including
parent and value indices, source offsets, escape flags, short-integer
classification, lengths, success or refusal and returned root index.
Exercise both the default reader and the summary's whitespace and word
flags against the held parser. Default forwarding of `bounded_number`
lets the observer see the equivalent original callback. The actual
summary override is covered by the separate state comparison above.

[All 109,022 rows](12-boundaries/callbacks.txt) match across both
modes. 1,322 were accepted. These include truncations, changes around
numbers and delimiters, duplicate keys, escapes, and arrays, objects and
mixed nesting at depths 125–129. Baseline reads emitted 536,472
callbacks. For each reachable numeric or list-close refusal point
(180,997 and 11,074 respectively), rerun with a sink that stops right
there. All three parsers stopped on exactly that event. The [initial
observer build](12-boundaries/observer-build-error.log.xz) failed to
compile because formatting inserted a comma between two macro items.
The [corrected harness](12-boundaries/callbacks.log.xz) takes identifiers.
There was no production change.

### Remaining screen receipts

All [20 regular binaries](features.tsv) have distinct matching Cargo
outputs. [Every allocation screen](audit.txt) passes, including the
[final single-digit experiment](16-single/audit.txt). That arm saves
6.07–21.83% Bm on the [other five mixed inputs](16-single/stress.tsv).
Its mixed instruction gain does not offset its compiled reader cost.
The [common build of iteration 13](common/13-openers/cg.jsonl) still
costs 19,356 reader Bm against S1's 17,998.

### Independent checks after selection

The [matched-feature allocation probe](common/12-boundaries/alloc.jsonl)
passes the 18 comparisons for 12. Mixed 1T again requests 168,616 vs
177,028 bytes. Giant churn falls back at 1T and 4T. It requests
73,535,137 vs 88,257,936 bytes at 1T and 91,537,269 vs 150,434,393
at 4T. Peak live bytes are equal in each giant pair.

The common builds of [14](common/14-reader/cg.jsonl) and
[15](common/15-first/cg.jsonl) also fail PHP Ir (+2.96% and +6.89%).
Their mixed reader Bm counts are 19,439 and 21,091 vs 17,998 for S1.
The savings in whole-window Bm for 14 vary slightly with the build.
The decisions stand.

### Check the reader in a smaller public caller

A [single direct call](public/read.rs) removes all measurement edits
to the library, including the drop tracker and route flags. Use the
original manifests, one worker and the same config. [Build](public/build.sh)
at one source path in a disposable tree. Add only the calling binary.
[Collect and report](public/observe.py) all reader contexts by exclusive
instruction address. The stock tool runs from startup. Use three
rotated-order 500-row trials on mixed, full mixed and both 500-row
and full PHP. Check the returned schema digest in all 18 processes.
This checks dependence on probe layout and prior predictor training.
There is no lifetime tracker here. Compare the reader symbols alone.
Use the original measured candidate and all original qualification
results even if this sensitivity test finds a problem.

```sh
r=$d/current/public
bash "$r/build.sh" "$q"
python3 "$r/observe.py" "$q/reader-public-raw" "$q" > "$q/reader-public.tsv"
```

### Historical audit scope

The [unchanged integration audit](../../2026-12-29-directslot-integration/audit.py)
checks that the original handoff code is in the ancestry and unmodified.
It correctly rejected an invocation from the refreshed checkout. Run it
at `a9e69b78bf7008d536a093387f55eba14539e6f8` in a separate checkout
with the archived objects available. [Its output](held-audit.txt)
matches the historical panels. This is a readback of receipts. No
ablation was run. The offline checker here verifies the first-series
screen tables and byte identity of the raw directories against
[45fb1405](https://github.com/lmmx/polars-genson/commit/45fb140584fef94a2f340752885ff2906be1f51a).
The [common-feature allocation run for 11](common/11-separators/alloc.jsonl)
also passes all 18 checks.

### Public caller findings

All 18 [stock profiles and digests](public/raw) agree with the
corresponding primary or whole-input schema. The [reader-only results](public/observations.tsv)
include every recursive context, including inlinees.

| Mixed work inside the reader | #336 | Held L1 | Boundaries |
|---|---:|---:|---:|
| 500 rows, instructions | 2,253,624 | 2,469,445 | 2,359,081 |
| 500 rows, Bm range | 18,525–18,526 | 33,121–33,152 | 16,761 |
| 5,000 rows, instructions | 22,672,632 | 24,808,549 | 23,521,602 |
| 5,000 rows, Bm | 185,526 | 331,187 | 167,356 |

All three 500-row reader Ir totals match the corresponding tracked
readers exactly. Bm falls 9.52–9.53% vs S1 and about 49.4% vs held.
The public caller gives another layout and a different starting history.
For PHP 500, self Bm is 25,107 vs 28,098 for S1 and 22,382 for held.
PHP reader Ir is 3,952,927 vs 2,955,288 and 3,930,923 respectively.
These symbol-only observations cannot clear the PHP branch concern.
The primary whole-call result and tracking rules stand.

[Address and size analysis](public/layout.tsv) verifies all nine
binaries against the saved digests and their [disassembly](public/assembly).
Within each revision the relative offsets, conditions and targets of
all direct conditional jumps are identical. Both tracking builds give
the same reader address. Only the public caller moved each code body,
including its low seven address bits. Different feature fingerprints
alone did not give a different reader placement. The boundary reader
occupies 4,152 bytes with 172 conditional jump sites vs 3,718 bytes
and 160 sites on the held reader. Reduced dynamic cost can coexist
with more code. Check instruction-cache pressure on physical hardware.

To regenerate the disassembly, pass a new output directory then the
regular scratch root to [layout.py](public/layout.py). Have the
matched-feature builds in `$q/common-b07d875a`. The offline check runs
the same script without arguments. [Iteration 13 memory](common/13-openers/alloc.jsonl)
passes the matched-feature screen.

### Physical plan and preflight

[The plan](../physical.md) pins the selected tree and the two subjects.
It uses the exact first 12 G1–G4 lifetime and memory comparisons and
four counter windows, including the unavailable input. Tested the Bash
syntax, host record and primary pair extraction here. The latter gives
the exact same primary mixed and PHP records as the full suite. The
historical subset report also reproduces offline. No physical run
occurred. The earlier 107 parity and 12 stock panel records are fixed.
The [six binary digests](qualification/probes.sha256) match the output
of the independent feature check and the supplemental run. All 29
checksums for the inputs passed again before timing.

[Matched allocation results for 14](common/14-reader/alloc.jsonl) and
[15](common/15-first/alloc.jsonl) passed their memory screens and keep
the PHP instruction failures. The [offline screen comparison](screens.py)
also checks all 18 memory pairs between the two #336 heads, requiring
the historical 9,752-byte excess in that 4T diagnostic. Pass
`"$d/current"` to audit only the regular builds. Columns are ratios
against the corresponding comparator, with min/max over all three
mixed pairs. PHP is one pair per build and predictor.

### Final confirmation before cloud walls

[All build and predictor comparisons](screens.tsv) ·
[Regular audit](audit.txt) · [Matched-feature audit](common/audit.txt) ·
[Matched-feature binaries](common/binaries.txt).

Both standard builds cover all nine designs including the held port.
Each uses independent plain and allocation binaries, with a separately
built S1. All 324 allocation pairs in these screens meet their memory
checks. The older-vs-newer S1 diagnostic failure is separate. The
[matched single-digit screen](common/16-single/cg.jsonl) increases
mixed reader Bm by 19.73% and PHP Bm by 9.19%. The rejection stands.
This is the final selection record before collecting cloud lifetimes.

The table gives the **highest** stock L1/S1 ratio among all six mixed
pairs across both builds in each column. Each pair uses its own
comparator. PHP Ir shows the higher of the two single pairs. This
table describes the additional screens. It cannot replace the primary
measurements. No gate is defined on exclusive reader Bm.

| Arm | Mixed Ir | Total Bm | Reader Bm | PHP Ir |
|---|---:|---:|---:|---:|
| [00-hold](00-hold) | 0.9351 | 1.3795 | 1.8696 | 0.9785 |
| [07-digits](07-digits) | 0.9042 | 0.9059 | 1.1566 | 0.9971 |
| [10-dot-mask](10-dot-mask) | 0.9009 | 0.9894 | 1.3045 | 0.9975 |
| [11-separators](11-separators) | 0.8961 | 0.8951 | 1.1101 | 0.9714 |
| [12-boundaries](12-boundaries) | 0.9068 | 0.8030 | 0.9331 | 0.9825 |
| [13-openers](13-openers) | 0.8985 | 0.8628 | 1.0755 | 0.9917 |
| [14-reader](14-reader) | 0.9028 | 0.8911 | 1.0801 | 1.0296 |
| [15-first](15-first) | 0.9501 | 1.0070 | 1.1719 | 1.0689 |
| [16-single](16-single) | 0.9046 | 0.9259 | 1.1982 | 0.9558 |

## Serial cloud replay

**HOLD.** [Score](qualification/score.txt) · [independent readback](qualification/verification.txt)
· [all cells](qualification/cells.tsv) · [counters](qualification/counters.tsv)
· [raw records](qualification/raw.jsonl) · [limits and ranges](qualification/wall-tests.tsv)
· [physical priorities](qualification/priority.tsv).

The [pre-timing selection](https://github.com/lmmx/polars-genson/commit/98c5ff2c9dc151cbeb1481c6691046626770d02a)
and both subject identities were fixed. The [before](qualification/host-before.txt)
and [after](qualification/host-after.txt) records show the same #336 head
before and after the run. The machine is the [four-CPU quota KVM guest](environment.txt),
affinity 0–3. Compilation, tests and simulation had finished. The
[wall and allocation stage](qualification/wall.log) ran serially, followed
by the [eight prespecified controls](qualification/control.log). The six
executable digests were rechecked. No retiming, sample deletion, outlier
filter or change to the harness. The primary parity and counter records
are byte-identical to the untimed runs committed before timing.

| Gate | Workload | T | S1 ms | Candidate ms | Bound ms | Over ms | Rounds over |
|---|---|---:|---:|---:|---:|---:|---:|
| G4 | `wd_r90_claims` | 2 | 16.457 | 22.897 | 17.579 | 5.318 | 1/3 |
| G1 | `pr336_mixed` | 1 | 8.181 | 8.942 | 8.790 | 0.152 | 2/3 |
| G2 | `pr336_php_empties` | 4 | 7.908 | 9.965 | 8.504 | 1.461 | 1/3 |
| G3 | `churn_giant` | 1 | 137.237 | 151.740 | 137.237 | 14.503 | 3/3 |
| blind | `nb_s90_descriptions` | 1 | 22.677 | 29.513 | 24.791 | 4.722 | 3/3 |
| blind | `nb_s90_descriptions` | 4 | 12.238 | 15.710 | 13.517 | 2.193 | 2/3 |
| blind | `nb_wide_shuffled_40` | 2 | 6.158 | 7.109 | 6.950 | 0.158 | 2/3 |

Each reported loss is a primary full-lifetime median through drop
completion, compared against its own S1. Limits use unrounded values.
The [ordered rounds](qualification/rounds.tsv) and [earlier rounds](held-rounds.tsv)
show separate three-call medians per process and the first arm.
“Rounds over” applies the same limit to those medians for diagnosis only.
Never count rounds to decide the primary. Every row above remains a
failure. G1 mixed 4T, G2 1T, G3 4T and the other three G4 cells cleared
their limits in the [first-pass view](qualification/narrow.txt).

The spread is substantial. PHP 4T S1 calls span 3.22–31.97 ms. Its
first candidate process had a 29.33 ms median vs 6.27 ms for S1.
On the two remaining rounds the ordering reversed. On mixed 1T the
candidate exceeded the bound in two of three rounds. In the
[additional six balanced pairs](qualification/paired-controls.tsv)
the median paired changes were −9.79% on mixed 1T and −11.46% on PHP
4T, with only two of six increases above 2% on each. None of the
[eight control flags](qualification/controls.tsv) confirmed by the
original diagnostic rule. The other five current losses have no
prespecified six-pair control. In particular, 1T giant churn and 1T
s90 descriptions exceeded the bound in every round and in both orders.
The data cannot tell us whether those losses will recur on physical
hardware or what caused them.

Do not compare counts of failures as a speed metric. The old and current
panels use different S1 and L1 binaries, with two overlapping failed
cells (r90 2T and giant 1T) and 15 distinct failed cells across the two
runs. The first 12 cases in [the priority list](qualification/priority.tsv)
include G1–G4 and both unavailable shuffle cases. The following nine
are the union of the historical and current second-panel losses. All
34 historical second-panel cells still have to pass in a full replay.
No new blind corpus or physical qualification is claimed.

Reproduce the cloud diagnostics with `python3 "$d/current/wall_review.py"
MODE "$out"` for each of `times`, `rounds`, `priority` and `controls`.
[check.sh](check.sh) recomputes these and compares every primary table.
The current [verification script](../verify.py) explicitly compares
the inventory to the missing-input HOLD. If the original shuffle is
recovered, preserve this archive and verify the added cells in their
own replay using the frozen scorer.

## Review archive

From a clean checkout with the [four Git histories](#offline-checks)
available, set `d=docs/journal/2026-12-29-directslot-reader` and choose
a fresh output directory. Run
`python3 "$d/current/review_archive.py" "$q/export"`.
The [exporter](review_archive.py) assembles all three journals, the
raw records, scripts, [review](review.md), [physical plan](../physical.md),
patch inventory and SHA-256 manifest in `DirectSlot-L1-f74dbb59.zip`.

Choose **one** of the two top-level patches. The full change starts
from `b07d875a` and the reader delta starts from `f82d65e0`. Each
reconstructs the measured core tree. A separate comparison directory
holds 19 patches for the other subjects from both series. These are
independent comparisons against the exact bases in `patches.tsv`.
The exporter applies each patch in a fresh temporary index, checks its
Git tree against the recorded commit and verifies the bytes in the ZIP.
No built executable or missing fixture is included.
