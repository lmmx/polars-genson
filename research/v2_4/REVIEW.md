# Independent review

## Before the freeze

The merge and scheduling inquiries ran independently in separate worktrees
at fa70da6. The merged research checkpoints on this branch are 4b56d9d,
100fd90, c66eb9f and 477db7c for merge, and ed8dc10, 764878a and 49f1645
for scheduling. The initial scheduler failure and the pre-verification
predictions are retained. Reconciliation e0595c5 preceded composition.

A separate reviewer inspected stage coverage against the shipped source,
then reviewed the integrated implementation and reconstructed prices
from the 23 independent controls. They checked the six development
forecasts and conservation against 20 applicable full-anchor control
replays. They found no dependence on target durations. The following
findings drove changes before d307ac8.

| Finding | Check or repair |
|---|---|
| Both recorders can omit the same phase | Independent stage and task inventory per route |
| Empty markers can look like useful service | Explicit empty extraction, non-route and nested normalization states |
| Dropped forced census could authorize zero tasks | Census required, task count matched against distinct roots |
| Work can move between chunks while preserving totals | Compare full ordered weights and conform batch lengths |
| Exact 5% ratios can cross the gate in floating point | Inclusive tie checks within 1e-10 percentage points |
| Output sentinels and incomplete legacy Arrow hashes | Require typed hash fields, full IPC witness, separate parity runs |
| Calibration/driver or uncommitted trace drift | Digest checks at lock, replay and measurement |
| Overconfident covariance on different layouts | Share coordination error only for like task geometry, and service error for matching control sets |

The 21-row native integration test separately caught fixed scalar
seeding. The revised model uses direct block contrasts. All 41 tests
passed with the native witnesses present before freeze.

Remaining limits include imperfect frequency coverage after escalation,
the possibility of different worker readiness between whole stages,
imperfect dependence assumptions in ratio intervals and non-negligible
short-call variation. The hardware and software assumptions are pinned
to this experiment. No claim of machine portability or proof of
semantic equivalence follows from these checks.

## Independent reconstruction after split A

A separate reviewer loaded commit 9bf1e79 with Git and standard-library
code independent of the scoring implementation. They verified the 156
hashes, four binary identities, the 27 trace digests at the prediction
commit, all 2,673 native samples and the 1,944 retained observations.
They reproduced every aggregate median, all interval hit counts, decision
coverage, the four abstained ties, one wrong GO, six sign reversals,
seven changes of band, 81 recorder comparisons and 36 same-P pair checks.
No scoring discrepancy was found. The reviewer noted that 2.4 improved
the absolute error of 17, 18, 18, 17 and 17 of 27 arms on the five
endpoints respectively, and 24/36 delta magnitudes. The public subset
regressed on 1T wall and 4T scaling. This is a review of receipts and
implementation, not another timing campaign.

The same reviewer independently reconstructed all 207 intervals and
checked 603 nonempty stage budgets and idle identities. Median error
across the 13 within-source medians for 2.4 was 9.47/8.83/8.20% wall
and 2.76/10.65% scale against 17.49/19.64/12.96% and 6.11/10.67%.
The 4T scale improvement nearly disappears with equal source weights.
Across the seven mechanism medians, magnitude error worsened from
11.57 to 13.06 points. These are sensitivity checks after scoring.
