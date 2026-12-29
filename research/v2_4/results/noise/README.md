# What the bare times cannot identify

These [registered controls](protocol.md) followed the [C score](../key_service/REPORT.md).
They never revise that score. The [independent review](../dispersion/review.md)
checked all calls, raw job order, inputs, outputs and binary identities.

## How often can nothing look like an effect?

Two labels run the **same physical file** through the same bare binary
at the same P in separate processes. A third uses C's rare key rotation.
Run all six orders twice per source and P, randomizing source order
within each round. Of 16,632 calls, drop three of 11 per process for
summaries only. Compare each label with the common base by the ratio of
pooled medians. Each triplet of rounds has 24 retained calls per arm,
matching the validation sample size. The 168 estimates share 14 sources.
The pooled column uses all 96 retained calls per arm and P.

| Label | Outside ±5%, triplets | Pooled outside | Median absolute triplet delta | Median within-cell triplet IQR | Sign changes |
|---|---:|---:|---:|---:|---:|
| Same file | 72/168 | 12/42 | 4.01% | 6.80 pp | 31/42 |
| Rare change | 92/168 | 14/42 | 5.86% | 8.05 pp | 33/42 |

Sham crossings were 12/56 at 1T and 30/56 at both 2T and 4T.
Across the four triplets no cell stayed outside the band in one
direction, even with the real rare change. This demonstrates a
problem with treating one small measured difference as a stable
decision label. The controls do not prove absence of small effects,
supply a revised band, or identify each source of variability.

[Raw timings](same_file.json.gz) · [Comparison results](placebo.json)

## CPU time and worker occupancy

Use the scheduling peer's separate binary on each plain and rotated
C input. The original strings were round-tripped to UTF-8 lines
outside timing, with byte length, ordered digest, schema hash, thread
count, cap, stage visits, task index and contiguous row coverage
verified. Each of seven fresh processes per cell ran two warm-ups,
seven unmarked calls and one instrumented call. All 588 captures
are preserved, each with six enclosing stages and a single parse
fork. Zero tasks in the other stages still requires their visit.

For row span S, let C be summed thread CPU, W summed task elapsed on
workers and U the time union over all tasks. Each capture verifies

    S = C/P + (W−C)/P + (P×U−W)/P + (S−U)

CPU in these scopes includes runtime work. The second term includes
clock skew and off-CPU time. The third is unused worker capacity while
some tasks are executing. The fourth counts gaps with no marked task.
Time outside tasks can include coordination, waiting and other work.
These clocks cannot classify every sleep or identify hardware causes.

The table gives µs, medians across the seven processes and then 28
inputs. Marginal medians do not add. Forecast service is the 2.6
worker budget per worker. Forecast loss is the row span above it.
Measured loss is S − W/P.

| Row term | 1T | 2T | 4T |
|---|---:|---:|---:|
| Forecast service | 2,308 | 1,144 | 749 |
| CPU / P | 2,345 | 1,237 | 779 |
| (W − C) / P | 2.5 | 2.4 | 2.4 |
| Unused active slots / P | 0 | 32.8 | 83.4 |
| No marked task | 4.1 | 4.8 | 59.0 |
| Forecast loss | 0.3 | 11.1 | 64.9 |
| Measured loss | 4.1 | 46.5 | 149.8 |
| IQR of loss across identical calls | 0.6 | 61.6 | 101.4 |

At 4T measured loss exceeded forecast on 25/28 inputs by a median
85.57 µs over all inputs. Only 40/196 captures assigned four tasks
to every worker. In 15 captures one or more workers ran no marked
task. CPU time per row varied within a call, with a median coefficient
of variation of 4.4%, 8.5% and 25.8% at 1/2/4T. First launch and final
return at 4T took 14 and 44 µs. Uneven completion after each worker's
last task up to the global last finish cost another 51 µs per slot
on average within the median arm. The final marked call differed from
its own seven steady calls by a median +0.21% at 4T. This does not
exclude substantial observer effects for individual inputs.

For each matched round subtract the 1T error of each component times
the predicted T(P)/T(1) from its error at P. Divide by observed wall
at P. Here error is **observed minus forecast**, so positive indicates
missing time. Contributions sum to the normalized gap on every call.
Median 4T contributions were +5.95 pp from slots, +1.50 from service,
+0.10 off CPU and +2.58 elsewhere, with median total +13.59 pp.
At 2T service (+4.18) exceeded slots (+1.40). This separates two
failure mechanisms. The [next probe](../dispersion/README.md) tests
the 4T slot hypothesis without using either target time as a price.

[Raw clock records](clocks.json.gz) · [Per-case budgets](capacity.json)

Replay with the Python dependencies of C and complete Git history.

```sh
python placebo.py
python variation.py
python capacity.py
```

The optional collection path is the original C Parquet directory.
Collection requires the pinned native binaries and new destinations.
The compressed receipts are write-once.
