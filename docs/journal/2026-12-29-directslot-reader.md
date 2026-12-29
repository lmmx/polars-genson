# DirectSlot L1 reader investigation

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
