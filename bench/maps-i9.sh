#!/usr/bin/env bash
# bench-maps-i9: the registered run of maps read in place by default against the published 1.7.1,
# through the Python package on the i9-10900K. bench/maps-i9/REGISTRATION.md says what it measures and
# how it is judged; limits.json beside it holds the cases, counts and limits.
# One new directory per attempt under target/maps-i9/, one tarball back.
# Exit 0: there is a verdict, good or bad: read outcome.txt. Exit 1: void or incomplete, none.
#   SMOKE=1 bash bench/maps-i9.sh   the same path on any machine, one round, 1 and 4 threads; never
#                                   evidence. SMOKE_ONLY="late dup" keeps the cases that match.
set -euo pipefail
SMOKE=${SMOKE:-0}
export RUSTUP_TOOLCHAIN=1.99.1
export PATH=$PATH:$HOME/.local/bin:$HOME/.cargo/bin  # where uv is, if the queue's PATH lacks it
CONTROL=05e15a7            # v1.7.1, whose wheel is on PyPI
H=$PWD/bench/maps-i9
W=$PWD/target/maps-i9
mkdir -p "$W"
O=$W/$(date -u +%Y%m%dT%H%M%SZ)
mkdir "$O"
B=$W/build-$(basename "$O")
mkdir -p "$B/work/made"

exec 3>&1 4>&2
exec > >(tee -a "$O/console.log") 2>&1
logger=$!
finish() {
  rc=$?
  [[ -s $O/outcome.txt ]] || echo "INCOMPLETE (exit $rc)" > "$O/outcome.txt"
  rm -rf "$B" || true
  exec 1>&3 2>&4
  wait "$logger" || rc=1
  bash bench/bundle.sh "$O" || rc=1
  exit "$rc"
}
trap finish EXIT
void() { echo "VOID: $*" | tee "$O/outcome.txt"; exit 1; }
stage() { echo "== $(date -u +%H:%M:%SZ) $* (load $(cut -d' ' -f1-3 /proc/loadavg))"; }

# 1. the pin: the code that would ship, and nothing else, on a clean checkout
stage "bench-maps-i9 at $(git rev-parse HEAD) (smoke=$SMOKE)"
git rev-parse HEAD > "$O/commit.txt"
[[ -z $(git status --porcelain) ]] || void "the checkout has local changes"
while read -r hash path; do
  [[ $(git rev-parse "HEAD:$path") == "$hash" ]] || void "$path is not the reviewed code"
done < "$H/code.txt"
cp "$H"/{code.txt,limits.json,requirements.txt} "$O/"
(cd "$H/data" && sha256sum --quiet -c SHA256SUMS) || void "an input has changed"

# 2. the machine
if ((SMOKE)); then
  CPUS=() RUN=(--rounds 1 --threads "1,4")
  # shellcheck disable=SC2206
  [[ -z ${SMOKE_ONLY:-} ]] || RUN+=(--only $SMOKE_ONLY)
else
  RUN=()
  grep -q 'i9-10900K' /proc/cpuinfo || void "this is not the registered i9-10900K"
  # one logical CPU on each of the first eight physical cores, so 8 threads never share a core
  list=$(lscpu -p=CPU,CORE | grep -v '^#' | sort -t, -k2,2n -k1,1n | awk -F, '!s[$2]++ {print $1}' | head -8 | paste -sd,)
  [[ $(tr , '\n' <<< "$list" | wc -l) == 8 ]] || void "could not choose eight physical cores (got $list)"
  CPUS=(--cpus "$list")
fi
echo "cpus: ${CPUS[*]:-all}" | tee "$O/cpus.txt"
command -v uv > /dev/null || void "uv is not installed"
[[ $(rustc -V) == 'rustc 1.99.1 '* ]] || void "rustc 1.99.1 is not installed (rustup toolchain install 1.99.1)"
{ rustc -vV; cargo -V; uv --version; python3 -V; } > "$O/toolchain.txt"
lscpu > "$O/lscpu.txt"
{ uname -a; uptime; free -m; cat /sys/devices/system/cpu/cpu*/cpufreq/scaling_governor | sort | uniq -c
  cat /sys/devices/system/cpu/intel_pstate/no_turbo /sys/kernel/mm/transparent_hugepage/enabled; } > "$O/machine.txt" 2>&1 || true

# 3. Both builds use the toolchain's own flags and linker: an empty CARGO_ENCODED_RUSTFLAGS overrides the
# rustflags of every configuration file. Any other setting there that could reach a build voids.
unset RUSTFLAGS RUSTC RUSTC_WRAPPER RUSTC_WORKSPACE_WRAPPER RUSTC_BOOTSTRAP CARGO_INCREMENTAL
for v in $(compgen -e | grep -E '^(CARGO_(BUILD|PROFILE|TARGET|UNSTABLE)_|MATURIN_|UV_|PIP_|((TARGET|HOST)_)?(CC|CXX|CFLAGS|CXXFLAGS)(_|$))' | grep -vE '^UV_(CACHE_DIR|PYTHON_INSTALL_DIR|SYSTEM_CERTS)$' || true); do unset "$v"; done
export CARGO_ENCODED_RUSTFLAGS='' CARGO_TARGET_X86_64_UNKNOWN_LINUX_GNU_LINKER=cc UV_NO_CONFIG=1
command -v cc > /dev/null || void "cc is not installed"
python3 -I - "$PWD" "${CARGO_HOME:-$HOME/.cargo}" > "$O/cargo-config.txt" << 'PY' || void "the cargo configuration may change the code generated (cargo-config.txt)"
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

# 4. three environments alike but for polars-genson: the published wheel, 1.7.1 built here, this code
stage "environments and builds"
for e in pub ctl new; do
  uv venv -q --python 3.13 "$B/$e" || void "no environment for $e"
  uv pip install -q --python "$B/$e/bin/python" --require-hashes --only-binary :all: -r "$H/requirements.txt" || void "the packages of $e were not installed"
done
build() { # <environment> <commit>
  git archive --prefix="src-$1/" "$2" -- . ':!bench/maps-i9/data' | tar -x -C "$B"
  (cd "$B/src-$1/polars-genson-py" && uvx -q maturin==1.17.3 build -q --release --locked --compatibility linux \
    -i "$B/$1/bin/python" --target-dir "$B/cargo-$1" -o "$B/wheel-$1") &> "$O/build-$1.log" || return 1
  uv pip install -q --python "$B/$1/bin/python" --no-deps --reinstall "$B/wheel-$1"/*.whl
}
# each in a new target directory of its own: cargo takes one's crates for the other's in a shared one
build ctl "$CONTROL" || void "1.7.1 did not build (build-ctl.log)"
build new HEAD || void "this code did not build (build-new.log)"
for e in pub ctl new; do
  uv pip freeze -q --python "$B/$e/bin/python" | sed 's/ @ .*/ (built here)/' > "$O/packages-$e.txt"
  sha256sum "$B/$e"/lib/python*/site-packages/polars_genson/_polars_genson*.so | sed "s#  .*#  $e#"
done | tee "$O/binaries.sha256"
[[ $(cut -d' ' -f1 "$O/binaries.sha256" | sort -u | wc -l) == 3 ]] || void "two of the three builds are one"

stage "inputs"
"$B/pub/bin/python" -I "$H/rows.py" "$H/data" "$B/work/made" || void "the inputs were not written"
(cd "$B/work/made" && sha256sum -- *.parquet) > "$O/made.sha256"
# by name, not line by line: the order of *.parquet depends on the locale
diff <(LC_ALL=C sort "$H/made.sha256") <(LC_ALL=C sort "$O/made.sha256") || void "the generated inputs differ from the registered ones"

# 5. each build once on one case, with this command, before the attempt begins
measure() { # <out> [arguments]
  "$B/pub/bin/python" -I "$H/run.py" measure "pub=$B/pub/bin/python" "ctl=$B/ctl/bin/python" "new=$B/new/bin/python" \
    "${CPUS[@]}" --work "$B/work" --out "$@"
}
stage "rehearsal"
mkdir "$B/try"
measure "$B/try" --rounds 1 --threads 1 --only wd/tail-1/labels || void "the rehearsal did not finish"
((SMOKE)) || { stage "settling"; sleep 60; }

# 6. the attempt begins here. A process that dies ends the measuring, and the judge says what it means.
stage "measure"
measure "$O" "${RUN[@]}" || echo "measuring stopped early"
uptime | tee "$O/uptime-end.txt"

stage "judge"
"$B/pub/bin/python" -I "$H/run.py" judge "$O" "${RUN[@]}" | tee "$O/report.txt" \
  || { tail -1 "$O/report.txt" > "$O/outcome.txt"; exit 1; }
{ ((!SMOKE)) || printf 'SMOKE, not evidence: '; tail -1 "$O/report.txt"; } | tee "$O/outcome.txt"
