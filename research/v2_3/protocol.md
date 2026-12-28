# CFAR 2.3 pre-registration

Start at research T4 29822a6 and use the 8c359c3 journal as a historical report.
The original 14 workloads and 20 mechanism cells stay frozen. Seed 2201 is
diagnostic only. No comparison with its wall times can count as blind evidence.

Use only c0 and generated controls for calibration. Independently measure
stage service rates and dispatch on this guest. No fit to workload wall times.
After tracing the route boundary, freeze code, calibration, split and decision
rules in git before materializing any reserve rows. Pin the three Parquet
files by the publisher's SHA256SUMS. Reserve status is relative to CFAR.
The extra XL draw is a new seed from the same generator, reported separately.

Use every non-null input string for infer and every row for the pipelines.
Predict before the full timing sweep. Use serial invocations, purge off,
median of the final seven of nine, report spreads and raw runs. Score signed
100*(predicted/observed - 1) on every cell including abstentions, and score
the ratios T(p)/T(1) the same way. No deletion of spikes or misses. Report
absolute median, P75, P90, max and signed median. Use the original wall and
scale gates on the real reserve. Report the additional XL separately.

Test eliminating repeated inference with a known labels schema, and disabling
the parallel interned path on the identical labels input. Compare at equal
thread counts with output hashes. Charge the full base and candidate. Report
signed candidate-minus-base as percent of base, absolute error in percentage
points, parity, all signs, decisions, abstentions, coverage and conditional
accuracy outside the strict 5% observed noise band. An output mismatch blocks
a decision. These are new controls, independent of the historical M1/M5 pairs.
No hardware queue, deployment or production merge.

## Calibration and rules locked before opening

Use median 1T stage ns per simulated instruction from the 11 control records,
with empty extraction excluded. Measure task share inside the corresponding
1T stage, and worker-time stretch at 2/4T, by medians of native captures.
Take dispatch from 21 tiny-call outside-window residuals per P. Use target
scheduling only for task topology, never target duration. Use actual
ceil(n/(4P)) chunk bytes and longest-processing-time scheduling for rows,
decode and extraction. Treat work inside the forced merge with bounded task
parallelism and charge its non-task share serially. Retain the v2.2 merge
growth rule on a matched route. The decision interval uses the v2.2
changed-share and larger-arm rule without rounding. Separate any hash
failure from the numerical forecast by blocking its action. The intervals
are heuristic. Abstentions are retained in raw errors and sign counts.
