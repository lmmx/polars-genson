# Constructor-First Pricing Ladder Verdict (`L0..L4`, `C1..C5`)

> **Frozen forecast reference:** [`FORECAST-FREEZE.json`](FORECAST-FREEZE.json) at commit `2df25aeac92a6beeb2639290ecb44dfe00cc2324` (frozen before any constructor implementation).
> **Raw evidence:** [`data/ctor_ladder.tsv`](data/ctor_ladder.tsv) and [`data/ctor_ladder.json`](data/ctor_ladder.json) (81 isolated measurements: 9 arms × 9 workloads).
> **Lean 4 foundation:** `research/genson-lean-distillation@bb1e73ff94d2167e7a775127c5092fa1895000bc` + `lean/Genson/ExactIR.lean` (26/26 theorems & separating counterexamples, standard axioms only in [`data/exact_ir_axioms.txt`](data/exact_ir_axioms.txt)).

---

## 1. Summary Table (Callgrind `Ir` Δ vs `L2_s1_in_place`, Allocations, 1T/4T Wall Time)

All Callgrind runs isolate strictly `ctor_window` (`--collect-atstart=no --toggle-collect=*ctor_window* --cache-sim=yes`) on byte-identical NDJSON prefix slices (`20` rows `c0_claims`, `30` rows `s30_claims`, `3` rows `pp_claims_30`, `200` rows `sitelinks/labels/aliases/syn_wide`, `300` rows `adv_unique_keys`, `500` rows `adv_shuffled_order`). Full-corpus allocations (`alloc-stats` / `Counting`), primitive op counts, and 3-run median 1T/4T wall times run on the full corpora.

| Workload | `L0` noop (`Ir` Δ) | `L1` intern (`Ir` Δ) | `L2` S1 baseline (`Ir`, 1T ms, nodes) | `L4` RowStates (`Ir` Δ) | `C1` SlotGuard (`Ir` Δ, 1T Δ) | `C2` FreqCount (`Ir` Δ) | `C3` DedupSkel (`Ir` Δ) | `C4` DirectWide (`Ir` Δ, nodes) | `C5` CowFactored (`Ir` Δ, nodes) |
|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| `wd_c0_claims` (10k) | `-48.95%` | `-21.82%` | `126.72M`, `839.7ms`, `290,717` | `+2.21%` | **`-16.00%`**, `-17.6%` | `-1.71%` | `+58.14%` | **`-13.69%`**, `93,889` | `-9.11%`, `93,889` |
| `wd_s30_claims` (7.3k) | `-45.67%` | `-19.38%` | `18.07M`, `355.7ms`, `2,305` | `-0.98%` | **`-17.24%`**, `-16.5%` | `-1.71%` | `+61.90%` | **`-12.93%`**, `774` | `-9.97%`, `774` |
| `wd_pp_claims_30` (30) | `-40.11%` | `-21.41%` | `107.85M`, `205.1ms`, `389,972` | `+7.92%` | `-2.36%`, `-6.7%` | `-1.07%` | `+62.86%` | **`-10.54%`**, `13,323` | `-3.70%`, `13,323` |
| `wd_c0_sitelinks` (10k) | `-45.89%` | `-23.89%` | `58.32M`, `60.5ms`, `4,137` | `+23.70%` | **`-7.29%`**, `-14.5%` | `-2.57%` | `+64.81%` | `-3.76%`, `2,483` | `+0.92%`, `2,483` |
| `wd_c0_labels` (10k) | `-48.70%` | `-17.16%` | `19.03M`, `28.8ms`, `566` | `+91.81%` | `-9.24%`, `-25.5%` | `+0.22%` | `+59.80%` | **`-10.48%`**, `2` | **`-10.86%`**, `2` |
| `wd_c0_aliases` (10k) | `-40.81%` | `-21.24%` | `5.38M`, `9.4ms`, `980` | `+73.82%` | `-5.48%`, `+88.2%*` | `+0.78%` | `+64.51%` | `-4.85%`, `980` | `-0.19%`, **`4`** |
| `syn_wide` (2k) | `-55.07%` | `-26.89%` | `14.04M`, `9.8ms`, `121` | `+41.61%` | `-7.64%`, `-13.1%` | `-0.13%` | `+61.01%` | `-8.16%`, **`1`** | `-8.95%`, **`1`** |
| `adv_unique_keys` (3k) | `-63.90%` | `-45.30%` | `13.35M`, `12.1ms`, `180,001` | `+16.01%` | `+5.81%`, `+28.7%` | `-3.45%` | `+45.77%` | `-6.48%`, `60,001` | **`-30.02%`**, **`2`** |
| `adv_shuffled_order` (10k) | `-52.74%` | `-21.52%` | `11.87M`, `18.3ms`, `41` | `+61.36%` | **`-14.63%`**, `-25.5%` | `-1.85%` | `+58.12%` | **`-12.12%`**, `9` | **`-11.22%`**, **`2`** |

*\*`wd_c0_aliases` 1T wall is sub-10ms noise (`4T` was `3.52ms` vs `4.13ms`, `-14.8%`); Callgrind `Ir` is deterministic (`-5.48%`).*

---

## 2. Explicit GO / STOP Verdicts (Reconciled Against `FORECAST-FREEZE.json`)

Stop gate rule (frozen at `2df25ae`): STOP any candidate whose isolated constructor fails to reduce Callgrind `Ir` by `>= 10%` vs `L2_s1_in_place` on at least one major target family, OR regresses `> +10% Ir` on non-pathological corpora, OR whose constructor overhead exceeds deleted work. **Build consumers ONLY for surviving candidates.**

### `C2_freq_count` (`FreqCountIR`) — **STOP (No Consumer Built)**
- **Forecast (`2df25ae`):** `EXPECTED_STOP` (`+3% to +15%` on claims, `0% to +8%` on labels).
- **Actual:** `-1.71%` (`wd_c0_claims`), `-1.71%` (`wd_s30_claims`), `-1.07%` (`wd_pp_claims_30`), `+0.22%` (`wd_c0_labels`), `+0.78%` (`wd_c0_aliases`), `-0.13%` (`syn_wide`), max `-3.45%` (`adv_unique_keys`). Wall time regresses on `wd_c0_claims` 1T (`+0.5%`), `wd_c0_labels` (`+6.6%` 1T, `+65.8%` 4T).
- **Why it failed:** 98.7% of Wikidata objects are narrow (`<= 64` keys) where `u64` bitmask intersection already costs ~2 instructions, and on wide maps (`labels`, `aliases`) 99.5% of visits already have empty `required` (monotone zero absorption skips intersection completely). Maintaining `(obj_count, pres_count, last_epoch)` per property never pays for itself.
- **Preserved artifacts:** Machine-checked Lean theorem `FreqObj.toReqKeys_merge_mem_iff`, separating counterexamples `ce_freq_unguarded_dup_key` and `ce_freq_total_rows_vs_obj_rows`, raw ladder measurements.

### `C3_dedup_skel` (`DedupSkelIR`) — **STOP (No Consumer Built)**
- **Forecast (`2df25ae`):** `EXPECTED_STOP` (`+15% to +40%` on claims/sitelinks, `+10% to +30%` on labels).
- **Actual:** **`+45.77%` to `+64.81%` MORE instructions** across all 9 workloads (`+58.14%` `wd_c0_claims`, `+62.86%` `wd_pp_claims_30`, `+64.81%` `wd_c0_sitelinks`, `+59.80%` `wd_c0_labels`).
- **Why it failed:** Real-world value-blind row skeleton uniqueness is `u/n = 0.84–1.00` (`skel_dedup_skips = 314 / 10,000` on `wd_c0_claims`, `0 / 30` on `wd_pp_claims_30`, `90 / 10,000` on `wd_c0_labels`), so hashing the full row skeleton adds an extra full lexer pass (`~60%` of `L2` cost) while skipping almost zero rows.
- **Preserved artifacts:** Machine-checked Lean theorem `dedupFirstBy_eraseScalarValues_exact`, separating counterexample `ce_skel_int64_overflow_boundary`, raw ladder measurements.

### `C1_slot_guard` (`SlotGuardIR`) — **SURVIVES (GO)**
- **Forecast (`2df25ae`):** `EXPECTED_GO` (`-22% to -38%` on `wd_c0_claims`, `-28% to -42%` on `wd_s30_claims`).
- **Actual:** **`-16.00%` `Ir`** (`-17.6%` 1T wall, `-18.6%` 4T wall) on `wd_c0_claims`, **`-17.24%` `Ir`** (`297.2ms` 1T — **beating `L1_lex_key_intern` `303.2ms`**, and `84.4ms` 4T — **beating `L1` `86.5ms`**!) on `wd_s30_claims`, **`-14.63%` `Ir`** (`-25.5%` 1T wall) on `adv_shuffled_order`.
- **Forecast reconciliation & root-cause diagnosis:** Achieved 84.5% fewer hashes (`2.39M` vs `15.45M`) and `3.27M` absorbed-template object hits on `wd_c0_claims`, slightly shy of the `-22%` forecast because (1) `C1` still falls back to global `FlatKeys` + per-object `wide_index` double probing on misses, and (2) `miss_streak` hysteresis disabled local-slot prediction on `wd_pp_claims_30` (only `197k` slot hits vs `1.54M` in `C4`, limiting `wd_pp_claims_30` to `-2.36%`).

### `C4_direct_wide` (`DirectWideIR`) — **SURVIVES (GO)**
- **Forecast (`2df25ae`):** `EXPECTED_GO` (`-20% to -38%` on labels, `-15% to -30%` on `syn_wide`, `-5% to -14%` on claims).
- **Actual:** **Strictly beats `L2_s1` on ALL 9/9 workloads (`0` regressions!)**: **`-13.69%` `Ir`** (`-18.5%` 1T wall, **`-95.5%` key hashes**, **`-65.1%` LLC `DLm` misses**, **`-67.7%` nodes**) on `wd_c0_claims`, **`-12.93%` `Ir`** (`-99.0%` key hashes) on `wd_s30_claims`, **`-10.54%` `Ir`** (`-14.4%` 1T wall, **`-96.6%` nodes: `13,323` vs `389,972`**!) on `wd_pp_claims_30`, **`-10.48%` `Ir`** (`-32.6%` `DLm`, **`2` nodes vs `566`**) on `wd_c0_labels`, **`-12.12%` `Ir`** on `adv_shuffled_order`.
- **Forecast reconciliation & root-cause diagnosis:** Eliminated `FlatKeys` completely (`flat_key_probes = 0`) and eliminated `96.6%` of `pp_claims` node allocations via canonical scalar singletons (`CANON_NULL..CANON_STR`). Why it trailed `C1` on `wd_c0_claims` (`-13.69%` vs `-16.00%`): (1) `C4` lacks `C1`'s absorbed-template / in-order required-bitmask elision, and (2) `DirectProp` stored an unused 8-byte `hash` on every narrow object (`24B` vs `12B`).

### `C5_cow_factored` (`CowFactoredIR`) — **SURVIVES (GO — with two clear bottleneck findings)**
- **Forecast (`2df25ae`):** `EXPECTED_GO` (`-30% to -55% Ir` & `-99.9%` nodes on `adv_unique_keys`, `-25% to -45%` on `sitelinks`, `-18% to -35%` on claims).
- **Actual:**
  - **Massive hit on `adv_unique_keys`:** **`-30.02%` `Ir`**, **`-70.6%` `D1m`**, **`-74.5%` `DLm`**, **`-99.93%` allocations (`42` vs `60,104`)**, **`-38.7%` 1T wall**, **`2.94ms` 4T wall (beating `L1_lex_key_intern` `3.05ms`!)**, **`2` nodes vs `180,001` (`90,000×` compression!)**.
  - **Massive node compression on `wd_c0_aliases` (`4` nodes vs `980`), `wd_c0_labels` (`-10.86% Ir`, `2` nodes), `adv_shuffled_order` (`-11.22% Ir`, `2` nodes).**
  - **Diagnosed misses vs forecast:**
    1. On `wd_c0_sitelinks` (`+0.92% Ir`, `826` bailouts), `C5`'s 1-level `ProtoNewObj` bailed out on nested `"badges": []` inside every sitelink object instead of recursively matching nested container prototypes.
    2. On `wd_c0_claims` (`-9.11% Ir` vs `C4` `-13.69%`), `C5` paid `shared_ro` + 4-variant `C5Frame` enum dispatch overhead on all 16.59M narrow-object keys even though prototype sharing only occurs on wide map-like parent objects, AND `C5` couldn't share `array<object>` sibling subtrees (`claims.P*`, `qualifiers.P*`).

---

## 3. Pre-Build Forecast for Composed Exact Constructor Candidates (`C6a` & `C6b`)

Before building ANY end-to-end consumer, we synthesize ONLY the verified surviving constructor primitives from `C1`, `C4`, and `C5` into two clean isolated constructors and price them on the exact same 9-workload ladder:

1. **`C6a_DirectTemplateIR`** (Zero-CoW, leanest hot path):
   - **12-byte `DirectProp`** (`off: u32, len: u32, child: NodeId`) — 2× denser L1 cache packing; zero hashing on narrow objects (`<= 16` props); `DirectWideTable` stores `(hash, idx)` ONLY when an object exceeds `WIDE = 16`.
   - **Canonical zero-allocation scalar singletons** (`CANON_NULL..CANON_STR`) checked via single integer test `child < FIRST_DYNAMIC_NODE`.
   - **In-order direct-byte slot verification + bitmask elision** (executing Lean theorems `absorbed_obj_sufficient` and `slotVerifiedFold_eq_fold`): no separate `TemplateObj` enum, no `row_mask` shifts while `in_order` holds, and `miss_streak` gating ONLY on wide objects (`wide_table.is_some()`).
   - **Frozen prediction vs `L2_s1`:** `wd_c0_claims` **`-18% to -24% Ir`** (approaching or matching `L1_lex_key_intern` `-21.8%`!), `wd_s30_claims` **`-18% to -24% Ir`** (beating `L1` `-19.4%`!), `wd_pp_claims_30` **`-12% to -18% Ir`**, `wd_c0_labels` **`-12% to -18% Ir`**, `adv_shuffled_order` **`-14% to -20% Ir`**, `0` regressions on all 9 workloads.

2. **`C6b_DirectTemplateCowIR`** (`C6a` + wide-parent-gated recursive CoW sibling factoring):
   - Identical hot loop to `C6a` on all narrow/unshared objects (zero extra branch on unshared scalars: `shared` bit is packed into `SumNode.ord` which is already read on scalar check!).
   - Recursive `ProtoMatch` (handles objects, arrays, and nested containers like `sitelinks.enwiki.badges`, `aliases.en`, `claims.P*`, `adv_unique_keys.k*`) gated strictly to **wide parent objects** (`props.len() >= 8`) with 2-miss adaptive back-off so heterogeneous parents pay zero bailout cost.
   - **Frozen prediction vs `L2_s1`:** within `1–2%` of `C6a` on claims/labels, **`-10% to -20% Ir` + `>99%` node reduction on `wd_c0_sitelinks`** (`4,137 → ~8` nodes), **`-30% to -40% Ir` + `-99.9%` allocs on `adv_unique_keys`** (`180,001 → 2` nodes), and **`5–30×` fewer Layer-1 arena nodes** on `wd_c0_claims` / `wd_pp_claims_30`!

Only the winning constructor (`C6a` or `C6b`, plus clean ablation of Layer-1 IR alone vs Layer-1 IR + proved Layer-2 `OnDag` field-independent quotient) will proceed to Step 6 (end-to-end exact consumer) and Step 7 (blind parity, adversarial, and end-to-end costing).

---

## 4. Composed Constructor Synthesis Results (`C6a`, `C6b`, `C6c`) & Frozen Winner

Raw evidence: [`data/c6_ctor_ladder.tsv`](data/c6_ctor_ladder.tsv) and [`data/c6c_ctor_ladder.tsv`](data/c6c_ctor_ladder.tsv) (matched Callgrind `Ir`/`D1m`/`DLm`, `alloc-stats`, primitive counts, 1T/4T wall time).

| Workload | `L1` intern (`Ir` Δ vs `L2`) | `L2` S1 (`Ir`, nodes) | `C6a` (`Ir` Δ) | `C6b` CoW (`Ir` Δ, nodes) | **`C6c` DirectSlot (`Ir` Δ, nodes, hashes Δ)** |
|---|---:|---:|---:|---:|---:|
| `wd_c0_claims` | `-21.8%` | `126.72M`, `290,717` | `-12.1%` | `-7.9%`, `87,392` | **`-19.8%`**, `88,902`, **`-95.2%`** (`736k` vs `15.45M`) |
| `wd_s30_claims` | `-19.4%` | `18.07M`, `2,305` | `-10.6%` | `-6.3%`, `721` | **`-21.2%` (beats `L1`!)**, `726`, **`-98.9%`** (`81k` vs `7.43M`) |
| `wd_pp_claims_30` | `-21.4%` | `107.85M`, `389,972` | `-7.9%` | `-5.9%`, `13,318` | **`-9.0%`**, **`13,318`** (`-96.6%`), `-74.0%` (`-16.8%` D1m) |
| `wd_c0_sitelinks` | `-23.9%` | `58.32M`, `4,137` | `-1.8%` | `+3.6%`, `1,598` | **`-11.2%`**, `1,656` (`-60.0%`), `-15.0%` D1m |
| `wd_c0_labels` | `-17.2%` | `19.03M`, `566` | `-16.3%` | `-13.4%`, `2` | **`-15.7%`**, **`2`** (`-99.6%`), `-17.1%` D1m |
| `wd_c0_aliases` | `-21.2%` | `5.38M`, `980` | `-11.0%` | `-5.0%`, `10` | **`-10.8%`**, `491` (`-49.9%`), `-9.4%` D1m |
| `syn_wide` | `-26.9%` | `14.04M`, `121` | `-14.6%` | `-11.8%`, `1` | **`-15.6%`**, **`1`** (`-99.2%`), 1T `6.67ms` (beats `L1`) |
| `adv_unique_keys` | `-45.3%` | `13.35M`, `180,001` | `-6.3%` | **`-30.3%`**, **`9`** | **`-1.1%`**, `60,001` (`-66.7%`), `-12.9%` D1m |
| `adv_shuffled_order` | `-21.5%` | `11.87M`, `41` | `-15.8%` | `-12.2%`, `2` | **`-19.9%`**, `9` (`-78.0%`), 1T `13.94ms` (beats `L1`) |

### Verdict on Synthesis Arms
- **`C6b_direct_template_cow` — STOP (No Consumer Built):** Although recursive CoW sibling factoring delivered a striking `-30.3% Ir` and `-99.92%` allocs (`50` vs `60,104`) on synthetic `adv_unique_keys`, checking `match_stack` and `shared_ro` on every token regressed `+3.6% Ir` over `L2_s1` on `wd_c0_sitelinks` and added `+2.0% to +5.4% Ir` overhead over `C6a` on 8 of 9 workloads while factoring only `1.7%` of `wd_c0_claims` nodes. Its constructor overhead exceeds its deleted work on real Wikidata workloads.
- **`C6c_direct_slot` (`DirectSlotIR`) — FROZEN EXACT WINNER (GO to Consumer Build):**
  1. Diagnosed and eliminated both `C6a` bottlenecks: (a) caching `resolved_child: NodeId` directly on `ObjFrame` enabled a 6-instruction zero-dereference canonical scalar fast path (`child < 32`), and (b) periodic re-probing (`wide_miss_streak < 4 || (tick & 31) == 0`) eliminated permanent lockoff on `wd_pp_claims_30` (restoring `1.53M` local slot hits), while packing `TagWideTable` into 8-byte `(hash_hi32, idx)` slots doubled L1 hash-table density.
  2. Beats `L2_s1_in_place` on **9/9 workloads (`0` regressions)**, beats the supposed `L1_lex_key_intern` constructor lower bound on `wd_s30_claims` (`14.24M` vs `14.57M Ir`, `277ms` vs `296ms` 1T) and on 1T wall time for `syn_wide` and `adv_shuffled_order`, and stays within `1.8%–2.5%` of `L1` on `wd_c0_claims` (`-19.8%` vs `L2`) and `wd_c0_labels` (`-15.7%` vs `L2`).
  3. **Proceeding to Step 6 & Step 7:** Build the complete exact end-to-end consumer ONLY for frozen `DirectSlotIR` (`C6c`), ablated cleanly into:
     - `DirectSlot_L1_only`: `DirectSlotIR` block-local constructor + exact cross-block merge + exact `to_dag` + unmodified shipped Layer-2 `OnDag` + `reorder` + `Avro`/`Arrow` (isolating pure Layer-1 IR constructor & merge gains).
     - `DirectSlot_L1_L2Q`: `DirectSlotIR` + our machine-checked Layer-2 Field-Independent Quotient (`Genson.ExactIR.rewriteObjectsFullAux_field_independent`, `rewriteObjectsFullAux_path_irrel`) in opt-in `OnDag` (measuring full end-to-end exact IR + Layer-2 quotient gains, strictly distinct from `S1` and `M1`).

