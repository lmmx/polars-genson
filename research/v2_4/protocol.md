# CFAR 2.4 experiment contract

Research only. Start at fa70da6 and measure the same shipped 7b97888 in
disposable builds. Preserve all prior code and results. Every v2.1–2.3
input, including c0 and all ten s/r chunks and earlier XL draws, is
development-only. Never pool historical errors into validation.

## Sequence

1. Probe r30 independently for merge work and scheduler overlap. Challenge
   the explanations with changed structure at fixed dispatch and changed
   scheduling on matched work. Compare to full counters where available.
   Reconcile attribution, task nesting, gaps and covered stages before
   composing. Distinguish structural zero from missing evidence.
2. Freeze the workload generator, corpus identities, pairing and protocol
   in git. No tuning from validation. Real inputs are new to this project
   from vega/vega-datasets at d6242eb1a61366ad9a1ff8ad6b7a50680bf3d171,
   selected from the tree manifest only. Generated inputs use new grammars
   and disjoint key/value namespaces. Pin independent controls and record
   raw stage prices on this guest. No fitting to whole-call times.
3. Independently review the code. Freeze code, dependency digests, prices,
   decisions and scoring before opening test inputs. Capture topology and
   structural counts on full input and simulated instructions from slices.
   Target times (including stage and task durations) are inadmissible.
   Publish all predictions before any validation timing sweep. Compare
   on the same cells against the v2.3 equations with local probe prices.
4. Measure uninstrumented warmed calls sequentially, purge off, fresh
   processes, 3 blocks of 11 runs per arm and thread count. Discard the
   first 3 per block. Alternate traversal order. Use the pooled median of
   all 24 kept runs, retain all spikes and report IQR. Hash separately.
   Check recorder parity and equal-P output hashes. Keep failed cells and
   abstentions visible. Have an independent reviewer recompute the scores.
5. Once opened a split is spent. Only iterate on a demonstrated mechanism
   with a new disjoint freeze. Stop and name the obstruction if further
   improvement would require target timings, blind fitting or unsupported
   assumptions. No production change, hardware dispatch or merge.

## Endpoints

All cases receive 1/2/4T forecasts. Use 100(predicted/actual − 1) for
wall and for normalized time T(P)/T(1). Report signed median, absolute
median/P75/P90/max, interval coverage and width. Keep all individual
observations and separate real and generated results. Retain the historical
absolute median targets of 15% at 1T and 4T and 10% for both scales.
Report both pooled and by source. Cells sharing input are correlated.

Evaluate candidate minus base as a percent of base at each P. Score
absolute delta error in percentage points (median target ≤10, also P90
and worst), signed bias, interval inclusion, raw sign and conditional sign
with denominators, coverage, abstentions and incorrect actions. Separate
measured near ties (absolute delta ≤5%) from larger effects. Require
parity and an interval wholly outside the ±5% band to act. Target 100%
correct outside-band decisions, deciding at least half the outside-band
cells, zero actions on measured ties. Absence of evidence is not a pass.
No change to frozen historical verdicts.
