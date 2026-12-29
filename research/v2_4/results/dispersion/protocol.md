# Fixed work and fixed duration

The [additional clock captures](../noise/capacity.json) show slot
loss above the 2.6 forecast in 25 of 28 row workloads at 4T. Little
elapsed time inside marked tasks is off CPU. A clock-limited task can
execute fewer operations when its worker is slow. A real block must
complete its work. The [previous activation controls](../../schedule/wake.rs)
also saturated at 64 µs, below many of these tasks.

## Is there transferable evidence?

Test this mechanism without a substrate change, affinity control or
timings of previous corpora. Stay with one warm pool install per call
and one indexed fork of 4P tasks. Use a fixed count of numeric field
scans per task and a comparison using the same inner loop up to an
elapsed budget, including a short final block. Calibrate iteration
counts on the independent primitive alone. Record all monotonic and
thread CPU endpoints, launch, return and ownership. Use all 1, 2 and
4 threads, six work sizes separated by factors of four, two final
task fractions (one and one quarter) and twelve fresh processes per
pool. Counterbalance the two body modes within a pool. Compare
coefficient of variation of CPU service per unit, worker balance
and stage wall minus marked worker time/P. Test whether holding work
fixed increases CPU dispersion and slot loss for equal tasks longer
than the old support at 4T. Use the median over processes per cell
and then over qualifying sizes. Keep unfavorable results.

Only the fixed work observations can set an alternative 4T slot cost,
and only on near-uniform single forks with 16 tasks. Take the median
of wall minus occupied time/4 at each mean occupied task time and
tail fraction. Interpolate linearly by mean, then by final task
weight relative to mean nonfinal weight. Saturate over the fractional
axis. Keep the old fork estimate outside the measured time range or
when nonfinal task weights differ from their mean by more than 10%.
Charge service once, guard the longest item bound. Use a separate
duration-mode table to check whether a wider time range alone suffices.
All model comparisons on probes supply the same mean worker service
to every schedule in order to identify schedule transfer alone.

After committing all three formulae, the measured tables and the test
generator, run independent **development** checks on unmodified
row work in the old disposable clock observer. Use three flat schema
families, at least four sizes and two tail fractions. No prior or
future validation inputs. Score all cases and count all fallbacks.
For a new interface trial require the fixed-work contrast in both
CPU dispersion and slot loss, and at least 20% lower median absolute
slot error in µs and lower median absolute relative stage error on
the 4T row checks versus the frozen fork. The proposed table must
also reduce the slot error versus the duration table. Do not port
a price when this fails. Never import the observed target service
or realized worker allocation into a blind projection. A new trial
would require separate review, freeze and disjoint validation.

A unit of demand here is one *requested* scan iteration in the fixed
arm and its calibrated duration in the elapsed arm. Normalize a partial
tail by the corresponding smaller demand. The elapsed arm can complete
a different number of iterations. Also report the CPU cost per
*completed* iteration and the ratio of completed to requested work.
Measure a separate monotonic and thread CPU span on every task, keeping
both arms' instrumentation identical. Calibrate matched time from the
upper median of tasks in the last five of seven 2,048-iteration pilot
forks in each fresh process. In each mode compute median task time as
the median of the 12 fork means. The two mode tables have their own
time axes. For the primary contrast require both modes above 64 µs.

### Transfer readout

Use three schema families of width 3, 9, 17 with block lengths 16,
64, 256, 1,024 and 3,072. Trim the final task by either zero or
12 rows, keeping 16 tasks under the actual ceiling partition rule.
One warm installed fork per call. Nine fresh processes each with a
separate last-call trace, randomized by round. For each case take the
median of the nine observed total worker times divided by four. Give
each estimator exactly four times this value in worker demand, in
proportion to rows per task. Compare predicted slot loss to the
median of the nine observed losses and predicted stage span to
the median of the nine measured row spans. These conditional checks
isolate schedule effects. They do not test a worker price or end-to-end
prediction. The previous scheduler uses its own original interpolation
including saturation, idle default and measured tails.
