# Which work belongs to which stage?

Development only. Decisions below precede composition. The only historical
measurements used for a new forecast are the slice counters in the six
spent diagnostic traces. They are never validation inputs.

## Merge and finalization

At fixed interned dispatch the 30/90 r30 claims slices grow to 2,699 rows.
Distinct roots grow from 27/69 to 1,085, accepted states from 1,285/2,860
to 17,530 and skipped children from 258/676 to 12,222. Physical accumulator
nodes reach 14,144. A byte slope applied to merge projects 127.23M Ir.
Measured marginal contrasts on the census give 34.32M directly and the
high-slice structural ratio gives 34.27M against 34.21M. Keep the ratio
for both routes. The unanchored forced price undercounts the nested
development challenge by 73%. Charge DAG, expansion and output visits
separately. The claims write/rewrite projections move from 24.67/97.38M
to 11.92/39.55M against 11.77/38.06M. See [work prices](merge/prices.json)
and [census](receipts/development/r30_claims.json).

A zero outer force-task count can coexist with 1,021 Rayon property
tasks. The 286 outer jobs include 15,360 of 17,530 absorbed states.
The priced property share of 81.8% agrees with the isolated 1T marker
(82.0% Ir, 82.1% service). Use the outer groups for scheduling, letting
the parent own nested work. Never add property work to force service.

## Changing row population inside the same route

The historical claims row residual is +10.79% and glue +272.21%.
The [arena contrast](arena.py) holds input strings, first distinct order,
dispatch and final schema constant, changing only placement among blocks.
Interleaving one-field rows raises 1T worker-local table entries from
408 to 1,560, row Ir from 2.27 to 4.18M and glue from 82 to 207k. Merge
moves by only 31k. Counts are summed over states, objects, keys and
cached joins. The 1 and 9-field controls imply 1,615/96 Ir per added
entry for construction/cleanup. The two nested contrasts disagree by
0.66/2.33% on construction and 1.05/10.02% on cleanup. This is an
aggregate contrast, not identification of each individual table cost.
See [raw probes](receipts/arena.json).

Scale the remaining row work by bytes after subtracting that part from
the high anchor. Keep remaining inference glue fixed and use the
differential law for remaining pipeline glue, which assembles references.
Account for changes in local population again at each P. Normalize the
same component out of probe stretch first. Reject negative remaining
row demand as unsupported. Cap cleanup at observed glue and disclose
saturation. The claims estimate becomes 473.4M rows against 471.8M,
while 1.53M glue remains low against 1.99M. No recovery term from the
residual. These counts do not determine achievable overlap.

## Scheduling and task boundaries

On r30 sites the structural forecast is 21.31M merge Ir against 21.24M.
There are 148 distinct pre-force states but three admitted. One paid
force task per pre-force state, 27 barrier-separated groups and 145
duplicate retirements. Unifying the groups by increasing the chunk cap
changes 4T median from 2.734 to 1.564 ms while 1T moves from 3.205 to
3.318 ms. The isolated teardown difference is only 65 µs. Suppressing
nested equality scans does not explain the gap. Price only incremental
remote teardown, and only for the forced route. The residual arises in
worker arrival, poorly filled groups and join tails. See the matched
[experiments](schedule/EXPERIMENT.md). Do not use one uniform 25 µs fork
price. Pool construction precedes timing. Charge warmed install once.

Use measured 1T stage service and separate only the share inside tasks.
Subtract primitive 1T fork cost from the outside-task budget before
charging the target fork. For unforced property jobs the marker includes
the whole group, so remove that cost from the group budget instead.
Native work is interval union per worker. Caller idle capacity is a
diagnostic, never another cost. Steering from target times, task durations
or realized worker assignments is prohibited.

## Coverage and transfer limits

The inventory requires ordered visits, an independent read plan and
census, exact task counts and partition conservation. Empty extraction
has a marker cost and zero useful work. Unsplit reads are serial work.
Normalization belongs to decode. Re-encoding a slice destroys the
physical read layout, so use the original column and stop after one
downstream row, retaining only the read instructions. The new native
read boundary matches Callgrind. Serial finalization prices are strongly
size dependent (rewrite 0.12–1.32 ns/Ir in controls). Use the median of
the nearest three log-work controls for these short stages. Keep
different row algorithms and forced vs unforced merges separate.
No validation times or identities are used for pricing.
