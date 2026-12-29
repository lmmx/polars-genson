# Mixed reader predictor replay

[Raw streams and profiles](raw) · [replay](replay.py) · [results](replay.txt) · [instruction sites](sites.txt)

This is a separate diagnostic. No event or decision from here enters
qualification. Keep the stock profiles from the unmodified tool.

## Was this particular collision real?

Yes, in this simulation. The extra comparison here records every branch
presented to Callgrind's predictor, in order, even outside the window.
The Python replay independently matches each predicted hit or miss,
the four branch counts over the collected window and the exclusive miss
count of **every** instruction in both `Lexer::value` contexts. The
profile totals and the standalone trace agree. Report only in-window
events. A process with slightly different initial training can produce
slightly different counts from the other runs.

On held L1 the always-taken exit from whitespace before the colon
(`0x524d84`) misses 8,706 times. In **8,655** cases the previous update
to that exact predictor entry came from the never-taken key comparison
(`0x50ef04`). In the opposite direction the colon site last updated
the entry on 1,139 of 1,179 key comparison misses. The common seven-bit
history is `0x08` and the low seven bits of the instruction address are
`0x04`. At the same address index, the 300-byte check (`0x524784`) also
always goes one way. Its six misses have other histories.

Give just the key-comparison site a private set of 128 counters. Each
branch still updates the global history. The same stream now misses
44,090 times, down 9,871 from 53,961. Separating just the colon check
saves 9,867. These overlap and **must not be added**. Separating just
the length test **adds two**. The key split explains about 73% of
the gap of 13,602 vs current S1 in this sample. It leaves a substantial
excess. A source change also changes the instructions and branch stream.

| Trace | Stock Bm | Stock reader Bm | Full PC Bm | Full PC reader Bm |
|---|---:|---:|---:|---:|
| #336 `b07d875a` | 40,359 | 18,000 | 39,232 | 17,997 |
| Held `f82d65e0` | 53,961 | 33,120 | 40,042 | 22,207 |
| Boundaries `f74dbb59` | 32,107 | 16,792 | 31,632 | 17,063 |

Full PC keeps separate counters for every conditional branch and
seven-bit history, and tracks the last indirect target for each full
address. The diagnostic with a 17-bit address index agrees within one
miss overall. Boundaries reduces misses even with no address collisions.
The held excess inside the reader is still visible with private entries.
The other code partly offsets it. These models have no standing as
predictors of physical speed.

## Reproduce

From the repository root, set the variables and build the normal probes
in [the main guide](../README.md#running-each-side). Put a fresh copy
of the pinned 3.24.0 source archive in `$q`. Use a disposable build.
Only the trace executable writes binary data to file descriptor 9. Never
use it for ordinary profiling. The existing tree for this test was a copy
of the diagnostic source build with both `cachegrind/cg_branchpred.c` and
`callgrind/main.c` extracted again from the original tarball before adding
the tap and rebuilding Callgrind. The tap records after prediction and
before the collection check. The stock predictor code is unchanged.

```sh
r=$PWD/$d/current/trace
v=$q/trace
mkdir "$v"
(cd "$q"
 echo '71aee202bdef1ae73898ccf7e9c315134fa7db6c246063afc503aef702ec03bd  vgsrc.tar.bz2' | sha256sum -c -
 tar -xjf vgsrc.tar.bz2 -C "$v")
src="$v/valgrind-3.24.0"
python3 "$r/instrument.py" "$src"
(cd "$src" && ./configure --enable-only64bit && make -j2)
bash "$r/run.sh" "$q" "$src/vg-in-place" "$v/results" f82d65e0 b07d875a f74dbb59
python3 "$r/replay.py" "$v/results" 0x108000
```

The reader symbol comes from `nm -CS`. The recorded probes are PIEs.
Their load bias is 0x108000 here. Identify it by matching instruction
positions and visit counts to the trace, then check the full per-address
miss map. Compare the three sites with `objdump -d --no-show-raw-insn`
from symbol boundaries on the recorded held binary. A different probe
digest or layout requires reviewing the addresses and supplying the new
screen, symbol and bias. To verify the existing records offline just
run `python3 "$r/replay.py"`.

The stream is little-endian u64. Bits 63 through 60 flag collection,
misprediction, indirect branch and conditional direction, respectively.
The low 60 bits give the dynamic instruction address. An indirect event
has one more u64 for the target. The diagnostic stores addresses of
executed branches in a local benchmark process. It records no row bytes.
