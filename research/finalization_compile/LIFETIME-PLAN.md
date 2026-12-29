# Follow-up decision protocol

Base 7658539. Keep CP1–4 receipts, model, predictions, gates and raw archive intact.
New measurements are a separate series. Compare the same input, configuration, pool size
and consumer. Base is the shipped DAG, C1 typed DAG, C2 C1 plus direct Avro, C3 C2 plus
direct Arrow for decode only. Compare each increment to its parent and to base.
No DirectSlot, S1, stream decoder or semantic fixes. No projected combinations.

- Correctness veto for unexplained differences in ordered JSON/Avro bytes, count, Arrow
  errors, decoded batches (including nulls, nested children, order and values) or pruning.
  Check the entire corpus list and both map modes. Distinguish errors from successful decodes.
- Include row processing, merge, admission, fallback, construction, consumer and destruction
  through the last deferred builder drop. Prepare input outside. Retain no output across
  iterations. Measure verification separately. Separate allocation and uninstrumented builds.
- Compare fresh-process interleaved forward/reverse wall, CPU and RSS at 1T/4T, plus
  single-worker Callgrind and whole-window allocations. Use at least four forward/reverse
  pairs on decision workloads. Report regressions and noise, including small-schema controls.
- Additional practical screen, independent of the frozen stage gates. Seek >=10% lower
  lifetime median wall at both widths and >=10% fewer lifetime instructions on at least two
  relevant workloads per added compiler, with <=5% peak RSS increase on those wins.
  Investigate >5% sustained wall/bytes regressions, require a defensible bounded opt-in
  scope, exclude unproven increments. A single exactness counterexample blocks the affected
  domain until repaired or routed to the reference. Do not use the research branch as a
  production patch. Review an isolated default-off diff or document STOP.
