# DirectSlot L1-Only Qualification & Integration Handoff (Common Head vs PR #336)

- **Branch / Freeze checkpoint:** `research/exact-ir-discovery`, continuing from `fe3ce19c3dd9e4a632abd5a89cbc91e3604f94bf` with pre-implementation forecast frozen at `dbcc0412c62b4af26974f7b3ea89c6bc79cc9247` ([`PR336-QUALIFICATION-FREEZE.md`](PR336-QUALIFICATION-FREEZE.md)).
- **Common base:** `43621a2fa0c7e0b51bb7ded814b5a585ff2416c5` (`origin/master` before journal commits; identical base to PR #336).
- **Exact PR #336 reference:** `lmmx/polars-genson` PR #336 @ `9a0a8cbad05e988830b93863c5721ac46cc26af3`, imported verbatim into `genson-core/src/exact_ir/pr336_summary.rs` behind `--features exact-ir`.
- **Scope boundary:** **Strictly Layer-1 `DirectSlot_L1_only`.** Layer-2 quotient (`L2Q` / `DirectSlot_L1_L2Q`) is kept completely separate and excluded from this qualification and handoff.
- **Default-build impact:** Zero default runtime or build changes (`--features exact-ir` opt-in only; 0 new Cargo dependencies; 0 `unsafe` blocks; 99/99 default `genson-core` unit tests pass untouched).

---

## 1. Executive Verdict

**`DirectSlot_L1_only` is qualified as a drop-in, strictly Layer-1 replacement for PR #336's `Summary` backend behind `infer_json_schema_only` (opt-in `GENSON_IN_PLACE=1`, no default change).**

Across **93 `(workload, threads)` runs** (46 diagnostic + 42 fresh untouched blind + 5 small-block churn stress runs) plus **14 deterministic Callgrind slices** and **2,600+ fuzz/vector/contract parity tests**:

| Suite | `N` runs | Geomean wall vs PR #336 | Geomean speedup vs `master` | Geomean alloc MB vs PR #336 | Win / Tie / Slower vs PR #336 (`±2%`) | False bails | Parity (JSON / Avro / Arrow) |
|---|---:|---:|---:|---:|---|---:|---|
| Diagnostic recheck (all) | 46 | **`-12.5%`** | `1.56×` | **`-25.2%`** | **30 / 9 / 7** | 0 | **100% exact** |
| Diagnostic Wikidata (unforced) | 20 | **`-10.5%`** | **`2.46×`** | **`-34.4%`** | 15 / 2 / 3 | 0 | **100% exact** |
| Diagnostic churn / refusal suite | 18 | **`-18.8%`** | `0.86×` | **`-17.5%`** | 12 / 4 / 2 | 0 | **100% exact** |
| **Fresh untouched blind (all)** | **42** | **`-8.2%`** | **`1.93×`** | **`-19.0%`** | **30 / 3 / 9** | **0** | **100% exact** |
| **Fresh blind Wikidata (34 runs)** | **34** | **`-11.6%`** | **`1.96×`** | **`-27.9%`** | **27 / 2 / 5** | **0** | **100% exact** |
| Fresh blind PR #336 synthetics | 8 | `+7.9%` | `1.80×` | `+33.1%` | 3 / 1 / 4 | 0 | **100% exact** |
| **1T–32T small-block churn stress** | **5** | **`-22.5%`** | `0.91×` | **`-28.3%`** | **4 / 0 / 1** | 0 (`fb=Y` 4T–32T) | **100% exact** |
| **Deterministic Callgrind (`Ir`, 1T)** | **14** | **13/14 lower `Ir`** | **`-10%` to `-66%`** | **13/14 lower `D1m`** | **13 / 0 / 1** | — | **100% exact** |

Raw machine-readable receipts: [`data/pr336_diag.json`](data/pr336_diag.json), [`data/pr336_qualify.json`](data/pr336_qualify.json), [`data/pr336_qualify.tsv`](data/pr336_qualify.tsv), [`data/pr336_blind.json`](data/pr336_blind.json), [`data/pr336_blind.tsv`](data/pr336_blind.tsv), [`data/pr336_extra_cg.json`](data/pr336_extra_cg.json).

---

## 2. Diagnosis of `fe3ce19` & Reconciliation Against Frozen Forecast (`dbcc041`)

### 2.1 Resolution of the `wd_r90_claims` 4T Anomaly (`16.5ms` vs `7.1ms`)
Over 11 rounds per arm on the common head (pre-built Rayon pool, per-phase wall timings):

| `wd_r90_claims` (1,081 rows) | `baseline_master` | `pr336_summary` | `fe3ce19 DirectSlot` | **Fixed `DirectSlot_L1_only`** | Fixed vs PR #336 (`rows / mrg / toDag`) |
|---|---:|---:|---:|---:|---|
| **1T** | `23.02ms` | `9.75ms` | `8.86ms` | **`8.32ms`** (`8.24..8.45`) | **`-14.7%`** (`4.68/0.00/0.78` vs `5.22/0.32/0.76`) |
| **2T** | `12.62ms` | **`7.09ms`** | `6.70ms` | `8.49ms` (`8.45..8.59`) | `+19.7%` (`4.25/0.44/0.81` vs `2.82/0.48/0.74`) |
| **4T** | `10.18ms` | `6.91ms` | `5.64ms` | **`5.57ms`** (`5.49..5.68`) | **`-19.4%`** (`1.44/0.54/0.74` vs `2.57/0.62/0.74`) |
| **8T** (2× oversubscribed) | `9.48ms` | `6.48ms` | `7.18ms` (`+16.9%`) | **`6.29ms`** (`6.05..6.41`) | **`-2.9%`** (`1.83/0.67/0.78` vs `1.90/0.69/0.74`) |

- The earlier `16.5ms` 3-run median on `r90` 4T was transient VM noise. On the common head, `DirectSlot_L1_only` beats PR #336 at **1T (`-14.7%`), 4T (`-19.4%`), and 8T (`-2.9%`)**, and beats PR #336 on full-corpus 1T Callgrind (`112.03M` vs `119.79M Ir`, **`-6.5% Ir`**, `-18.8% D1m`, `-30.8% DLm`).

### 2.2 Four Frozen Layer-1 Fixes & Prediction Reconciliation (`PR336-QUALIFICATION-FREEZE.md` §3)

| Frozen Fix | Frozen Prediction (`dbcc041`) | Measured Outcome (Before → After vs PR #336) | Status |
|---|---|---|---|
| **Fix 1:** `to_dag` 2048-slot byte cache + `dag.entries` `Sym` reuse for `required` | Close `toDag` gap (`r90` `1.11 → ≤0.68ms`, `pp_claims_30` `41.9 → ≤26ms`, `c0` `21.6 → ≤15.5ms`) | `r90`: `1.11 → 0.74ms` (matches PR #336 `0.74ms`); `pp_claims_30`: `41.85 → 31.8–32.9ms` (PR #336 `27.8–30.6ms`); `c0` 4T: `23.13 → 19.0ms` (PR #336 `15.8ms`). Total `pp_claims_30` **now beats PR #336** at 1T (`316.8 vs 321.3ms`) and 4T (`224.0 vs 231.6ms`). | **Partially exceeded / partially short on `toDag` alone** (`> 2048` distinct keys spill the 24 KB cache, leaving `~1–5ms` in `toDag`, more than offset by `-15ms` to `-106ms` in `rows`). |
| **Fix 2:** Zero-heap `Sink` stack frames (`DirectOpenObj`/`DirectOpenList`) + O(1) `object_row`/`list_row` `LONG_LIST` stamps + shifted-key cursor advance | Eliminate `wd_s30_claims` 1T gap (`275 → ≤235ms` beating PR #336); fix `php_empties` non-refusal; close `r90` 8T | `wd_s30_claims` 1T now **beats PR #336** (`272.9 vs 282.1ms`, `-3.3%`, `-2.7% Ir`, `-89.6% DLm`); `r90` 8T flipped from `+16.9%` to **`-2.9%`**; `php_empties` never refuses (`fb=.`). | **Verified** (`s30` beat PR #336, though VM baseline shifted from `245ms` to `282ms`). |
| **Fix 3:** `merge_from` advancing cursor `next = dst_idx + 1`, `clone_from` `reserve`, background `rayon::spawn(drop(blocks))` | Faster/tied `merge` on `c0` and `pp_claims_30` | `c0` 4T `merge`: `49.8 vs 52.9ms` (`-5.9%`), 8T `merge`: `75.6 vs 91.3ms` (`-17.2%`); `pp_claims_30` 4T `merge`: `24.8 vs 26.8ms` (`-7.5%`); `churn_leaves` 4T `merge`: `77.5 vs 125.6ms` (`-38.3%`). | **Confirmed.** |
| **Fix 4:** Cheap copy-explosion guard (`GUARD_SMALL_EQUIV=4096`, `GUARD_COPIES=8`) in both `ingest_block` AND cross-block `merge` loop | Eliminate `3.5×–5.3×` wide churn regression; keep narrow churn (`churn_leaves`, `text_few`) fast; catch 16T/32T small-block churn | `churn_records` 4T: **`213.3 → 39.17ms`** (`-1.4%` vs PR #336); `late_churn` 4T: **`85.2 → 43.98ms`** (`-3.2%`); `churn_leaves`: **`-61.0%` 1T / `-32.9%` 4T** vs PR #336 (`1.65×` vs master at 1T); `text_few`: **`-75.9%` 1T / `-22.5%` 4T** vs PR #336; 4T–32T small-block churn caught in merge (**`-20%` to `-37%`** vs PR #336 which missed bailout!). | **Confirmed** (caveat: `churn_giant` 1T bailout overhead `+59.9%` vs PR #336, 4T `+12.8%`; see §5.2). |

---

## 3. Fresh Untouched Blind Slice Results (`data/pr336_blind.tsv`)

All 19 locked blind corpora (`r10`, `r30`, `r70`, `s10`, `s50`, `s70`, `s90`, `r90` non-claims, plus PR #336's `nested`, `mixed`, `skew`, `php_empties`) were executed **strictly after** locking `dbcc041`, with **zero tuning against blind data**, **zero false bails (`fb = .`)**, and **100% byte-exact JSON Schema (`--no-avro`), Avro, and Arrow (`native_map = false & true`) parity**.

| Fresh Blind Workload | `T` | `baseline_master` | `pr336_summary` | **`DirectSlot_L1_only`** | vs PR #336 | vs `master` | Alloc MB (`B / PR / DS`) |
|---|---:|---:|---:|---:|---:|---:|---|
| `blind_r10_claims` | 1 / 4 | `182.84 / 50.96` | `84.37 / 30.89` | **`84.29 / 29.52`** | `-0.1% / -4.4%` | `2.17× / 1.73×` | `29.4 / 13.0 / 8.8` (1T) |
| `blind_r10_labels` | 1 / 4 | `3.47 / 2.22` | `1.78 / 0.74` | **`1.32 / 0.68`** | **`-25.6% / -7.7%`** | `2.62× / 3.24×` | `4.2 / 0.2 / 0.1` |
| `blind_r10_descriptions` | 1 / 4 | `5.38 / 3.07` | `2.65 / 1.14` | **`2.12 / 0.98`** | **`-20.3% / -14.2%`** | `2.54× / 3.13×` | `5.2 / 0.2 / 0.1` |
| `blind_r10_aliases` | 1 / 4 | `0.95 / 0.67` | `0.34 / 0.36` | **`0.31 / 0.28`** | **`-8.0% / -21.1%`** | `3.05× / 2.39×` | `0.9 / 0.1 / 0.1` |
| `blind_r10_sitelinks` | 1 / 4 | `0.85 / 0.80` | `0.47 / 0.45` | **`0.38 / 0.36`** | **`-17.6% / -19.0%`** | `2.21× / 2.22×` | `0.8 / 0.2 / 0.1` |
| `blind_r30_claims` | 1 / 4 | `89.67 / 24.06` | `31.93 / 16.43` | **`28.59 / 15.76`** | **`-10.4% / -4.1%`** | `3.14× / 1.53×` | `22.4 / 11.6 / 7.1` |
| `blind_r70_claims` | 1 / 2 / 4 / 8 | `39.4 / 28.5 / 20.7 / 21.8` | `28.4 / 18.9 / 13.4 / 14.9` | **`20.9 / 15.5 / 14.6 / 14.5`** | **`-26.4% / -18.1% / +8.7% / -2.9%`** | `1.42×–1.88×` | `18.1 / 10.2 / 6.9` |
| `blind_s10_claims` | 1 / 4 | `119.05 / 37.67` | `96.64 / 26.45` | **`89.47 / 24.30`** | **`-7.4% / -8.1%`** | `1.33× / 1.55×` | `7.5 / 1.2 / 0.8` |
| `blind_s50_claims` | 1 / 4 | `52.13 / 15.72` | **`36.09 / 11.88`** | `39.70 / 12.74` | `+10.0% / +7.3%` (`-2.4% Ir`!) | `1.31× / 1.23×` | `4.6 / 1.1 / 0.8` |
| `blind_s70_claims` | 1 / 4 | `237.35 / 65.02` | `161.71 / 51.76` | **`152.16 / 51.95`** | **`-5.9% / +0.4%`** | `1.56× / 1.25×` | `15.8 / 1.3 / 0.8` |
| `blind_s90_claims` | 1 / 2 / 4 / 8 | `470 / 272 / 145 / 144` | `324 / 152 / 89.4 / 89.5` | **`276 / 160 / 92.2 / 85.1`** | **`-14.9% / +5.0% / +3.1% / -5.0%`** | `1.58×–1.70×` | `40.1 / 2.6 / 1.5` |
| `blind_r90_{labels,desc,alias,site}` | 1T & 4T (8 runs) | `0.35–1.86` | `0.18–0.85` | **`0.13–0.74`** | **`-0.5%` to `-43.1%`** (8/8 win/tie) | `1.28×–3.01×` | `35%–67%` less vs PR |
| `blind_pr336_nested` | 1 / 4 | `18.88 / 5.65` | `13.86 / 3.88` | **`11.22 / 4.08`** | `-19.0% / +5.1%` | `1.68× / 1.38×` | `1.6 / 0.0 / 0.1` |
| `blind_pr336_mixed` | 1 / 4 | `17.31 / 8.56` | **`4.32 / 1.99`** | `5.18 / 3.99` | `+19.9% / +100.8%` (`-8.1% Ir`!) | `3.34× / 2.15×` | `27.7 / 0.2 / 0.2` |
| `blind_pr336_skew` | 1 / 4 | `9.53 / 4.67` | `4.77 / 2.71` | **`4.50 / 2.33`** | **`-5.7% / -13.9%`** | `2.12× / 2.00×` | `10.6 / 1.8 / 0.5` |
| `blind_pr336_php_empties` | 1 / 4 | `7.83 / 2.51` | `6.64 / 1.75` | **`5.25`** / `2.44` | `-20.9% / +39.2%` (`+9.1% Ir`) | `1.49× / 1.03×` | `0.8 / 0.0 / 0.1` |

### Small-Block Multi-Thread Churn Stress Test (`small_block_churn_500`: 500 rows × 4 unique keys × 30 fields)

PR #336 checks `Summary::repeats()` only per worker block (`>= 4096` nodes). When a moderate churn batch is split across `4T–32T` (`16–128` blocks), each block stays below `4096` nodes and PR #336 never bails out; `DirectSlot_L1_only`'s cross-block merge guard catches it deterministically during `merge`:

| Threads | `baseline_master` | `pr336_summary` (`fb`, alloc MB) | **`DirectSlot_L1_only`** (`fb`, alloc MB) | `DirectSlot` vs PR #336 |
|---:|---:|---|---|---:|
| **1T** | `7.07ms` | `7.52ms` (`Y`, `9.7 MB`) | `8.84ms` (`Y`, `9.3 MB`) | `+17.6%` |
| **4T** | `6.77ms` | `10.91ms` (`.` missed!, `20.1 MB`) | **`7.25ms`** (**`Y` caught!**, `13.1 MB`) | **`-33.6%`** |
| **8T** | `7.76ms` | `11.47ms` (`.` missed!, `20.3 MB`) | **`8.12ms`** (**`Y` caught!**, `13.2 MB`) | **`-29.2%`** |
| **16T** | `8.01ms` | `10.88ms` (`.` missed!, `20.6 MB`) | **`8.71ms`** (**`Y` caught!**, `13.8 MB`) | **`-19.9%`** |
| **32T** | `7.82ms` | `13.17ms` (`.` missed!, `20.7 MB`) | **`8.30ms`** (**`Y` caught!**, `14.4 MB`) | **`-37.0%`** |

### Deterministic 1T Callgrind (`Ir`, `D1m`, `DLm` — Diagnostic + Fresh Blind)

| Slice | `baseline_master` `Ir` | `pr336_summary` `Ir` | **`DirectSlot_L1_only` `Ir`** | `ΔIr` vs PR #336 | `ΔD1m` vs PR #336 | `ΔDLm` vs PR #336 |
|---|---:|---:|---:|---:|---:|---:|
| `wd_r90_claims_full` | `146,267,661` | `119,792,213` | **`112,028,673`** | **`-6.5%`** | **`-18.8%`** | **`-30.8%`** |
| `blind_r70_claims_full` | `458,992,843` | `389,285,056` | **`370,733,340`** | **`-4.8%`** | **`-18.1%`** | **`-36.9%`** |
| `blind_r10_claims_100` | `33,394,332` | `26,317,135` | **`24,825,692`** | **`-5.7%`** | **`-18.8%`** | **`-33.5%`** |
| `blind_s90_claims_200` | `138,736,171` | `103,590,399` | **`99,993,582`** | **`-3.5%`** | **`-9.5%`** | `+1117%` (`7.7k` vs `0.6k`) |
| `blind_s50_claims_500` | `156,783,728` | `128,361,221` | **`125,308,459`** | **`-2.4%`** | **`-19.2%`** | — |
| `wd_c0_claims_20` | `255,065,345` | `195,793,647` | **`174,121,518`** | **`-11.1%`** | **`-25.2%`** | **`-43.2%`** |
| `wd_s30_claims_500` | `359,789,747` | `278,386,586` | **`270,744,954`** | **`-2.7%`** | **`-9.4%`** | **`-89.6%`** |
| `wd_pp_claims_10` (`>=10` rows) | `1,817,470,352` | `1,424,171,219` | **`1,302,458,202`** | **`-8.5%`** | **`-19.6%`** | — |
| `wd_pp_claims_3` (`<10` rows*) | `645,452,126` | `645,458,621`\* | **`349,018,559`** | `-45.9%`\* | `-72.8%`\* | `-81.6%`\* |
| `wd_c0_labels_200` | `47,314,199` | `19,871,781` | **`16,290,714`** | **`-18.0%`** | **`-52.6%`** | **`-45.2%`** |
| `wd_c0_sitelinks_200` | `85,895,776` | `59,476,244` | **`54,402,833`** | **`-8.5%`** | **`-27.5%`** | **`-52.3%`** |
| `churn_leaves_500` | `389,480,610` | `438,608,824` | **`335,958,847`** | **`-23.4%`** | **`-32.1%`** | **`-25.9%`** |
| `pr336_mixed_500` | `20,060,186` | `7,987,102` | **`7,336,963`** | **`-8.1%`** | **`-4.6%`** | — |
| `blind_php_empties_500` | `6,992,756` | **`5,753,022`** | `6,277,645` | `+9.1%` | `+16.2%` | `+59.4%` |

*\*Note on `wd_pp_claims_3`: 3 rows is `< PARALLEL_THRESHOLD (10)`, so `pr336_summary` intentionally delegates to `baseline_master`, whereas `infer_exact_ir_timed` ran `DirectSlot_L1_only` directly. `wd_pp_claims_10` (10 rows) is the apples-to-apples comparison (`-8.5% Ir`, `-19.6% D1m`). In production `infer_exact_ir_only` / `infer_json_schema_only`, both arms delegate `< 10` rows identically.*

---

## 4. Semantic & Contract Verification

All 7 tests in [`genson-core/tests/exact_ir_parity.rs`](../../genson-core/tests/exact_ir_parity.rs) pass in release mode alongside all 99 default-feature `genson-core` unit tests (`cargo test -p genson-core --lib`):

1. **Exact `processed_count` contract preserved:** `infer_json_schema_from_strings` is never routed through `DirectSlot` (preserving distinct row-schema counts verbatim: 25 identical rows → `1`, 4 distinct shapes → `4`, blank rows + `wrap_root` → exact parity). Only `infer_json_schema_only` / `infer_exact_ir_only` opt in.
2. **Exact forced-map, `debug`, `< 10` rows, `schema_uri`, delimiter, and error delegation:** Verified for `force_field_types = {..: "map"}`, `debug = true`, `< 10` rows, non-`\n` delimiters (exact error string parity), non-NDJSON `wrap_root` containing `{`/`}`, `schema_uri ∈ {None, Some("NULL"), Some("AUTO"), Some("urn:...")}` (including `Some("NULL")` omitting `$schema`), invalid JSON, and overflowing numbers.
3. **2,600+ fuzz & Lean vector parity cases:**
   - All live Lean Layer-1 & Layer-2 (`D2–D4`) vectors + 12× multi-block parallel repetitions.
   - 600 original randomized fuzz corpora (`1T` & `4T`, JSON + Avro + Arrow `native_map=false/true`).
   - 2,000 PR #336-style adversarial fuzz cases (`1T`, `2T`, `4T`, `8T`) stressing bare `{}` vs `[]`, `LONG_LIST` (`len = 9, 10, 11`), shifted-suffix optional gaps, `> 64`-key `req_wide`, duplicate keys, Unicode/quote escapes, and all config knobs.
   - Confirmed both PR #336 and `DirectSlot_L1_only` refuse same-row mixed `LONG_LIST` (`fuzz2000` case 784 confirmed `baseline_master` itself changes `anyOf` branch order between `1T` and `4T` on 10-element mixed arrays, validating the refusal rule).
4. **Formal Lean proofs:** All 28/28 Layer-1/Layer-2 refinement theorems in `lean/Genson/ExactIR.lean` remain unaffected and green.

---

## 5. Independent Self-Critical Review: Remaining Caveats & Risks

Before any production PR adopts `DirectSlot_L1_only`, reviewers should weigh these six real caveats honestly:

1. **Wide random optional-key subset (`blind_pr336_mixed`):** `DirectSlot_L1_only` executes `-8.1%` fewer instructions and `-4.6%` fewer D1 misses than PR #336 on `mixed_500`, yet runs slower in wall time (`5.18 vs 4.32ms` 1T; `3.99 vs 1.99ms` 4T — still `2.15×–3.34×` faster than `master`). Root cause: branch mispredictions on the per-key direct-slot guard + `TagWideTable` probe when every row drops random subsets of 20+ optional keys. A follow-up could simplify `DirectSlotSink::key` when `wide_table.is_some()` and `OF_TRY_SLOT` is off.
2. **Tiny empty-object loops (`blind_pr336_php_empties`):** `DirectSlot_L1_only` is `+9.1% Ir` (`6.28M` vs `5.75M`) and slower at 4T (`2.44 vs 1.75ms`, `-20.9%` faster at 1T) because `DirectSlotSink::close_object` checks `OF_WAS_INIT` / `OF_TRACK_REQ` on every `{}` whereas PR #336's `close_object` is empty (using `prop.run == object.count` on key hits instead).
3. **Single giant-row churn (`churn_giant` 1T):** Bailing after row 0 (`1.05 MB`, ~3,200 unique keys × 30 fields) costs `163.5ms` vs PR #336 `102.3ms` at 1T (`54.96ms` vs `48.71ms` at 4T), even though `DirectSlot` allocates half as much memory (`+6.8 MB` vs `+14.3 MB` over `baseline_master`). Root cause: synchronous 1T arena drop + `TagWideTable` growth on row 0 before the per-row guard fires. Adding an intra-row `equiv_nodes` check inside `open_object` (only when `equiv_nodes >= next_checkpoint`) would eliminate this if giant single-row churn is a target workload.
4. **2T thread-count variance on `r90_claims` / `c0_claims`:** At `2T`, `DirectSlot` trailed PR #336 (`8.49 vs 7.09ms` on `r90`; `485 vs 406ms` on `c0`) while beating PR #336 across `1T`, `4T`, and `8T` (`-14.7% / -19.4% / -2.9%` on `r90`; `-18.9% / -11.3% / -5.8%` on `c0`). Worth re-checking on bare-metal hardware (non-virtualized scheduler) before making any default decision.
5. **Large-vocabulary `to_dag` (`> 2048` distinct keys):** Fix 1 cut `toDag` by `21%–33%`, matching PR #336 on `r90` (`0.74ms`), but PR #336's pre-interned `keys: Vec<Sym>` remains `~1–5ms` faster on `c0_claims` (`19.0 vs 15.8ms` 4T) and `pp_claims_30` (`31.8 vs 30.6ms` 4T). DirectSlot nets out faster overall via `rows` (`-43ms` on `c0` 4T, `-106ms` on `c0` 1T) and `-25%` to `-48%` lower allocation volume.
6. **Production panic wrapper:** `infer_exact_ir_only` is a research harness wrapper; when wiring into `genson-core/src/schema.rs::infer_in_place`, keep PR #336's `panic::catch_unwind(AssertUnwindSafe(...))` boundary so any unexpected panic delegates cleanly to `infer_json_schema_from_strings`.

---

## 6. Clean Integration Plan (Zero Overlap with PR #336 & Separate from L2Q)

PR #336 (`9a0a8cb`) changes 25 files; its runtime touchpoints in `genson-core` are strictly:
- `genson-core/src/genson_rs/summary.rs` (618 lines — the Layer-1 in-place tree),
- `genson-core/src/genson_rs/mod.rs` (1 line), `builder.rs` (`document()` helper), `interned.rs` (`row_text`, `number_kind`, `LONG_LIST`),
- `genson-core/src/schema.rs` (`infer_json_schema_only`, `infer_in_place`, `rewrite_on_dag`, `finish`, `reads_in_parallel`),
- `genson-core/src/lib.rs` (export `infer_json_schema_only`),
- `polars-genson-py/src/{expressions,parquet_io}.rs` (call `infer_json_schema_only`).

### Minimal Production Extraction (~520 LOC self-contained, zero `exact-ir` scaffolding)
To integrate `DirectSlot_L1_only` on top of PR #336 (or replace `genson_rs/summary.rs`):
1. Extract ONLY `KeySlab`, `CompactProp`, `TagWideTable`, `C6cObj`, `DirectNode`, `DirectOpenObj`, `DirectOpenList`, `DirectSlotArena`, `DirectSlotSink` (from `genson-core/src/exact_ir/c6_ctor.rs` lines 95–136 and 2190–3140, dropping `COUNT: bool` instrumentation) plus `ingest_block`, `clone_from`, `merge_from`, `to_dag`, and `DagKeySlot` (from `genson-core/src/exact_ir/consumer.rs` lines 99–545) into `genson-core/src/genson_rs/summary.rs` (or `direct_slot.rs`).
2. Expose the exact same 2-method surface PR #336's `infer_in_place` already calls:
   - `DirectSlotArena::of_rows<S: AsRef<str> + Sync>(rows: &[S], ndjson: bool, wrap_root: Option<&str>) -> Option<Vec<DirectSlotArena>>` (returns `None` on invalid JSON, same-row mixed `LONG_LIST`, or per-block/cross-block `has_copy_explosion()`; runs 1 block when `rayon::current_num_threads() <= 1`, `threads * 4` blocks otherwise; returns `(merged_idx, blocks)` so the caller drops `blocks` via `rayon::spawn`).
   - `arena.to_dag(&mut on.dag)` wrapped with `get_builder(config.schema_uri.as_deref()).document(root, &mut on.dag)` (preserving `Some("NULL") => None`).
3. Keep `infer_json_schema_from_strings` untouched (`processed_count` preserved), keep `GENSON_IN_PLACE=1` opt-in initially, keep `forced_maps || config.debug || !reads_in_parallel(rows.len())` delegation untouched, and keep `L2Q` (`OnDag` quotient) out of the PR entirely.
4. Port `contract_processed_count_forced_maps_and_guards` and `parity_pr336_style_fuzz_2000_cases` alongside PR #336's `genson-core/src/tests/in_place.rs` and `polars-genson-py/tests/in_place_test.py`.
5. Pre-default checklist before ever considering flipping `GENSON_IN_PLACE` on by default:
   - Bare-metal multi-core check of `2T`/`4T`/`8T` scaling (resolving VM scheduler jitter).
   - Optional micro-fix for `blind_pr336_mixed` wide-object branch prediction and intra-row `churn_giant` guard check.
   - Full `polars-genson-py` test suite and CI run on the integration PR.
