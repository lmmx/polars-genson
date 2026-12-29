# Independent control audit

A separate implementation checked all 36 scanner processes, 72
calibration cells, price derivation, 270 last-call parser captures,
4,320 tasks, both probes, input digests, randomized orders and
conditional forecasts through `22ae16b`. It also verified all 16,632
same-file and rare bare calls and the 588 task-clock sessions. No
gate discrepancy was found. The fixed-work contrast passes on
dispersion per requested unit and loss. Slot error improved from
30.301 to 23.409 µs (22.74%). The duration control scored 31.452 µs.
Row-stage error fell from 6.71% to 4.19%. All methods condition on
the same observed total task time for each parser case.

## Sensitivity after the check

* Fixed wins 15/30 slot errors. For the 12 cases with mean task
  time at most 64 µs, median slot error worsens from 7.06 to 12.29
  µs. For the 18 longer ones it moves from 107.84 to 37.68 µs.
  The 28 cases in common support move from 23.96 to 20.59 µs.
* Full last blocks improve from 40.80 to 18.79 µs. Short last
  blocks improve from 26.12 to 24.43 µs. A trim of 12 keeps most
  of a long block. Coverage at small fractional tails is thin.
* Leaving out each parser round improves the median every time, but
  meets the 20% hurdle only five times in nine. P90 slot error
  worsens from 234.50 to 297.51 µs. P90 row error rises from 12.52%
  to 18.65%.
* With prices estimated separately by within-pair execution order,
  fixed-work slot loss still exceeds the elapsed control in both
  orders on long 4T scans. Parser median slot error becomes 16.90
  µs with fixed-first rates and 36.47 µs with duration-first rates.
  Keep the full counterbalanced table and original domain.

These are sensitivity checks on spent controls. They support a narrow
trial with an independent lock. No 4T accuracy claim follows from them.
