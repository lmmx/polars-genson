# Full-Lifetime Pre-Build Pricing and Prospective Gates

**Branch:** `research/storage-organisations`
**Base:** `master@ae35c7a083bca502cd70203b94f80daa5fc5581a`
**Calibration sources:**
- `docs/journal/2026-12-28-finalization-direct-compile/primitive_costs.json` (deterministic 1T Callgrind `Ir/op` medians & cold-pipe stage shares on `master`)
- `docs/journal/2026-12-27-stream-decode.md` (`#335` `StreamPlan` decode `Ir` reductions: `-46%` claims, `-18%` labels)
- `docs/journal/2026-12-28-directslot-l1-regression-closure.md` (`DirectSlot` L1 inference-only reference: `-18.5%..-64.0%` infer `Ir` vs `master`)
- `docs/journal/2026-12-28-cfar-v2-2-projector-calibration-and-validation.md` & `research/cfar-v2-4@08aa0f1` (worker/host execution state, HT contention, mimalloc purge cliff at `335 KB`, THP compaction spikes, Rayon tail skew)

---

## 1. Epistemic Separation: Derived Work vs Calibrated Model vs Uncertain Scheduling

Every entry below explicitly separates three tiers so deterministic structural savings are never conflated with VM wall-time noise:

1. **[DERIVED]** — Exact algebraic/structural quantities derived from `STORAGE-EFFECTS.md`: JSON lex passes ($L$), eliminated intermediate structures (`M1..M11`), live-heap delta ($\Delta \text{PeakLive}$), and exit-conditioned fallback formula.
2. **[MODEL]** — Predicted deterministic 1T `Ir` delta (%) on full-lifetime cold pipeline (`infer + rewrite + compile + decode + reconcile + drop_drain`), computed solely from archived `primitive_costs.json` stage shares and `#335` decode ratios (zero wall-time refitting!).
3. **[UNCERTAIN]** — Worker/host execution and scheduling risks on this 2-physical-core / 4-vCPU Intel Xeon KVM guest (HT sibling contention, `mimalloc` purge cliff `> 335 KB`, Linux THP compaction spikes, Rayon `4*P` block tail skew, sub-10 ms pool wakeup floor).

---

## 2. Full-Lifetime Pricing Matrix Across Five Materially Different Organisations

Baseline comparator:
- **`Org 0a` (`base`):** Shipped `master@ae35c7a` (`RowStates -> SchemaBuilder -> Dag -> Value -> Avro Value -> Clone -> NormalisePlan -> ArrowPlan(Tape)`).
- **`Org 0b` (`base+stream+ra`):** Strongest shipped opt-in comparator (`master@ae35c7a` with `GENSON_STREAM_DECODE=1` `#335` + `--features record-avro` `#337`).

Let $s_{\text{inf}}$, $s_{\text{f12}}$, $s_{\text{f37}}$, $s_{\text{dec}}$ denote the baseline `cold_pipe` `Ir` shares of Stage 1 (`rows+merge`), Stage 2 (`F1+F2`), Stage 3 (`F3..F7b`), and Stage 4 (`ArrowPlan` tape decode), with $s_{\text{inf}} + s_{\text{f12}} + s_{\text{f37}} + s_{\text{dec}} = 1$.

### 2.1 Per-Organisation Formulas

| Org | [DERIVED] Lex Passes & Intermediates Deleted | [DERIVED] Peak Live Heap Delta | [MODEL] Predicted Cold-Pipe `Ir` Formula (vs `Org 0a`) | [UNCERTAIN] Worker / Host Effects |
|---|---|---|---|---|
| **Org 0b** (`stream+ra`) | `2×` lex; deletes `M4, M5, M11` (keeps `M1, M2, M3, M6–M10`) | `-5..15%` (no `Value` on simple trees, no tape) | $\Delta \approx -(0.70 s_{\text{f37}} \cdot \mathbb{1}_{\text{ra}}) - (0.35\text{--}0.46 \cdot s_{\text{dec}})$ | Unchanged 16-block Rayon barrier; `StreamPlan` cuts decode alloc churn |
| **Org 1** (`DirectPipeIR`) | `2×` lex; deletes `M4–M10` (zero JSON/Avro `Value`, zero `clone`, zero `NormalisePlan` on admitted schemas) | `-15..40%` on Wall 1 wide schemas; `~0%` on Regime 3 | $\Delta \approx -0.88 s_{\text{f37}}$ (over `Org 0a`), or $-0.88 s_{\text{f37}} - 0.35 s_{\text{dec}}$ when paired with `StreamPlan` | Minimal host risk (runs serially in S3); eliminates `Value` drop/compaction spikes on wide schemas |
| **Org 2** (`SpecInferDecode`) | **Hit:** `1×` lex (plus tiny $K$-row prefix); deletes `M1, M2, M4–M11` on $N-K$ rows.<br>**Abort at $f_{\text{scan}}$:** $(1 + f_{\text{scan}} + 1)\times$ lex! | **Hit:** `-30..65%` (no `RowStates`/`SchemaBuilder`!).<br>**Abort:** brief partial-column live spike before drop | **Hit:** $\Delta \approx -(s_{\text{inf}} + 0.88 s_{\text{f37}} + 0.38 s_{\text{dec}}) + \epsilon_{\text{prefix}}(K/N) + 0.03 s_{\text{dec}}$ (`absent_mask`).<br>**Late abort ($f \to 1$):** $\Delta \approx +0.55 s_{\text{dec}}$ (**STOP / regress!**) | **High regime sensitivity:** atomic early-abort depends on Rayon scheduling order across 4 threads (an aborting row in block 15 can let blocks 0..14 burn CPU before noticing `aborted`!) |
| **Org 3** (`DynColOnePass`) | **Steady / Monotonic Evolve:** `1×` lex; deletes `M1, M2, M4–M11` completely!<br>**Structural fallback on fraction $f_{\text{fb}}$ of blocks:** $(1 + f_{\text{fb}})\times$ lex (NEVER re-runs S1!) | **Steady/Evolve:** `-35..70%` (only Arrow `DynColumn`s + $B$ tiny block schemas live!).<br>**Fallback:** `<= base` (failed block `DynColumn` dropped before re-decode!) | **Steady/Evolve:** $\Delta \approx -(s_{\text{inf}} + 0.88 s_{\text{f37}} + 0.30\text{--}0.42 s_{\text{dec}}) + \epsilon_{\text{schema\_merge}}(B)$<br>**Monotonic late drift:** still `~-50..-70%`!<br>**All-block structural fallback ($f_{\text{fb}}=1$):** $\Delta \approx +0.05..0.15$ vs `Org 0a` (bounded, no S1 re-run!) | Lower cross-thread mimalloc purge pressure than `Org 0a` (no cross-thread `RowStates` drop!); block-local Arrow buffers stay warm in L2/L3; uneven drift across `4*P` blocks can create moderate tail skew |
| **Org 4** (`SharedTape`, **REJECTED CONTROL**) | `1×` lex (`tape::lex`), **ADDS** retained full-corpus `Vec<Tok>` slab across S1→S4; still runs full S1 walk + full S4 tape walk! | **`+12 bytes / token` LIVE SIMULTANEOUSLY** (`+80%..+250%` peak live heap! e.g., `+20..240 MB`!) | $\Delta \approx -0.15 s_{\text{dec}}$ (saves 1 lex pass $\approx 20\%$ of decode, loses ~5% to slab indexing/cache misses) | **Severe negative host effect (CFAR v2.4):** blows past L3 (`10–38 MiB`) and mimalloc `335 KB` purge cliff; triggers THP compaction & DRAM bandwidth saturation at 4T → **PREDICTED STOP / REJECT!** |

---

## 3. Concrete Pre-Build Predictions by Workload Regime (Zero Wall-Time Fit)

Using `primitive_costs.json` stage shares as inputs:

| Regime & Representative Workloads | Baseline Shares (`inf / f12 / f37 / dec`) | Org 1 (`DirectPipeIR` + Stream) Pred `Ir` Δ vs `0a` | Org 2 (`SpecInferDecode`) Pred `Ir` Δ vs `0a` | Org 3 (`DynColOnePass`) Pred `Ir` Δ vs `0a` | Org 4 (`SharedTape`) Pred `Ir` Δ / PeakLive |
|---|---|---|---|---|---|
| **R1: Flat / Narrow Records** (`syn_flat_100k`, `syn_narrow`, `ho_flat_typed`) | `0.40 / 0.00 / 0.00 / 0.60` | `-24% ± 6%` (Stream only) | **`-60% ± 8%`** (hit, 1× lex) | **`-58% ± 8%`** (1× lex, zero-copy) | `-10% ± 5%` / **`+120%` PeakLive (REJECT)** |
| **R2: Homogeneous Maps** (`real_labels`, `ho_forced_map_nested`) | `0.47 / 0.00 / 0.00 / 0.53` | `-18% ± 6%` | **`-58% ± 8%`** (hit, pre-classified Map) | **`-56% ± 8%`** (1× lex direct `DynColumn::Map`) | `-8% ± 5%` / **`+140%` PeakLive (REJECT)** |
| **R3: Wide / Deep Uncollapsed Records** (`syn_wide_500`, `ho_wide_1000`, `real_x1818_l12_def`) | `0.25 / 0.02 / 0.30 / 0.43` | **`-44% ± 8%`** (`-88%` of `f37` + Stream) | **`-65% ± 8%`** (when prefix stable) | **`-64% ± 8%`** (1× lex + `DirectPipeIR`) | `-6% ± 5%` / **`+100%` PeakLive (REJECT)** |
| **R4: Monotonic Late Drift** (`ho_late_field_last`, `ho_late_int_to_float`, `syn_optional_drift`) | `0.40 / 0.00 / 0.00 / 0.60` | `-24% ± 6%` | **`+25%..+40%` (LATE ABORT!)** | **`-55% ± 8%`** (**NO ABORT!** O(1) pad / column cast) | `-10% ± 5%` / **`+120%` PeakLive** |
| **R5: Structural Drift / Adverse** (`adv_struct_to_map_late`, `adv_dup_keys`, `adv_union_late`, `adv_prune_active`) | varies | `-10%..-45%` (exact) | `+5%..+35%` (abort) | `-5%..+15%` (block fallback only, never re-runs S1!) | `-5%..+5%` / **`+100%` PeakLive** |
| **R6: Claims / `unify_maps`** (`real_claims_pq`, `real_x1818_l12_wiki`, `ho_claims_gen`) | `0.38 / 0.41 / 0.01 / 0.20` | `-9% ± 3%` (Stream only) | `+5%..+15%` (early abort on new `P*` keys) | **`-15%..-30%`** (when map-guided / block-evolvable) or neutral `+0%..+8%` on `unify_maps` fallback | `-3% ± 3%` / **`+150%` PeakLive (REJECT)** |

**Key Structural Prediction (The Decisive Separation Between Org 2 and Org 3):**
- On **R1/R2** (static schema), `Org 2` (`SpecInferDecode`) and `Org 3` (`DynColOnePass`) should both crush `Org 0a` (`-55%..-65% Ir`) and decisively beat `Org 0b` (`StreamPlan + record-avro`, by an additional **`-35%..-50% Ir`**!), with `Org 2` potentially slightly tighter (`2–5%`) in 1T `Ir` when zero evolution occurs.
- On **R4** (monotonic late drift — new field on last row, late `Int64 -> Float64`, late `Null -> T`, cross-block field order differences), **`Org 2` MUST regress (`+20%..+40%`)** due to late abort + full fallback, while **`Org 3` MUST still win by `-45%..-65%`** with ZERO re-lexing!
- On **R5** (adverse structural fallback), `Org 3` must remain bounded (never re-running S1 inference) and strictly safer than `Org 2`.
- **`Org 4` (`SharedTape`)** is predicted to fail peak-live memory (`>= +50%` bloat) and lose overwhelmingly to `Org 2`/`Org 3` on both `Ir` and 4T wall time — confirming our pre-build **REJECT** verdict.

---

## 4. Frozen Prospective Gates (`FROZEN-GATES.json`)

Sealed before writing any Rust candidate code:
- **G0 (Exactness Veto — MANDATORY):** 100% exact Avro schema string (or exact normalized JSON equality + Avro field/type/nullability parity), buffer-for-buffer Arrow `StructArray` + `Fields` parity, and exact ordered `Vec<PrunedValue>` parity across ALL training, held-out, adversarial, and `>= 1,000` randomized fuzz corpora (1T and 4T), plus `default = []` unchanged behavior (`99/99` default tests pass, `0` `unsafe`).
- **G1 (Cross-Stage Work Elimination vs `Org 0a` AND `Org 0b`):** Winning organisation cuts full-lifetime 1T Callgrind `Ir` by `>= 40%` vs `Org 0a` (`base`) AND `>= 25%` vs `Org 0b` (`StreamPlan + record-avro`) on Regime 3 (`flat`, `narrow`, `labels`) and Wall 1 (`wide`) cold pipelines, and cuts total allocations by `>= 50%` vs `Org 0a`.
- **G2 (Monotonic Drift Resilience — Separating Org 3 from Org 2):** On monotonic late-drift workloads (`ho_late_field_last`, `ho_late_int_to_float`), winning organisation cuts `Ir` by `>= 35%` vs `Org 0a` (no catastrophic late-abort regression!).
- **G3 (Full-Lifetime Peak Memory & Wall Screening):** Peak live heap `<= 1.05 * Org 0a` on every corpus (and `-25%..-60%` on large Regime 3 corpora); 1T and 4T full-lifetime interleaved wall time wins on R1–R4 with explicit variance reporting (IQR, wins/N) and zero unacknowledged host anomalies.
- **G4 (Adverse Fallback & Rejected Control Verification):** Adverse structural fallback overhead bounded (`<= +20% Ir` vs `Org 0a` on worst-case Struct→Map / duplicate-key / exotic-union fallbacks); `Org 4` (`SharedTape`) empirically verified as dominated and preserved as a rejected design.
- **G5 (Independent Read-Only Audit):** Fresh independent reviewer audits math, code, parity, default-off isolation, and receipts with zero unresolved blocking findings.
