#!/usr/bin/env bash
# First argument is the base directory of the plain builds. Second is
# the bin/valgrind of the private trace installation. Third is an output
# directory for the receipts. Use Linux x86-64 and the pinned probes.
set -eu -o pipefail
q=$1
vg=$2
out=$3
shift 3
mkdir -p "$out"
for rev in "$@"; do
    stem=$out/$rev
    test ! -e "$stem.cg"
    test ! -e "$stem.br"
    test ! -e "$stem.cg.xz"
    test ! -e "$stem.br.xz"
    sha256sum "$q/plain-$rev" | cut -d' ' -f1 > "$stem.sha256"
    nm -CS "$q/plain-$rev" | grep -F "summary::Reading>>::value" | grep "::value$" > "$stem.nm"
    env -u GENSON_PARALLEL -u GENSON_STREAM_DECODE -u VALGRIND_LIB GENSON_IN_PLACE=1 \
      taskset -c "$CPUS" "$vg" --tool=callgrind --cache-sim=yes --branch-sim=yes \
      --collect-atstart=no '--toggle-collect=*infer_window*' --dump-instr=yes \
      --compress-pos=no --collect-jumps=yes --callgrind-out-file="$stem.cg" \
      "$q/plain-$rev" "$q/inputs/mixed.ndjson" row default_ndjson 1 cg 500 \
      9>"$stem.br" >"$stem.json" 2>"$stem.log"
    grep '^summary:' "$stem.cg"
    xz -2 "$stem.cg" "$stem.br" "$stem.log"
done
