#!/usr/bin/env bash
# Run from the repository root in a full checkout with the four source histories.
set -eu -o pipefail
export DIRECTSLOT_BASE=b07d875a PYTHONDONTWRITEBYTECODE=1
d=docs/journal/2026-12-29-directslot-reader
c=$d/current
held=docs/journal/2026-12-29-directslot-qualification
fresh=$(mktemp -d)
trap 'rm -rf -- "$fresh"' EXIT
compare() {
    local expected=$1
    shift
    "$@" | diff -u "$expected" -
}
rescore() {
    local source=$1
    local arm=$2
    local tmp=$fresh/$arm
    mkdir "$tmp"
    cp "$source/raw.jsonl" "$tmp/"
    python3 "$d/probe.py" "$tmp" "$arm" score >"$tmp/score.txt"
    for name in cells.tsv controls.tsv counters.tsv; do
        cmp "$tmp/$name" "$source/$name"
    done
}
compare "$c/identity.tsv" python3 "$c/identity.py"
compare "$c/variants.tsv" python3 "$c/variants.py"
compare "$c/held-walls.tsv" python3 "$c/wall_review.py" times "$held"
compare "$c/held-controls.tsv" python3 "$c/wall_review.py" controls "$held"
(
    unset DIRECTSLOT_BASE
    git diff --exit-code 45fb140584fef94a2f340752885ff2906be1f51a HEAD -- \
        "$d"/[0-9]* "$d/common" "$d/qualification" "$d/contracts"
    compare "$d/qualification/screens.txt" python3 "$d/audit.py"
    compare "$d/common/audit.txt" python3 "$d/audit.py" "$d/common/"[0-9]*
    rescore "$held" 28400ee2
    compare "$d/qualification/narrow-hold.txt" python3 "$d/narrow.py" "$held/raw.jsonl" 28400ee2 report
)
echo 'Verified the port, prior gate tables and ten historical wall failures'
for pair in "0ddd1893 07-digits" "5f16347c 11-separators" "f74dbb59 12-boundaries"; do
    read -r arm variant <<< "$pair"
    p=$c/$variant
    python3 "$d/parity.py" "$p" "$arm"
    cmp "$held/adverse.tsv" "$p/adverse.tsv"
    compare "$p/panel.tsv" python3 "$d/counters.py" "$p"
    compare "$p/profile-check.txt" python3 "$d/profiles.py" "$p"
    echo "Verified $variant parity, supplemental checks, stock panel and 32 profiles"
done
for p in "$c"/*/self.jsonl; do
    arm=$(python3 -c 'import json,sys;print(json.loads(open(sys.argv[1]).readline())["arm"])' "$p")
    compare "${p%.jsonl}.tsv" python3 "$c/repeatability.py" "$p" "$arm"
done
for p in "$c"/[0-9]*-*/stress.tsv; do
    compare "$p" python3 "$c/stress_report.py" "$(dirname "$p")"
done
compare "$c/12-boundaries/whole.tsv" python3 "$c/whole.py" "$c/12-boundaries/whole" f74dbb59
python3 "$c/receipts.py"
echo 'Verified repeatability, sensitivity and contracts'
compare "$c/compare-costs.tsv" python3 "$c/compare_costs.py"
echo 'Reconciled exclusive reader, byte comparison and remaining costs'
compare "$c/trace/replay.txt" python3 "$c/trace/replay.py"
echo 'Verified every traced branch prediction and exclusive reader miss count'
compare "$c/attribution.tsv" python3 "$c/attribution.py"
compare "$c/audit.txt" python3 "$d/audit.py"
python3 "$c/variants.py" f74dbb59 HEAD
compare "$c/public/observations.tsv" python3 "$c/public/observe.py"
compare "$c/public/layout.tsv" python3 "$c/public/layout.py"
echo 'Verified 18 public calls and nine reader disassemblies'
compare "$c/common/audit.txt" python3 "$d/audit.py" "$c/common/"[0-9]*
compare "$c/screens.tsv" python3 "$c/screens.py"
echo 'Verified all screen pairs against 40 current binary digests and the reference-only control'
