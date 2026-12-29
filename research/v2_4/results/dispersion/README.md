# Fixed work versus fixed duration

The [worker clocks](../noise/README.md) suggested a specific problem
with a fork simulation. The previous synthetic task held elapsed time
constant. An assigned row block has to finish a particular amount of
work. These conditions are observably different on this guest.

## Independent primitive

The [protocol](protocol.md) and [Rust probe](scan.rs) preceded
collection. Both treatments scan the same numeric fields. One stops
after the assigned number of scans. The other uses a matched elapsed
budget per task, calibrated on preceding pilot forks in the same
process. Keep the same clocks, Rayon indexed collect and allocation
policy. One warm installation per call, idle opportunity outside the
fork, 4P tasks. Counterbalance treatment order over 12 fresh processes
per pool. Compare six sizes, two final-task fractions and 1/2/4T.
Include all 864 treatment forks plus 252 pilots.

Long means both treatments exceed the previous 64 µs ceiling. Use
full-sized final tasks, 4T. Values below are medians over the three
qualifying sizes after taking medians over processes.

| Measurement | Fixed scans | Matched elapsed |
|---|---:|---:|
| CPU variability per requested unit within fork | 32.11% | 0.10% |
| CPU variability per completed scan within fork | 32.11% | 25.31% |
| Completed / requested iterations | 100% | 68.8% |
| Mean task time | 992 µs | 754 µs |
| Row fork wall less marked work / 4 | 417 µs | 63 µs |

The elapsed mode suppresses variation by allowing different amounts
of work. The actual mean task times also differ. The comparison
above does not by itself establish the causal size of an imbalance
penalty at equal mean duration. Each table uses **its own** measured
time axis. The parser check compares both at the same worker demand.

[Raw primitive](scans.json.gz) · [Prices](tables.json) · [Conditional estimates](schedule_loss.py)

## Independent parsing checks

The formulae, price tables and input definitions were committed at
`9606867`, before any parser observations. Three independent flat
families, five block lengths and two final-block trims give 30 cases.
Nine randomized processes each supply a separate final capture.
The observer sees the same program as the original scheduler study.
All three schedules receive the same *measured aggregate worker
time* and nominal row weights to isolate the scheduler test.

| 4T median absolute errors | Previous | Wider duration | Fixed work |
|---|---:|---:|---:|
| Slot loss in µs | 30.30 | 31.45 | 23.41 |
| Stage span in percent | 6.71 | 7.37 | 4.19 |
| Slot loss, numeric | 20.22 | 15.38 | 11.04 |
| Slot loss, rotated | 39.56 | 44.59 | 22.11 |
| Slot loss, mixed | 67.55 | 75.77 | 29.86 |

Slot error improved 22.74% versus the previous schedule. All 30 cases
used the fixed-work table. The duration control retained the previous
schedule in two cases outside support. The registered gate for trying
a single-fork 4T model passes. [Independent review](review.md) identified
order sensitivity, regressions on short calls and worse P90. These
observations are development evidence. Only a [new split](../row_fork/protocol.md)
can support end-to-end claims.

[Parser captures](parser.json.gz) · [Conditional scores](transfer.json)

## Reproduce

Use the C dependencies. Raw replay requires no binary build or input
sources. The following commands verify prices and the transfer check.

```sh
python scan_book.py
python transfer_test.py
```

The historical capture sequence in this directory used a shared
absolute CARGO_TARGET_DIR and the old schedule24 observer. In a
fresh destination only, build with `python build_scan.py`, then
run `python acquisition.py collect`, `python scan_book.py price`,
and after fixing the controls run `python transfer_test.py collect`.
Each step preserves raw observations and refuses an existing output.
