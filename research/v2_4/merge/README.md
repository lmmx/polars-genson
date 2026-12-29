# Merge work on one dispatch route

**Development result.** Replaying the original 30/90 slices with the new
structural observations gives **34.265M** merge instructions on r30 claims
versus **34.208M** in the [archived full simulation](../../v2_3/receipts/full_r30_claims.json).
The 127.235M result remains frozen. All r30 measurements, generated
contrasts and stress tests here are development evidence. The measured
quantity is Callgrind Ir. No forecast consumes a target duration.

## Why the extrapolation failed

The inherited 30/90 samples match the archived row indices and schema
hashes. Both and the 2,699-row input use interned rows, no forced-map
conversion, four logical row tasks at 1T and an ordered merge. The earlier
ten-string dispatch switch cannot explain this miss. With 2.357M and
5.169M Ir, the local log slope is 0.715. Above the old 0.70 cutoff this
selected a linear byte slope plus fixed work. Between 90 and 2,699 rows,
bytes increase 30.03×, admitted root schemas 15.72×, successful state
absorptions 6.13× and physical accumulator nodes only 5.33×. The row hash
test still runs on every nonempty input. More children hit a state
already absorbed at their destination, and some siblings share one subtree.

The [new ladder](receipts/r30.json) holds the inference route and 1T row
task count fixed throughout. Each size uses its own byte-stratified sample.
The receipt also includes prefix diversity, ordered chunk admissions,
per-block interning inventories, accumulator shape and row task counts
at 1/2/4T. The 4T count changes from 15 to 16 above 180. This does not
affect a 1T simulation. The number of 100-row builder chunks rises from 1
to 27. Each admitted root is fed once across those chunks.

| Rows | Distinct roots | Accepted states | Skips | Accumulator nodes | Sibling aliases | Outer property tasks | All property tasks | Ir M, measured | Ir M, primitive sum |
|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| 30 | 27 | 1,285 | 258 | 1,204 | 98 | 26 | 98 | 2.358 | 2.301 |
| 90 | 69 | 2,860 | 676 | 2,656 | 207 | 61 | 190 | 5.171 | 5.177 |
| 180 | 121 | 4,221 | 1,334 | 3,792 | 359 | 76 | 245 | 7.810 | 7.850 |
| 360 | 204 | 5,584 | 2,158 | 5,003 | 536 | 109 | 320 | 10.520 | 10.432 |
| 720 | 352 | 9,647 | 3,853 | 8,668 | 995 | 186 | 555 | 18.151 | 17.960 |
| 1,440 | 639 | 11,800 | 6,875 | 9,796 | 1,212 | 199 | 705 | 22.608 | 22.612 |
| 2,699 | 1,085 | 17,530 | 12,222 | 14,144 | 1,874 | 286 | 1,021 | 34.218 | 34.317 |

Alternative extrapolations from the same archived 90-row anchor give
155.019M per row, 81.284M per distinct root, 58.814M retaining the local
power law, 27.528M per physical node and 31.684M per accepted state.
[Replay](readout.py) computes each counterfactual and verifies the
original mode. One count alone misses interactions.

### Actual parallel work and absent coverage

The old recorder tagged forced row rewrites. Its zero task count on
claims did not cover the inner property closures. In the shipped
`ObjectStrategy::absorb_deferred`, multiple remaining properties with
at least eight incoming states in total enter a Rayon parallel iterator.
The full r30 merge has 207 property batches and 1,021 closure invocations,
including 286 in the outermost batch. These are logical work items.
Rayon may run several together. A separate 1T build cuts Callgrind and
native intervals around just the outermost batches. It measures 28.058M
of 34.218M Ir inside the parallel region and 6.161M outside. The new
total differs from the frozen full count by 0.032% across builds. The
weighted counter estimate is 81.8% inside, against 82.0% of Ir and 82.1%
of native 1T merge time. Native share is the median of the last nine of
thirteen observations. At 30 rows it is only 78.9% versus 91.7% of Ir.

[The census](shape.rs) propagates the outer job identity into stolen
child tasks, giving one charge per accepted state. Job weights count
absorbed states, so skipped-state and key costs can still be uneven.
An independent walk checks the final accumulator against accepted states,
aliases and fresh nodes. Missing markers, a crossed dispatch route,
unexpected interned fallback, or a mismatch between traversed rows and
observed tasks fails [validation](census.py). A verified sequential or
known-schema path has zero separate merge work. A repeated empty object
still incurs inspections and one admission. A visited interned merge
requires a positive measured instruction count.

## Work units and prices

The count-only native pass runs on the full input as well as the slices.
It invokes shipped inference with instrumentation in a temporary checkout.
This is an O(input plus schema work) replay with memory for the
accumulator and task identities. It can cost more than one bare call.
Its purpose is a structural counterfactual, with no direct speedup claim.
For cold pipelines it sees the inference input after extraction. On known
schema pipelines it reports a bypass. It captures no wall measurements.

[Calibration](calibrate.py) uses [20 independent generated controls](receipts/primitives.json).
Each contrast varies one remaining unpriced unit after subtracting
previously priced units. An unexpected additional varying unit fails the
calculation. [The receipt](prices.json) records signed differences, costs
and input digest. The rates include associated bookkeeping on this build.

| Interned unit | Ir per unit | Matched contrast |
|---|---:|---|
| Row inspected | 209.44 | Repeat one empty schema at 256 and 2,048 rows |
| Property edge | 232.74 | Difference of slopes for order permutations of 48 and 8 keys after an empty row |
| Already absorbed state | 79.76 | Give the 48 properties distinct children so repeated inputs reach their child nodes |
| Required key intersection | 229.45 | Preserve a nonempty intersection by replacing the leading empty row with a duplicate |
| Accepted state | 862.89 | Remaining slope of 8-key permutations |
| Aliased sibling | 972.38 | Add distinct single-key roots sharing one scalar child |
| Fresh node premium | 206.39 | Widen 512 distinct singleton subtrees from 1 to 12 leaves |
| Fresh object premium | 1,623.49 | Wrap those leaves in single-key objects |
| Fixed | 504.22 | Remainder for 256 repeated empty schemas |

A forced map has a separate route. Matched scalar controls isolate
216.55 Ir per inspected row, 4,703.00 per expanded pre-force node,
21,921.39 per force task and 32,641.18 fixed. Each task processes one
new distinct root before forcing. A second dedup admits roots afterward.
For r30 sitelinks this means 148 tasks across 27 chunks but just three
roots in the final merge. The weights in `force_groups` include child
nodes per incoming edge because forcing expands aliases.

[Projection](growth.py) multiplies the highest covered slice's Ir by
the ratio of full to slice primitive sums. Raw prices give the estimate
before this normalization. Low and high samples must agree on dispatch
and contain the requested stage. For schema writing and rewriting, the
ratio uses counts of DAG term reads, lookups, intern attempts, payload
words and newly rewritten nodes. This is a within-stage work proxy with
equal unit weights. Materialisation and reorder use expanded Value node
counts. Avro uses the sum of input and output tree sizes.

| Archived r30 claims stage | Original Ir M | Reprojected Ir M | Measured Ir M | New error % |
|---|---:|---:|---:|---:|
| Merge | 127.235 | 34.265 | 34.208 | +0.17 |
| Write schema | 24.671 | 11.921 | 11.774 | +1.25 |
| Rewrite | 97.383 | 39.553 | 38.064 | +3.91 |
| Materialise | 0.137 | 0.170 | 0.163 | +4.18 |
| Reorder | 0.022 | 0.027 | 0.026 | +4.84 |
| Avro | 1.283 | 1.594 | 1.639 | −2.79 |

Replacing merge alone leaves total Ir high by 22.91%. Replacing all six
schema stages leaves +10.36%, holding the archived rows and glue estimates
fixed. These are diagnostic ablations only.

## Independent challenges

The [matched probes](probes.py) vary root cardinality, child diversity
and the order of distinct child states. Each `roots` and `children` case
has 512 rows and 161,280 bytes. The order contrast `children_512_0` versus
`children_512_1` holds even the 512 distinct roots, 21,504 expanded nodes
and 4 row tasks fixed. Shifting child vocabulary by property breaks sibling
sharing. The actual accepted-state count rises from 1,029 to 4,641 and
merge work from 4.204M to 9.709M. Root diversity alone cannot price it.

[Transfer](transfer.py) uses new 30/90 anchors on generated inputs and
the original 500/1,500 samples for r30 sitelinks. The table excludes the
pricing controls. Across the twelve generated cases the primitive sum
has lower median absolute error (1.09% versus 2.36%) but a much worse
maximum (73.39% versus 8.09%). Equal force task and node counts at
different value types conceal per-row unification costs.

| Input | Distinct | Admitted | Merge Ir M | Raw error % | Anchored error % |
|---|---:|---:|---:|---:|---:|
| roots_1 | 1 | 1 | 0.135 | −4.25 | +8.09 |
| roots_8 | 8 | 8 | 0.182 | −5.40 | +5.38 |
| roots_64 | 64 | 64 | 0.518 | −1.10 | −0.12 |
| roots_512 | 512 | 512 | 3.237 | −0.11 | −1.79 |
| children_16_0 | 512 | 512 | 3.264 | 0.00 | −1.29 |
| children_16_1 | 512 | 512 | 3.779 | +1.04 | −4.44 |
| children_512_0 | 512 | 512 | 4.204 | +1.08 | −2.92 |
| children_512_1 | 512 | 512 | 9.709 | +20.58 | −4.61 |
| empty | 1 | 1 | 0.862 | −0.10 | −0.05 |
| rotating | 371 | 371 | 1.037 | −0.66 | +4.49 |
| force_flat | 512 | 1 | 117.411 | −2.13 | +0.42 |
| force_nested | 512 | 16 | 431.757 | −73.39 | +1.73 |
| r30 sitelinks | 148 | 3 | 21.239 | −25.89 | +0.32 |

### Where a shared anchor fails

The [adversarial test](stress.py) hides nested layouts from both slice
index sets on purpose. Whitespace within each object equalizes row sizes.
All three inputs have 512 rows, 524,288 bytes, 512 distinct pre-force
roots and 22,016 expanded nodes. Both anchors are identical across inputs.
The unguarded estimate is 117.906M in all three cases.

| Nested rows | Fresh objects | Admitted | Actual Ir M | Initial error % | Anchor after coverage | Error % |
|---:|---:|---:|---:|---:|---:|---:|
| 0 | 1,024 | 1 | 117.409 | +0.42 | 90 | +0.42 |
| 64 | 2,048 | 17 | 157.725 | −25.25 | 180 | +7.99 |
| 256 | 5,120 | 17 | 275.176 | −57.15 | 180 | +13.12 |

`coverage(full_census, anchor_census)` tests for four witnessed events
missing in an anchor. These are more than two fresh objects per distinct
wrapped input on average, multiple admitted schemas, lists in the final
accumulator and a dispatched property batch. [Escalation](escalation.py)
doubles the slice while a path is missing. Callers must check coverage
before accepting `grow`, which also permits raw diagnostic estimates.
This cannot ensure representative proportions. The 180-row slices include
28/180 and 109/180 nested layouts, above 64/512 and 256/512. Mixed
non-object roots can also mask the fresh-object indicator. There is no
generic guard for arbitrary within-route changes in cell cost.

## Worker service

A [separate timing build](stretch.rs) compares 1/2/4T on six new controls
under three rotations of workload and thread order. Each process runs
16 cycles of disabled worker instrumentation, elapsed timing and elapsed
plus thread CPU timing, rotating mode order. The first four cycles are
warm-ups. It counts only outermost intervals on each worker, so a nested
callback during a join cannot double-charge the parent. Stolen callbacks
have independent worker records. Subtract the worker's mean empty timer
cost (4,096 pairs) per measured interval. The median service sum at each
thread count divided by the 1T value gives stretch. Take medians across
rotations per control and across controls. [Prices](stretch.json) and
[replay](stretch.py) keep elapsed and thread CPU separate.

| Control | Elapsed 2T | Elapsed 4T | CPU 2T | CPU 4T |
|---|---:|---:|---:|---:|
| Compact | 1.258 | 1.754 | 1.283 | 1.866 |
| Broad | 1.057 | 1.255 | 1.080 | 1.264 |
| Concentrated | 1.108 | 1.160 | 1.095 | 1.161 |
| Nested | 1.262 | 1.258 | 1.300 | 1.291 |
| Repeat | 1.032 | 1.352 | 1.038 | 1.350 |
| Hierarchy | 1.203 | 1.515 | 1.145 | 1.500 |
| **Median** | **1.155** | **1.305** | **1.120** | **1.320** |

Use elapsed as the service proxy. The median absolute perturbation of
the group span versus disabled worker timing is 2.64% (max 35.17%) for
elapsed and 7.37% (max 67.34%) with CPU timing. VM jitter and allocator
effects are included. Worker intervals can contain waits at nested joins,
and thread CPU can include spinning. Both are service proxies and neither
can identify pure useful cycles. A whole stage still needs dispatch,
serial work and load balance in addition to stretch.

## Reproduction

Run from `research/v2_4`. The [readout](readout.json) and tests use only
archived receipts and the Python standard library. Live tests activate
when the census driver exists. Set `CARGO_TARGET_DIR` to a shared absolute
path before building. All Rust patches target disposable worktrees of
7b97888. The measurements used AMD EPYC 9V74, Rust 1.101.0, Valgrind
3.24.0 and `MIMALLOC_PURGE_DELAY=-1`.

```bash
python -m merge.readout --check
python -m unittest discover -s merge -t . -v
python -m merge.calibrate
python -m merge.stretch
```

To regenerate in a fresh output directory, also install Polars and
Callgrind headers and build the v2.3 recorder for the forced controls.
Keep measurement commands serial on a quiet guest. Point R30 at the
pinned, already opened r30 Parquet file. These commands preserve the
checked-in receipts.

```bash
export CARGO_TARGET_DIR="$PWD/target"
export CFAR_DRIVER="$CARGO_TARGET_DIR/release/examples/distill_driver"
python ../v2_3/build.py
python merge/build_census.py
python merge/build_service.py
python merge/build_stretch.py
out=$(mktemp -d)
python merge/probes.py primitives "$out/primitives.json"
python merge/probes.py r30 "$out/r30.json" --source "$R30"
python merge/probes.py matched "$out/matched.json"
python merge/transfer.py "$R30" "$out/transfer.json"
python merge/stress.py "$out/stress.json"
python merge/escalation.py "$out/stress.json" "$out/escalation.json"
python merge/stretch_probe.py "$out/stretch.json"
python merge/stretch_probe.py "$out/stretch1.json" --rotation 1
python merge/stretch_probe.py "$out/stretch2.json" --rotation 2
```
