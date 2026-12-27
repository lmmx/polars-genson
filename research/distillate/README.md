# Stage 1: Execution Distillates, VM Hardware Probe & Fidelity Validation

CFAR-style execution distillates for unmodified `genson-core 1.4.1` (`7b97888a734f96d6ccd568a9b6c2d59821e59be3`), mirroring `lmmx/mibz2`'s `research/distillate/` discipline. All instrumentation is injected exclusively into a throwaway detached worktree (`/tmp/genson-cfar-wt`) via [`recorder/patch.py`](recorder/patch.py); shipped `genson-core/src/` and the frozen v1 baseline (`d7b082e`) remain untouched.

## 1. VM Hardware Probe (`results/probe-vm.{tsv,json}`)

Measured independently of `genson-core` via [`src/probe.rs`](src/probe.rs) (`distillate probe`):

- **CPU & topology (`lscpu -e`)**: Intel Xeon @ 2.30 GHz nominal (Haswell KVM guest, AVX2). Reports 4 logical vCPUs with unique `CORE` IDs, **yet CPUs 0+1 share `L1d:L1i:L2` instance 0 and CPUs 2+3 share instance 1** (2 SMT pairs); all 4 share `L3` instance 0.
- **Cache geometry (`/sys/devices/system/cpu/cpu0/cache/`)**: 32 KiB 8-way L1d, 256 KiB 8-way L2, 45 MiB 20-way shared inclusive L3 (64-byte lines).
- **Effective clock**: **2.222 GHz** (serial 16x-unrolled `add` latency chain).
- **Random 4 KiB-page pointer-chase curve (@ 2.222 GHz)**:
  - L1d (`4–32 KiB`): `1.92–1.95 ns` (**4.26–4.35 cycles**)
  - L2 (`64–128 KiB`): `5.39–5.60 ns` (**11.96–12.44 cycles**); jumps to `9.41–9.61 ns` at 4T due to shared L1d/L2 SMT contention
  - DTLB edge (`256 KiB`): `9.74 ns` (**21.64 cycles**)
  - L3 (`512 KiB`, unloaded): `16.69 ns` (**37.07 cycles**)
  - `>1 MiB` (KVM EPT / STLB walk): `1 MiB` `44.3 ns` (98 cyc), `4 MiB` `146.2 ns` (325 cyc), `16–64 MiB` `116–172.5 ns` (258–383 cyc) at 1T, climbing to `231–258 ns` at 2T and `247–320 ns` at 4T
- **Rayon dispatch + barrier (`S=0MB`)**: **`15.6–16.5 µs`** across 1/2/4 threads and `B=1..64`. Streaming `S=16MB` stays flat across 1/2/4T (`~0.84–1.18 ms`).
- **THP & `mimalloc` purge**: `/sys/kernel/mm/transparent_hugepage/enabled` is `[madvise]`. Cold-touching 64 MiB under `MiMalloc` triggers 32 `minflt` (2 MiB huge pages, `434.6 µs/fault`), with `drop` at `118.2 ns/MB`. In `distillate purge-probe 64 4 6`, warm median wall was `3.4 ms` (`sys=0.000s`) with `MIMALLOC_PURGE_DELAY=-1` vs `8.0 ms` unset or `=0`.

`Machine::genson_vm()` in [`research/projectors/src/cache.rs`](../projectors/src/cache.rs) is calibrated from these measured figures (`ghz=2.222`, `L1=4.3`, `L2=12.0`, `L3=37.1`, `DRAM=172.5*2.222`).

## 2. Trace Fidelity & Recorder Overhead (`results/fidelity_validation.{tsv,json}`)

Each anchor compares unmodified `7b97888` `cost_bench` (`--D1=32768,8,64 --LL=262144,4,64 --toggle-collect=*on_the_pool*`) against streaming Valgrind Lackey -> `dstl 1` (live PIE addresses via `--emit-marks` / `DSTL_MARKS`, preserving inter-stage instructions in `glue`) projected with `projectors cache --machine cg --virtual`. Native 4T overhead runs on the full workloads (`10,000` Wikidata `c0.parquet` rows; `100,000` `syn_narrow` rows) without `--hash`.

| Anchor (trace / full rows) | `exact_hash` | `live_marks` | CG `Ir` | Lackey `I` | `I` Err | CG `D1m` | Proj `D1m` | CG `DLm` | Proj `DLm` | Base 4T | Drv 4T | `sched 1` 4T | `sched` vs `drv` | `alloc 1` 4T (sep bin) |
|---|---|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| `c0_claims_pipe` (3 / 10k) | `True` | `True` | 68,182,148 | 68,213,171 | **+0.05%** | 701,730 | 691,458 | 528,377 | 520,775 | 1386.4 ms | 1161.5 ms | 1053.9 ms | -9.26% | 1268.1 ms (-8.5%) |
| `c0_claims_infer` (3 / 10k) | `True` | `True` | 148,057,544 | 148,052,271 | **-0.00%** | 1,173,887 | 1,168,680 | 794,338 | 789,858 | 838.7 ms | 790.9 ms | 814.6 ms | +2.99% | 1147.2 ms (+36.8%) |
| `c0_sitelinks_infer` (20 / 10k) | `True` | `True` | 167,037,562 | 166,994,454 | **-0.03%** | 1,546,304 | 1,546,506 | 1,158,012 | 1,146,544 | 817.6 ms | 791.9 ms | 792.3 ms | +0.04% | 5821.6 ms (+612.1%) |
| `syn_narrow_infer` (200 / 100k) | `True` | `True` | 1,335,115 | 1,336,954 | **+0.14%** | 3,967 | 4,078 | 3,262 | 3,531 | 19.4 ms | 18.3 ms | 20.5 ms | +11.92% | 23.2 ms (+19.9%) |

Key observations:
- **Exactness**: All 4 anchors match `schema_hash` (infer) or `rows`/`bytes` + identical 4T chunk-wise `arrow_hash` (`0e0ac09555286941` across bare `drv`, `sched`, and `alloc`; 1T differs only because 1T splits into 4 Rayon chunks vs 16 at 4T).
- **Trace fidelity**: Instruction error is **`-0.03%` to `+0.14%`** across all 4 anchors; D1 and LL miss errors are **`-1.46%` to `+0.01%`** on the 3 Wikidata anchors (`+2.80%`/`+8.25%` on the 3.3k-miss `syn_narrow` slice).
- **Overhead & isolation**: `sched 1` (lock-free `EPOCH`/`START_NS` timer) adds `0.04%–2.99%` on ~800 ms Wikidata `infer` workloads (`-9.26%` on `pipe` reflects ±15% KVM wall jitter, `+2.18 ms` on sub-20 ms `syn_narrow`). Isolating `alloc-stats` (`Counting` global allocator) into its own binary is essential: `c0_sitelinks_infer` hits `29,671,472` allocations in serial `merge`, inflating `alloc-stats` wall time by `+612.1%`!

## 3. Initial Stage Findings (`results/parallel_alloc.*.4t.txt` & `kernel_c0_claims.*.txt`)

- **`c0_sitelinks_infer` (10k rows, 4T)**: serial `merge` accounts for **`704.7 ms` of `768.0 ms` (91.8%)** and performs **`29,671,472` allocations (`3,861.55 MiB` churn)** for only `55.46 MiB` peak live memory.
- **`c0_claims_infer` (10k rows, 4T)**: `rows` 4T `575.4 ms` (imbalance `1.129`, `3.03M` allocs) vs serial `merge` `76.0 ms` + `rewrite` `83.3 ms` + `write_schema` `40.1 ms` (`200.1 ms` serial total, `433.24 MiB` total alloc, `512.96 MiB` peak live).
- **`c0_claims_pipe` (10k rows, 4T)**: `decode` 4T `729.4 ms` (imbalance `1.033`, `1.05 GiB`), `parquet_read` 4T `125.3 ms` (`1.38 GiB`), serial `extract` `52.0 ms` (`358.9 MiB`), `conform` 4T `18.1 ms` (`257.0 MiB`), `drop` `4.5 ms` (`3,049.08 MiB` total alloc, `1,499.15 MiB` peak live — 8.5× raw JSON size).
- **Dep-annotated kernel trace (`recorder/kernel_trace.rs`, 20 `c0` claims rows, 2.69M records, 414.1k tokens)**:
  - `footprint`: `input_json` `4,286.8 KiB`, `tok_tape` `1,239.8 KiB`, `arrow_values` `1,684.1 KiB`, `arrow_offsets` `681.8 KiB`, `plan_nodes` `16.0 KiB`, `slot_table` `8.1 KiB`. `decode_walk` `p90_reuse` is `20,485` lines (`~1.3 MiB`).
  - `latency --machine genson-vm`: non-zero dependency spans (`lex` 2 loads, `decode_walk` 4 loads, `arrow_append` 2 loads), mean `3.38` L1 misses in flight, estimated `7,803.6 µs`.

## 4. Reproducible Commands

```bash
# 1. Build projectors & distillate
CARGO_TARGET_DIR=/tmp/genson-cfar-target-proj cargo test --manifest-path research/projectors/Cargo.toml
CARGO_TARGET_DIR=/tmp/genson-cfar-target-proj cargo build --release --manifest-path research/projectors/Cargo.toml
CARGO_TARGET_DIR=/tmp/genson-cfar-target-dist cargo build --release --manifest-path research/distillate/Cargo.toml

# 2. Patch throwaway detached worktree at 7b97888 & build separate timing + alloc-stats binaries
python3 research/distillate/recorder/patch.py
CARGO_TARGET_DIR=/tmp/genson-cfar-target-wt cargo build --release --manifest-path /tmp/genson-cfar-wt/genson-core/Cargo.toml --example distill_driver --features avro,parquet
CARGO_TARGET_DIR=/tmp/genson-cfar-target-wt-alloc cargo build --release --manifest-path /tmp/genson-cfar-wt/genson-core/Cargo.toml --example distill_driver --features avro,parquet,alloc-stats

# 3. VM hardware probe + mimalloc purge probe
/tmp/genson-cfar-target-dist/release/distillate probe research/distillate/results/probe-vm.tsv research/distillate/results/probe-vm.json
MIMALLOC_PURGE_DELAY=-1 /tmp/genson-cfar-target-dist/release/distillate purge-probe 64 4 6

# 4. Dep-annotated hot-kernel distillate
/tmp/genson-cfar-target-wt/release/examples/distill_driver kernel /tmp/perf-swarm-5-data/bench-data/c0.parquet claims --limit 20 --out /tmp/genson-cfar-logs/kernel.c0_claims.dstl
/tmp/genson-cfar-target-proj/release/projectors footprint /tmp/genson-cfar-logs/kernel.c0_claims.dstl
/tmp/genson-cfar-target-proj/release/projectors latency --machine genson-vm /tmp/genson-cfar-logs/kernel.c0_claims.dstl

# 5. Fidelity & overhead validation (run per-anchor to stay well under command timeouts)
python3 research/distillate/validate_fidelity.py --only c0_claims_pipe --reuse-traces
python3 research/distillate/validate_fidelity.py --only c0_claims_infer --reuse-traces
python3 research/distillate/validate_fidelity.py --only c0_sitelinks_infer --reuse-traces
python3 research/distillate/validate_fidelity.py --only syn_narrow_infer --reuse-traces
```

## 5. Known Limits

- Whole-executable Valgrind Lackey `dstl 1` traces record `dep = NONE` (no register/address-flow dependencies), so they drive `footprint`, `cache`, and `compute` projectors, not critical-path `latency` MLP/span.
- `recorder/kernel_trace.rs` supplies modeled true address-flow dependencies (`tok -> str`, `tok -> plan`, `key -> slot -> hash`, `str -> arrow_values`) for `tape_lex -> decode_walk -> arrow_append`; full compiled-loop ILP/hazard analysis belongs to Stage 2's `projectors core` (`llvm-mca-18` + `tools/branch_profile.py`).
- Large raw binary traces (`*.dstl`, `*.sched`, `*.alloc`, `cg.*.out`) live under `/tmp/genson-cfar-logs/` and are never committed to git.
- `alloc-stats` (`Counting`) shares global atomic counters across threads and is therefore kept exclusively in `/tmp/genson-cfar-target-wt-alloc`.
- KVM vCPU topology exposes 2 SMT pairs sharing L1/L2, and host/VM wall timing exhibits ±10–15% run-to-run jitter on 1-second 4T runs; deterministic traces (`Ir`, cache misses, allocation counts) should be preferred over single wall timings for mechanism diagnosis.
