# The registered i9 run of the storage-organisation candidate

Written before any physical data. This binds [PHYSICAL-QUALIFICATION-REGISTRATION.md](PHYSICAL-QUALIFICATION-REGISTRATION.md)
(CP10, `b1cc48c`) to one machine and one attempt. Its steps, commands, sample counts, gates and
checker are used unchanged. The candidate (`a0a1c39`, `genson-core` tree `9c206f44`), `Cargo.lock`,
both frozen gate files and every earlier receipt are untouched.

| | |
| :--- | :--- |
| Recipe | `bench-storage-org-i9` (`bench/storage-org-i9.sh`) |
| Pin | the commit `ready/bench-storage-org-i9` names: this file's own commit |
| Queue row | `bench/workstation-queue.txt` on master, branch `claude/project-thread-g3wph5` |
| Machine | Intel Core i9-10900K, 10 cores / 20 threads, one homogeneous `cpu` PMU |
| Attempts | one, through the shared workstation queue and its machine lock. It begins when step A begins: a void before that has measured nothing and does not use it, and may be signalled again from a new commit with the same recipe files |
| Expected | about 25 minutes, 45 at most (six builds about 5, parity 2, panels about 18) |
| Evidence | `storage-org-i9/<stamp>.tar.gz` and `receipts/bench-storage-org-i9/` on the `evidence` branch |

## What this machine fixes

- **CPUs.** The 10900K is not a hybrid part. The run is held to one logical CPU on each of the first
  eight physical cores, so 8T never shares a core.
- **Toolchain.** Rust 1.99.1, which the workstation has. The earlier off-i9 receipts used 1.100.0, so
  instruction counts are compared within this run, never against them.
- **Counters.** The packet's six events. They are probed on the registered CPUs before anything is
  built, then rehearsed 160 times with the packet's own command on `real_prune_sensors`, the shortest
  workload. An event that goes uncounted in either is a void before step A. One that first goes
  uncounted later stops the run as incomplete. **On 30 December the workstation had
  `kernel.perf_event_paranoid` at 4, which allows no counting, so its owner has to lower it first.**
- **Multiplexing.** With the NMI watchdog on, the six events may not all fit the counters at once and
  perf then scales its counts. The rehearsal keeps each count's enabled share.
- **Valgrind.** The system's, or else Ubuntu's own package unpacked under `target/`.
- **Builds.** Six binaries from an empty target directory of the attempt's own.

## Known departures and limits, fixed before the data

1. **Governor.** The packet asks for `performance`. The workstation runs `powersave` under
   `intel_pstate` with turbo on, as all its published runs do, and changing it would alter the
   conditions of other repositories' queued runs. It is recorded, not changed. The comparisons are
   within one balanced schedule, and the packet's 5% spread gate still applies.
2. **PMU scope.** `perf stat` counts the whole process: loading the workload, a warm-up and five
   rounds. The Callgrind counts cover the measured window alone. Loading dilutes the PMU
   reductions. Estimated by Callgrind over the whole process, the smallest fast-path reductions
   become -50.7% against `Org 0a` (`p2_ho_wide_550_late_drift`) and -40.9% against `Org 0b`
   (`p2_ho_wide_650_stable`), against gates of -30% and -20%. Loading also softens the +2% overhead
   gate, by at most a tenth on the two giant workloads. The gates stay as they are.
3. **The heap gate stays open.** `G_P2_2` limits `p2_ho_giant_mixed_union_16` to `1.05x` `Org 0a`'s
   4T peak live heap, and the off-i9 receipt has `1.36x`. The checker tests this workload against
   `Org 0b` and only prints the ratio to `Org 0a`, so a pass here does **not** clear `G_P2_2`.
4. **That heap cell is one sample of a varying quantity.** Its peak depends on which giant rows are
   decoded at the same moment. Off the i9 (4 vCPUs, 60 processes for each organisation in each
   pairing), the medians were 18.57 MB for `Org 3` and 18.58 MB for `Org 0a` (`1.00x`), with single
   samples from 13.9 to 20.8 MB. The receipt's 13.63 MB for `Org 0a` is at the low end of that. About
   3% of single-sample pairs broke `1.05x` by chance, and one smoke run of this recipe did (`1.16x`
   against `Org 0b`). The checker still decides on the packet's single sample. The run also records
   60 samples each for `Org 0a`, `0b` and `3`, gating nothing, as evidence for resolving `G_P2_2`.

## Reading the result

Read `outcome.txt`. Exit 0 means there is a verdict, not that it is a pass.

- **Void or incomplete** (exit 1): no verdict.
- **`FAIL_CLOSED`:** the candidate is not physically qualified. This includes a failed parity suite
  and any output that differs between organisations. No gate is relaxed and no cell is rerun to
  change it.
- **`PASS_PHYSICAL_QUALIFICATION`:** earns the minimal opt-in integration behind
  `--features storage-org`. Defaults stay `["dag-typed-ir"]` until the heap gate is resolved.

## Signals

1. **`f6efd23f`, 30 December 2026, 19:40 UTC: void before any build.** The recipe refused every
   `rustflags` entry in the user's cargo configuration. The only one in the
   workstation's `config.toml` is `-C link-arg=-fuse-ld=mold` (with `linker = "clang"`), which chooses
   a linker. Nothing was built, counted or timed, so the attempt was not used
   (`receipts/bench-storage-org-i9/20261230T194058Z-f6efd23f7906`).
2. **This commit.** Two changes to `bench/storage-org-i9.sh`, made with no data seen. They depart from
   "the same recipe files" above. The candidate, commands, counts, gates and checker are as registered.
   - **Builds.** The user's `rustflags` and linker are now overridden, so all six binaries use the
     toolchain's own flags and `cc`, as in the off-i9 checks. The build and target settings
     of every configuration file cargo would read are recorded, and any setting that is neither
     overridden nor known not to reach a build still voids. Environment variables that could change a
     build or genson's own run-time switches are cleared.
   - **Callgrind rehearsal.** The registered Callgrind command runs once on each of the two binaries it
     will count, before step A. A count of nothing is a void there, not a stop in step B.

   The workstation's owner reports that the counters are now open, and i9 runs from 14:03 UTC recorded
   `perf_event_paranoid` 0. The recipe checks it again.
