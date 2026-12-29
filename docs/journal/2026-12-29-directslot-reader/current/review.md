# Reader review at f74dbb59

**HOLD.** I found no correctness blocker in this change. This is a
self-review. The [independent handoff review](../../2026-12-29-directslot-qualification/review.md)
applied to the old L1 code. It does not sign off on this implementation.
The [seven current wall failures](README.md#serial-cloud-replay) and
[missing shuffle](README.md#missing-shuffle-identification) still
block qualification. See [the physical plan](../physical.md).

## Review boundary

Review [the measured code](https://github.com/lmmx/polars-genson/tree/f74dbb59971491f47dfc6668eda915b9e574339b/genson-core)
with the two comparisons below. The first shows the 277 additions and
30 removals in the two reader files, including tests. The second includes
the held DirectSlot implementation on current #336. Filter by path to
exclude unrelated journal history. The [identity checks](identity.py)
verify the held port against the previously reviewed handoff.
[variants.py](variants.py) also verifies the preserved journal trees.

```sh
git diff --binary --full-index f82d65e0 f74dbb59 -- genson-core
git diff --binary --full-index b07d875a f74dbb59 -- genson-core
```

| [Measured identity](variants.tsv) | Digest |
|---|---|
| Core Git tree | `6fd551a8b140bde798166ef407cd28c2d7397b23` |
| Patch from held port | `cfce50f67a7372ebc485828ebe687aad3c24e2c55f9612c8afa86110c77afdeb` |
| Patch from current #336 | `6852d1c2a50a533031c563dcdcdad159b5eaf3df9a65daa8a0bf7cf2ea413ad6` |

## Findings

**Slot selection and equality.** [The home probe][probe] skips the
first slot exactly when occupied by a different tag. An empty slot
still ends the search at the correct insertion point. A matching tag
still requires equal length and bytes. The table is a power of two,
starts at least half empty and grows at 70% occupancy. The mask wraps
the probe even at the last slot. No persistent capacity, slab ownership,
key order or insert policy changed. [The miss path][miss] still decodes
escaped keys before comparing them, tracks duplicate and out-of-order
hits, and intersects the required set at close. This includes the slots
above 63. The [collision test][tests] forces zero tags, equal tags and
wraparound. On a target with fewer significant hash bits the skip may
be ineffective. Exact equality still determines membership.

**Grammar.** The generic [sink defaults][sink] keep ordinary scanning
for other sinks and forward the numeric callback with the original
integer flag. Only the summary selects word digits and table whitespace.
All sinks share [the separator transition][sep]. Padding is consumed
once after each opener, before each separator and after each comma.
An empty container can finish only on entry. After a comma the next
value or quoted key is mandatory. The matching close is still checked,
as are the colon, depth limit, escapes and end of the row. This matters
for mismatched brackets, dangling commas, repeated delimiters and
trailing junk. The sink still observes each key before the corresponding
value and each completed member before its separator.

**Word reader.** The [short path][word] has an eight-byte checked
`first_chunk` after any optional sign and only after a digit from 1
to 9. Explicit little-endian conversion puts the earliest byte in the
least significant lane. XOR with 0x30 maps exactly the digits to 0–9.
Adding 118 cannot carry out of those lanes. Other bytes either have
the high bit already or gain it in the sum. A dot maps to 30 and
also cannot carry. This proves exact positions up to the first stop
and, only for a dot, to the second. Later carries are immaterial.

A zero mask gives index eight, which the checked lookup rejects before
subtraction. Otherwise the subtraction either leaves the mask unchanged
or clears its least significant stop bit when ANDed with the original.
A fraction must contain a digit. The final stop must name a space, tab,
CR, LF, comma or closing bracket. Numbers at EOF, incomplete chunks,
exponents, leading zero and unverified endings follow the original
scalar grammar. A mismatched close or extra value still fails in the
enclosing reader. No padding, alignment, host endianness or unsafe read
is required.

**Numeric range and fallback.** The [ordinary scan][number] retains
the length and exponent checks. A validated exponent-free fraction no
longer than 300 bytes has magnitude below 10^300, safely inside
[`number_kind`'s][kind] strict 10^308 limit. It always maps to the
float bit. Negative zero with a decimal point remains a float. Short
integers fit in i64. Larger integers still use the old signed rules,
including promotion of positive overflow and refusal of negative
overflow. Exponential and very long tokens still undergo serde_json
validation and the ordinary sink check.

**Bailout and lifetime.** Both [number callbacks][callbacks] test
`bailed` and use the same scalar update. New properties still reach
[the intra-row guard][insert]. It tests at 4,096 equivalent nodes,
keeps the factor of eight, suppresses further growth and rejects even
a strings-only row after the read. [The test][tests] checks the retained
count at refusal for plain integers, decimals, exponents and strings.
[Ordered merging][merge] still consumes blocks and checks the merged
guard. [The entry point][entry] still delegates unsupported input,
forced maps, debug mode and small jobs. Only one worker drops the
summary synchronously. That change is inherited from L1. Counted
inference, the default switch, dependencies, L2Q, Arrow and Avro
implementation are unchanged. The inherited upstream feature
`record-avro` stays disabled.

## Evidence and risks

* [Targeted tests](12-boundaries/tests.txt) include 30,158 grammar cases.
  [Differential checks](12-boundaries/differential.txt) compare token
  offsets and flags, acceptance, failure index and summary state against
  the held port for 29,952 numeric cases and 3,600 grouped rows.
  [The independent oracle](boundary_words.rs) checks 4,194,304 words
  from representative suffix classes with overflow checks enabled.
  The in-tree test also varies each possible byte at the stop.
* [Callback equivalence](12-boundaries/callbacks.txt) covers 109,022
  input rows and 192,071 forced refusals at a numeric token or list
  close, in both reader modes. The guard on the row length before
  [ingestion][merge] keeps every token offset inside the u32 range.
* [Rust and Python receipts](contracts/f74dbb59.txt) cover 182 default
  Rust passes, six replays, 178 expanded library passes, and 722
  passes under each of four Python configurations. Two default and
  three expanded Rust tests were ignored. Python skipped three with
  two expected failures in each configuration. [Raw logs](contracts/f74dbb59.tar.xz)
  include a fresh extension build and the digest of the loaded library.
* [Parity](12-boundaries/parity.jsonl) covers 107 cells and the
  [supplement](12-boundaries/adverse.tsv) covers 30. The shuffled
  fixture remains missing. The historical 20-row c0 slice uses the
  first non-null rows of the checked Parquet chunk. The original
  standalone slice has no separately verified digest.
* [Exclusive costs](12-boundaries/mixed-self.txt) include inlinees.
  The recursive context falls while the outer one rises. A large part
  of the improvement against S1 lies outside both symbols. The
  comparison against held L1 is more useful for isolating the change
  to the reader. The [PHP cost](12-boundaries/whole.tsv) and target
  sensitivity to predictor aliasing warrant physical checks. The
  [ordered trace](trace/README.md) shows the key comparison was the last
  update at the exact predictor entry for 8,655 of 8,706 held whitespace
  misses. The new reader still saves misses in a full-address simulation.
* [Public API comparison](public/observations.tsv) retains the mixed
  benefit with untouched library sources and a different binary layout.
  [The compiled reader](public/layout.tsv) is 434 bytes larger than
  held L1 and 1,453 bytes larger than S1. It executes more instructions
  inside this symbol than S1. Track instruction-cache pressure, along
  with whole-call cost, before drawing a hardware conclusion.
* All measurements use one x86-64 toolchain. The simulation cannot
  establish performance on a physical processor. Existing test-file
  formatting differences and the upstream Clippy warning are retained
  in [the lint receipt](12-boundaries/lint.txt.xz).

[probe]: https://github.com/lmmx/polars-genson/blob/f74dbb59/genson-core/src/genson_rs/summary.rs#L125-L208
[miss]: https://github.com/lmmx/polars-genson/blob/f74dbb59/genson-core/src/genson_rs/summary.rs#L735-L844
[sink]: https://github.com/lmmx/polars-genson/blob/f74dbb59/genson-core/src/tape.rs#L43-L111
[word]: https://github.com/lmmx/polars-genson/blob/f74dbb59/genson-core/src/tape.rs#L170-L223
[sep]: https://github.com/lmmx/polars-genson/blob/f74dbb59/genson-core/src/tape.rs#L297-L368
[number]: https://github.com/lmmx/polars-genson/blob/f74dbb59/genson-core/src/tape.rs#L370-L435
[kind]: https://github.com/lmmx/polars-genson/blob/f74dbb59/genson-core/src/genson_rs/interned.rs#L540-L559
[callbacks]: https://github.com/lmmx/polars-genson/blob/f74dbb59/genson-core/src/genson_rs/summary.rs#L845-L891
[insert]: https://github.com/lmmx/polars-genson/blob/f74dbb59/genson-core/src/genson_rs/summary.rs#L645-L734
[tests]: https://github.com/lmmx/polars-genson/blob/f74dbb59/genson-core/src/genson_rs/summary.rs#L1436-L1530
[merge]: https://github.com/lmmx/polars-genson/blob/f74dbb59/genson-core/src/genson_rs/summary.rs#L1103-L1160
[entry]: https://github.com/lmmx/polars-genson/blob/f74dbb59/genson-core/src/schema.rs#L905-L964
