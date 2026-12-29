# Inspecting all four studies

Save [cfar-explorer.html](cfar-explorer.html) and open the file locally.
It contains no external dependencies. The four views keep each score
attached to its own reference model, sources and measurement blocks.
The initial view shows the broad 2.5.0 transfer study. Use the split
buttons to see the three other studies. The top cards always describe
the full split. The list and CSV export reflect your filters.

* **Paired changes** shows signed time deltas, individual block
  changes, prediction bounds, prior error and calls. Choose Wrong
  actions on A and D to inspect the false GO and STOP. Choose Near
  ties or Sign changed to see how borderline comparisons behaved.
* **Wall and scaling** covers all arms, including those without a
  matching intervention. Each table shows the base and current
  predictions and measured times. A stage expands to the projected
  wall contribution, instructions in millions (Ir), task count and
  number of scheduled groups. Covered zero denotes a measured visit
  with zero useful work. Serial work can exist with zero tasks.
* **Post-score control** appears on the 19 D comparisons selected
  for a separate experiment. Those ratios use plain as the base.
  They never replace the blind measurements.

## Rebuild from the repository

Python 3.12 and the standard library suffice. The builder checks input
digests, coverage, stage and call sums, errors, interval nesting, pair
identities and promotion gates. The embedded data are a reduced view
of the official JSON. Use the original experiments for a full audit.

```sh
python viewer.py --out /tmp/cfar-check.html
cmp cfar-explorer.html /tmp/cfar-check.html
python check_transfer.py
```

Optional `node verify.cjs` uses Playwright and a local Chromium binary
(set CHROMIUM if needed). It checks all 354 pair cells, 925 endpoint
records and 19 pool comparisons, filters, layout at six widths, CSV
export and lack of network calls. No server or remote session is needed.
