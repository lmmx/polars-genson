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
rev=f74dbb59
dest=$c/qualification
rescore "$dest" "$rev"
cmp "$fresh/$rev/score.txt" "$dest/score.txt"
compare "$dest/verification.txt" python3 "$d/verify.py" "$dest" "$rev"
compare "$dest/narrow.txt" python3 "$d/narrow.py" "$dest/raw.jsonl" "$rev" report
compare "$dest/wall-tests.tsv" python3 "$c/wall_review.py" times "$dest"
compare "$dest/priority.tsv" python3 "$c/wall_review.py" priority "$dest"
compare "$dest/paired-controls.tsv" python3 "$c/wall_review.py" controls "$dest"
grep -F '["cg-' "$dest/raw.jsonl" |cmp - "$c/12-boundaries/panel.jsonl"
grep -F '["check-' "$dest/raw.jsonl" |cmp - "$c/12-boundaries/parity.jsonl"
python3 - "$c" "$dest" <<'PY'
import csv
from pathlib import Path
import sys

base, dest = map(Path, sys.argv[1:])

def digests(path):
    return {name: sha for sha, name in (line.split() for line in path.read_text().splitlines())}

expected = digests(base / "12-boundaries/parity-binaries.sha256")
with (base / "features.tsv").open() as f:
    for row in csv.DictReader(f, delimiter="\t"):
        if row["arm"] in ("b07d875a", "f74dbb59"):
            key = row["probe"] + "-" + row["arm"]
            assert expected.setdefault(key, row["sha256"]) == row["sha256"]
assert len(expected) == 6 and expected == digests(dest / "probes.sha256")
for stamp in ("before", "after"):
    rows = (dest / f"host-{stamp}.txt").read_text().splitlines()
    assert rows[-3] == "b07d875aee9b0842447b80aa8f43aae10f0b5da8"
    assert rows[-2] == "f74dbb59971491f47dfc6668eda915b9e574339b"
    assert rows[-1].split() == [rows[-3], "refs/pull/336/head"]
print("Verified cloud score, narrow report, all preselected samples, hashes and paired controls")
PY
compare "$c/held-rounds.tsv" python3 "$c/wall_review.py" rounds "$held"
compare "$dest/rounds.tsv" python3 "$c/wall_review.py" rounds "$dest"
echo 'Verified 130 ordered primary rounds for each cloud comparison'
compare "$dest/follow.txt" python3 "$d/narrow.py" "$dest/raw.jsonl" "$rev" follow-report
compare "$c/held-follow.txt" env -u DIRECTSLOT_BASE python3 "$d/narrow.py" "$held/raw.jsonl" 28400ee2 follow-report
echo 'Verified the nine additional physical triage cells against both original runs'
