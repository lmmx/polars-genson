# Short-call experiment log

All workloads in this directory are development diagnostics. The anchor is
the opened r30 sitelinks column, forced to a map at the pinned revision.
No fresh validation input, forecast or measurement is used here.

## First pass

The initial recorder measures the crew inside one installed call. The first
two calls are warm-ups. Each of nine processes supplies seven uninstrumented
control calls and a separate event trace. The bare call timings come from
the unmodified library, loading the original Parquet file. The traced
driver reads identical strings as NDJSON. The first primitive capture
failed gap conservation. Rayon collects results in input order but execution
order within one worker can differ after steals. Sorting by start clock
and checked subtraction fixed this before pricing. The inference-only trace
came from the earlier executable. Its clock paths are unchanged.

Changing only the chunk cap on r30 retained the output and 148 tasks.
Moving from 108 groups to one cut 4T median from 4.024 to 1.564 ms. The
1T shift was 3.228 to 3.318 ms. Suppressing the nested equality scans
did not recover the missing time. Direct duplicate teardown was small
relative to fork entry and synchronization.

A first topology projection applied launch, gap and tail medians from
uniform 25 µs tasks. At 4T this missed 0.5 µs and 5 µs controls by **263%
and 49%** median absolute error. The first pass is preserved in
`measurements/{scheduler,prices,granularity}.json`. It is unsuitable as
a uniform fork price. In particular an indivisible task count can leave
the joining worker waiting long enough to sleep, while the same number
of very short tasks completes before a second worker starts.

## Second pass, fixed before measurement

Use independent Rayon synthetic primitives. Change mean service, task
count, order of the expensive tasks and time for workers to become idle.
Compare equal weights to unequal weights at fixed total service. The
coordinator's preceding idle interval is outside the charged fork. Measure
worker arrival, gap, return after last task, per-worker active time, and
coordinator time off CPU. Pool construction and caller dispatch remain
separate. Keep data from independent processes.

Use measured task service and topology to interpolate primitive durations.
Use ordered task weights for steal simulation. Exclude thread counts or
stages with missing topology. Test the resulting projector against fresh
synthetic controls at 2 and 32 µs/task and unseen task counts 7, 13, 20.
Compare both passes on those controls, including full tails, and retain
the revision only if pooled multithreaded median absolute error improves.
The additional duplicate teardown increment, where used, must come only
from the generated width controls and must exclude local destructor cost.
