# Raw baseline receipts (checkpoint 1 state, 475403e)

`callgrind_baseline_475403e.tar.xz` holds the raw Callgrind outputs behind
`baseline_ladder_cg.json`, `baseline_e2e_and_cold_pipe.json` and `primitive_costs.json`
(`cg.{ladder|e2e.avro0|e2e.avro1|cold_pipe}.<corpus>.out`, collected with
`RAYON_NUM_THREADS=1 valgrind --tool=callgrind --collect-atstart=no --toggle-collect=*on_the_pool*`).

Binaries that produced them (built from 475403e, feature `finalise-bench`):

| binary | sha256 |
|---|---|
| `/tmp/ps5-target-cg/release/examples/finalise_bench` (debug line tables) | `a24bb5edebec0787c1b7fbd468d209b4997a8d4eec26403e5738777d62abdcff` |
| `/tmp/ps5-target-alloc/release/examples/finalise_bench` (alloc-stats) | `27a896b2bfa6a27ea7bdf0d0e712980eda1bdb980eb362a6577adf072451cbeb` |

Re-annotate with `callgrind_annotate --inclusive=yes cg.ladder.<corpus>.out`.
