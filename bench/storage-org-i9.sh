#!/usr/bin/env bash
# bench-storage-org-i9: the one registered physical qualification run of Org 3 (DynColOnePass,
# feature storage-org, off by default) against Org 0a and Org 0b on the i9-10900K. It runs
# PHYSICAL-QUALIFICATION-REGISTRATION.md's steps A to E unchanged; what it fixes for this machine
# is in research/storage_organisations/I9-RUN-REGISTRATION.md. It decides opt-in integration only,
# never a default.
# One new directory per attempt under target/storage-org-i9/, one tarball back.
# Exit 0: there is a verdict, pass or fail: read outcome.txt. Exit 1: void or incomplete, none.
#   SMOKE=1 bash bench/storage-org-i9.sh   the same path off the i9, at the smallest balanced
#                                          scale, with no PMU; never evidence.
set -euo pipefail
SMOKE=${SMOKE:-0}
export RUSTUP_TOOLCHAIN=1.99.1
CORE_TREE=9c206f44f73b0bbea91a9e86e7304d6d3eb37bda
AUDITED=a0a1c3934da00644cdc1f886ccea00dd0b9bba86
R=research/storage_organisations

W=$PWD/target/storage-org-i9
mkdir -p "$W"
O=$W/$(date -u +%Y%m%dT%H%M%SZ)
mkdir "$O"
B=$W/build-$(basename "$O")
mkdir -p "$B/bin"

exec 3>&1 4>&2
exec > >(tee -a "$O/console.log") 2>&1
logger=$!
finish() {
  rc=$?
  [[ -s $O/outcome.txt ]] || echo "INCOMPLETE (exit $rc)" > "$O/outcome.txt"
  rm -rf "$B"
  exec 1>&3 2>&4
  wait "$logger" || rc=1
  bash bench/bundle.sh "$O" || rc=1
  exit "$rc"
}
trap finish EXIT
void() { echo "VOID: $*" | tee "$O/outcome.txt"; exit 1; }
fail() { echo "FAIL_CLOSED: $*" | tee "$O/outcome.txt"; exit 0; }  # a verdict on the candidate
stage() { echo "== $(date -u +%H:%M:%SZ) $* (load $(cut -d' ' -f1-3 /proc/loadavg))"; }

stage "bench-storage-org-i9 at $(git rev-parse HEAD) (smoke=$SMOKE)"
git rev-parse HEAD > "$O/commit.txt"

# 1. the pin: the audited sources, the frozen gates and the lock, on a clean checkout
[[ -z $(git status --porcelain) ]] || void "the checkout has local changes"
[[ $(git rev-parse HEAD:genson-core) == "$CORE_TREE" ]] || void "genson-core is not the audited tree"
git diff --quiet "$AUDITED" -- genson-core Cargo.lock || void "genson-core or Cargo.lock differs from $AUDITED"
sha256sum -c - <<SUMS | tee "$O/frozen.txt" || void "a frozen file has changed"
ee5ea08249c487fd54df96fa2b6146e1242faf9e49fc20c28183ebc8f35d9136  $R/FROZEN-GATES.json
fb4223a36eb24d675717e98788d069f2da6f83e168297a0c3ef12d30af2ac9b4  $R/PHASE2-FROZEN-GATES.json
ef44e8a12a97f8b79bec371300dff97424721899665aa426ad3853893033e283  Cargo.lock
SUMS

# 2. the machine
[[ $(rustc -V) == 'rustc 1.99.1 '* ]] || void "rustc 1.99.1 is not installed (rustup toolchain install 1.99.1)"
{ rustc -vV; cargo -V; } > "$O/toolchain.txt"
# Every build uses the toolchain's own flags and linker, as in the off-i9 checks: an empty
# CARGO_ENCODED_RUSTFLAGS overrides the rustflags of every configuration file and CARGO_TARGET_*.
unset RUSTFLAGS RUSTC RUSTC_WRAPPER RUSTC_WORKSPACE_WRAPPER RUSTC_BOOTSTRAP CARGO_INCREMENTAL GENSON_PARALLEL GENSON_IN_PLACE
for v in $(compgen -e | grep -E '^(CARGO_(BUILD|PROFILE|TARGET|UNSTABLE)_|((TARGET|HOST)_)?(CC|CXX|CFLAGS|CXXFLAGS)(_|$))' || true); do unset "$v"; done
export CARGO_ENCODED_RUSTFLAGS='' CARGO_TARGET_X86_64_UNKNOWN_LINUX_GNU_LINKER=cc
command -v cc > /dev/null || void "cc is not installed"
# What those do not override voids: any configuration file cargo would read here may name only
# rustflags and a linker for a target, and settings that do not reach a build.
python3 -I - "$PWD" "${CARGO_HOME:-$HOME/.cargo}" > "$O/cargo-config.txt" <<'PY' || void "the cargo configuration may change the code generated (cargo-config.txt)"
import sys, tomllib
from pathlib import Path
here, home = Path(sys.argv[1]).resolve(), Path(sys.argv[2])
bad = []
for d in dict.fromkeys([*(p / ".cargo" for p in (here, *here.parents)), home]):
    for f in (d / "config", d / "config.toml"):
        try:
            text = f.read_text()
        except (FileNotFoundError, NotADirectoryError):
            continue
        c = tomllib.loads(text)  # shown without the sections that can hold a credential
        print(f"{f}:", {k: v if k in ("build", "target") else "(present, not shown)" for k, v in c.items()})
        bad += [f"{f}: {k}" for k in c.keys() - {"build", "target", "alias", "term", "net", "http", "registry", "registries", "cargo-new", "install"}]
        bad += [f"{f}: build.{k}" for k in c.get("build", {}).keys() - {"rustflags", "rustdocflags", "jobs", "target-dir"}]
        bad += [f"{f}: target.{t}.{k}" for t, v in c.get("target", {}).items() for k in v.keys() - {"rustflags", "linker"}]
print("# refused:", bad or "nothing")
sys.exit(bool(bad))
PY
lscpu > "$O/lscpu.txt"; lscpu -e > "$O/lscpu-e.txt" || true
cat /sys/devices/system/cpu/cpu*/cpufreq/scaling_governor 2>/dev/null | sort | uniq -c > "$O/governor.txt" || true
{ cat /sys/devices/system/cpu/intel_pstate/no_turbo; cat /proc/sys/kernel/nmi_watchdog; } > "$O/turbo-watchdog.txt" 2>/dev/null || true
cat /sys/kernel/mm/transparent_hugepage/enabled > "$O/thp.txt" 2>/dev/null || true
uptime > "$O/uptime-start.txt"

# valgrind for the 1T instruction counts: the system's, else Ubuntu's package unpacked under target/
if ! command -v valgrind > /dev/null; then
  (cd "$B" && apt-get download valgrind && dpkg-deb -x valgrind_*.deb vg) || void "valgrind is not installed and its package could not be fetched"
  export PATH=$B/vg/usr/bin:$PATH VALGRIND_LIB=$B/vg/usr/libexec/valgrind
fi
valgrind --tool=callgrind --callgrind-out-file=/dev/null true 2> "$O/valgrind-check.txt" || void "callgrind does not run here"
valgrind --version | tee "$O/valgrind-version.txt"

EV=cycles,instructions,branches,branch-misses,L1-dcache-load-misses,LLC-load-misses
if ((SMOKE)); then
  CPUS=""; WALL=(--outer-iters 4 --inner-rounds 1); WALL3=(--outer-iters 6 --inner-rounds 1); PMU=(--pmu-mode skip)
else
  grep -q 'i9-10900K' /proc/cpuinfo || void "this is not the registered i9-10900K"
  # one logical CPU on each of the first eight physical cores: homogeneous, no shared core at 8T
  CPUS=$(lscpu -p=CPU,CORE | grep -v '^#' | sort -t, -k2,2n -k1,1n | awk -F, '!s[$2]++ {print $1}' | head -8 | paste -sd,)
  [[ $(tr , '\n' <<<"$CPUS" | wc -l) == 8 ]] || void "could not choose eight physical cores (got $CPUS)"
  command -v perf > /dev/null || void "perf is not installed"
  paranoid=$(cat /proc/sys/kernel/perf_event_paranoid)
  ((paranoid <= 1)) || void "perf cannot count here (kernel.perf_event_paranoid $paranoid; try: sudo sysctl kernel.perf_event_paranoid=0)"
  { perf --version; echo "perf_event_paranoid $paranoid"; } | tee "$O/perf.txt"
  LC_ALL=C taskset -c "$CPUS" perf stat -x, -e "$EV" -o "$O/perf-check.csv" -- python3 -c 'sum(range(3_000_000))' \
    || void "perf stat failed on the registered events"
  ! grep -q '<not' "$O/perf-check.csv" || void "a registered PMU event is not counted: $(grep '<not' "$O/perf-check.csv" | tr '\n' ' ')"
  WALL=(--outer-iters 8 --inner-rounds 3); WALL3=(--outer-iters 6 --inner-rounds 4)
  PMU=(--pmu-mode required --pmu-outer-iters 4 --pmu-rounds 5)
fi
PIN=(); [[ -z $CPUS ]] || PIN=(--taskset-cpus "$CPUS")
echo "cpus: ${CPUS:-all}" | tee "$O/cpus.txt"

# 3. six clean builds, in a target directory of this attempt's own
stage "builds"
export CARGO_TARGET_DIR=$B/cargo
build() { # <name> <features>
  cargo build -q --release --locked -p genson-core --example storage_org_bench --features "$2" 2>> "$O/build.log" \
    || void "the build of $1 failed (build.log)"
  cp "$CARGO_TARGET_DIR/release/examples/storage_org_bench" "$B/bin/$1"
}
build bench_rel storage-org,record-avro
build bench_alloc storage-org,record-avro,alloc-stats
build unfeat_rel storage-org
build unfeat_alloc storage-org,alloc-stats
export CARGO_PROFILE_RELEASE_STRIP=none CARGO_PROFILE_RELEASE_DEBUG=1
build bench_cg storage-org,record-avro
build unfeat_cg storage-org
unset CARGO_PROFILE_RELEASE_STRIP CARGO_PROFILE_RELEASE_DEBUG
(cd "$B/bin" && sha256sum ./*) | tee "$O/binaries.sha256"

# The registered Callgrind command once on each binary it will count: a count of nothing would
# otherwise first show in step B.
stage "Callgrind rehearsal"
for b in bench_cg unfeat_cg; do
  valgrind --tool=callgrind --collect-atstart=no '--toggle-collect=*measured_window*' --callgrind-out-file="$B/$b.cg" \
    "$B/bin/$b" --mode callgrind --workload real_prune_sensors --org org3 --threads 1 > /dev/null 2>> "$O/callgrind-rehearsal.txt" \
    || void "the Callgrind rehearsal failed ($b)"
  ir=$(awk '/^summary:/ {print $2}' "$B/$b.cg"); echo "$b summary $ir" | tee -a "$O/callgrind-rehearsal.txt"
  [[ $ir =~ ^[1-9][0-9]*$ ]] || void "Callgrind counts nothing in $b"
done

# The registered PMU command on the shortest workload, where an event is likeliest to go uncounted:
# run_bench.py would stop on one only after most of a panel. The enabled share of each count is kept.
if ((!SMOKE)); then
  stage "PMU rehearsal"
  for t in 1 2 4 8; do for org in org0a org0b org1 org3; do for i in 1 2 3 4 5 6 7 8 9 10; do
    LC_ALL=C taskset -c "$CPUS" perf stat -x, -e "$EV" -o "$B/pmu.csv" -- \
      "$B/bin/bench_rel" --mode wall --workload real_prune_sensors --org "$org" --threads "$t" --rounds 5 > /dev/null \
      || void "the PMU rehearsal failed ($org, ${t}T)"
    sed "s/^/$org,$t,$i,/" "$B/pmu.csv" >> "$O/pmu-rehearsal.csv"
  done; done; done
  ! grep -q '<not' "$O/pmu-rehearsal.csv" \
    || void "a PMU event goes uncounted on the shortest workload (pmu-rehearsal.csv; try: sudo sysctl kernel.nmi_watchdog=0)"
fi

# 4. step A: parity, in the three feature sets, then every workload and organisation at 1/2/4/8T
stage "step A: parity suites"
for f in "--features storage-org,record-avro" "--features storage-org" "--no-default-features --features storage-org"; do
  # shellcheck disable=SC2086
  cargo test -q --no-run --locked -p genson-core --test storage_org_parity $f 2>> "$O/build.log" || void "a parity suite did not build ($f)"
  # shellcheck disable=SC2086
  cargo test -q --locked -p genson-core --test storage_org_parity $f 2>&1 | tee -a "$O/parity-tests.log" | grep -E '^test result|FAILED' \
    || fail "a parity suite failed ($f)"
done
stage "settling"; ((SMOKE)) || sleep 60
bench() {
  python3 "$R/run_bench.py" "$@" "${PIN[@]}" 2>&1 | tee -a "$O/bench.log" && return
  ! grep -qE 'VERIFY FAILED|HASH MISMATCH' "$O/bench.log" || fail "an output differs between organisations (bench.log)"
  echo "INCOMPLETE: run_bench.py stopped (bench.log)" | tee "$O/outcome.txt"; exit 1
}
stage "step A: verify"
bench --bench-rel "$B/bin/bench_rel" --splits train,heldout,p2_heldout,adverse --threads 1,2,4,8 --verify-only \
  --feature-label storage-org,record-avro --out "$O/verify_26x4t.json"

# 5. steps B, C and D: the measured panels
panel() { # <out name> <splits>
  bench --bench-rel "$B/bin/bench_rel" --bench-alloc "$B/bin/bench_alloc" --bench-cg "$B/bin/bench_cg" \
    --splits "$2" --orgs org0a,org0b,org1,org3 --threads 1,2,4,8 "${WALL[@]}" --skip-verify "${PMU[@]}" \
    --feature-label storage-org,record-avro --cg-dir "$O/cg/$1" --out "$O/$1.json"
}
stage "step B: p2_heldout"; panel p2_heldout p2_heldout
stage "step C: train and adverse"; panel train_adverse train,adverse
stage "step D: without record-avro"
bench --bench-rel "$B/bin/unfeat_rel" --bench-alloc "$B/bin/unfeat_alloc" --bench-cg "$B/bin/unfeat_cg" \
  --workloads p2_ho_wide_650_stable,real_labels_pq,real_x1818_l12_def --orgs org0a,org0b,org3 --threads 1,2,4,8 \
  "${WALL3[@]}" --skip-verify --pmu-mode skip --feature-label storage-org \
  --cg-dir "$O/cg/unfeatured" --out "$O/unfeatured.json"

# not a gate: the distribution behind the one heap cell the packet samples once
stage "heap distribution"
python3 bench/storage-org-heap.py "$B/bin/bench_alloc" "$O/heap-distribution.json" "$((SMOKE ? 12 : 60))" "$CPUS" 2>&1 \
  | tee "$O/heap-distribution.txt" || echo "heap distribution: not completed" | tee -a "$O/heap-distribution.txt"

# 6. step E: the frozen fail-closed checker decides
stage "step E: checker"
uptime > "$O/uptime-end.txt"
MODE=(--mode physical); ((!SMOKE)) || MODE=(--mode smoke --allow-missing-pmu)
python3 "$R/check_phys_qual.py" "${MODE[@]}" --verify "$O/verify_26x4t.json" --p2-heldout "$O/p2_heldout.json" \
  --train-adverse "$O/train_adverse.json" --unfeatured "$O/unfeatured.json" --out-json "$O/physical_verdict.json" \
  | tee "$O/checker.txt" || true
python3 -I - "$O/physical_verdict.json" "$SMOKE" <<'PY' | tee "$O/outcome.txt"
import json, sys
v = json.load(open(sys.argv[1]))
if v["completeness_errors"]:
    sys.exit("INCOMPLETE: " + v["completeness_errors"][0])
print(f"{'SMOKE, not evidence: ' if sys.argv[2] != '0' else ''}{v['verdict']}: "
      f"{len(v['gate_checks'])} checks, {len(v['deterministic_failures'])} deterministic and "
      f"{len(v['physical_wall_failures'])} physical failures")
PY
