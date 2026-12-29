# Reader review for 73c8f0f0

**Self-review of the new diff.** The [earlier independent review](../2026-12-29-directslot-qualification/review.md)
covers the inherited L1 handoff only. No external approval is claimed.

The measured commit is [73c8f0f063fa00882f21f0a3101da4d608ceef17](https://github.com/lmmx/polars-genson/commit/73c8f0f063fa00882f21f0a3101da4d608ceef17).
The branch returns to the same core tree in [11aa0b9](https://github.com/lmmx/polars-genson/commit/11aa0b9)
after preserving the rejected eighth experiment. Compare [against HOLD](https://github.com/lmmx/polars-genson/compare/a9e69b7...11aa0b9)
or [against current S1](https://github.com/lmmx/polars-genson/compare/43610e93...11aa0b9).
Limit each diff to `genson-core` to exclude the journal. The intake switches,
DAG output, merging, deferred drops, count-returning API, typed decoder and Avro
code are unchanged from HOLD. No dependency, unsafe code or build flag was added.

| Identity | Digest |
|---|---|
| Core Git tree | `2c5e8509d98dedd2bbdf3b27c18b049c2ec630d8` |
| Full-index binary core diff SHA-256 from HOLD | `4ab593a558a69a0b5cd87c2433ec65a4226d318b819fd6ecdf185452521d89ca` |
| Full-index binary core diff SHA-256 from S1 | `3226c7f2168a26bf6954687c9ed4163b0a3c1135684e2bcd0ea24b9a81bd5053` |

## Findings

* **Probe termination.** [The initial selection](https://github.com/lmmx/polars-genson/blob/73c8f0f0/genson-core/src/genson_rs/summary.rs#L157-L188)
  skips exactly one occupied slot with the wrong tag. On an empty slot the
  unchanged loop returns the original insertion location. A matching tag still
  checks length and every byte. The mask still wraps and the unchanged load
  factor leaves free space. The new test forces matching and nonmatching tags at
  the last index, including zero, and checks the next vacancy. No new slot,
  key copy or persistent state. On 32-bit targets the upper tag bits of the
  existing Fx hash may be zero, reducing the opportunity to skip.
* **Grammar and bounds.** The [whitespace lookup](https://github.com/lmmx/polars-genson/blob/73c8f0f0/genson-core/src/tape.rs#L185-L212)
  is constructed from the exact same four-byte predicate as the other sinks.
  The byte index is always in range. The
  [digit prefix](https://github.com/lmmx/polars-genson/blob/73c8f0f0/genson-core/src/tape.rs#L163-L172)
  uses a checked eight-byte chunk and explicit little-endian order. After XOR,
  a digit is in 0–9 and cannot carry when adding 118. The first non-digit
  either has its high bit set or gains it after addition. Subsequent carries
  cannot alter its position. A zero stop mask yields eight. The loop consumes
  any remaining digits, so the 18-digit cutoff still counts the entire whole
  part. Leading zero keeps its original separate grammar. Truncation falls
  back to the original byte loop. No padding or out-of-bounds read.
* **Number type and refusal.** [The lexer](https://github.com/lmmx/polars-genson/blob/73c8f0f0/genson-core/src/tape.rs#L328-L383)
  validates required digits after dot and exponent before dispatch. Long
  tokens and exponents still go through serde_json and the ordinary sink.
  Only validated, non-exponential fractions at most 300 bytes use the new
  callback. Their magnitude is below 10^300 even before rounding, safely
  below the strict 10^308 magnitude check. Negative zero with a point is a
  float. Integer overflow, signed limits, very long fractions and exponents
  still follow the prior rules. The default callback forwards
  `number(start, end, false)`. Only [the summary](https://github.com/lmmx/polars-genson/blob/73c8f0f0/genson-core/src/genson_rs/summary.rs#L845-L893)
  skips the redundant conversion. Both numeric callbacks reject when bailed
  and otherwise share scalar insertion and promotion. The first 4,096-node
  guard, string-only suppression, final rejection and ordered merge remain
  intact.
* **Attribution.** Exclusive costs include inlinees and compiler decisions.
  The S1 reader calls a separate member lookup. Its self cost alone cannot
  be compared as if the two symbols contain identical work. The decision
  unit is the entire frozen inference window. The raw first-pair self counts
  remain above S1 even with a lower whole-window Bm. The alternate predictor
  and changed inputs are diagnostics only. Simulated branch misses do not
  establish hardware behavior.

## Remaining risks

A small compiler change can move sites into different predictor entries.
The PHP Ir margin is small. Nested empties has a simulated miss increase.
The second-panel shuffled case cannot establish original shuffled behavior.
The counter harness uses a reconstructed 20-row c0 slice
in screening and qualification workflows. Its parent chunk is verified but
the old standalone slice has no independent digest. Require the complete
gates before any integration decision.
