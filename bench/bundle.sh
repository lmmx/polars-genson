#!/usr/bin/env bash
# One file to upload from a workstation run: DIR packed as DIR.tar.gz beside it, symbolic
# links (a shared corpus) and files over 50 MB left out (named in DIR/bundle-omitted.txt), then
# its path and size printed.
# Every recipe that asks the user to upload results ends with it (CLAUDE.md, "Workstation
# recipes"). Under `just submit` (SUBMIT_BUNDLES set) it also appends the bundle's path to that
# file, which is how `just submit` knows which bundle the recipe made.
# It first records the toolchain the checkout selects (the one the recipe's builds used, from
# rust-toolchain.toml unless the recipe named another) in DIR/toolchain.txt, unless the recipe
# wrote one: `rustc -vV`, `cargo -V` and how rustup chose it. Best effort: a missing tool is
# recorded as missing, never a failed bundle. It records the checkout's commit the same way, in
# DIR/commit.txt, unless the recipe recorded its pin.
#   bash bench/bundle.sh target/team-size/20261106T100854Z
set -euo pipefail
dir=$(realpath "${1:?usage: bench/bundle.sh DIR}")
out="$dir.tar.gz"
if [ ! -e "$dir/toolchain.txt" ]; then
  # (RUSTUP_AUTO_INSTALL=0: recording a toolchain never downloads one)
  { RUSTUP_AUTO_INSTALL=0 rustc -vV; RUSTUP_AUTO_INSTALL=0 cargo -V
    echo "rustup: $(RUSTUP_AUTO_INSTALL=0 rustup show active-toolchain 2>&1)"; } > "$dir/toolchain.txt" 2>&1 || true
fi
# The commit the recipe ran at (the checkout's HEAD: under the workstation queue, the ready
# tag's commit) in DIR/commit.txt, unless the recipe recorded its pin itself (a commit.txt,
# commits.txt or provenance.json anywhere in DIR). The queue's exact-pin ledger and the pulse
# barrier read a bundle's pin only from those files (frontier.py `_bundle_inspect`); a bundle
# without one can never retire its queue line (incident 2026-11-30T012600Z-656beb,
# bench-release-scaling). Best effort: outside a git checkout nothing is written.
if [ -z "$(find "$dir" -type f \( -name commit.txt -o -name commits.txt -o -name provenance.json \) -print -quit)" ]; then
  head_sha=$(git rev-parse HEAD 2>/dev/null || true)
  [ -z "$head_sha" ] || echo "$head_sha" > "$dir/commit.txt"
fi
# Files left out for size are named, with their size and SHA-256, in DIR/bundle-omitted.txt
# (inside the bundle), and warned about, so a reader can tell a missing file from one never
# written and can verify a copy recovered from the workstation (incident: the pool
# concurrency sweep's 50 MB+ raw_runs.jsonl left out silently, 8 December 2026).
rm -f "$dir/bundle-omitted.txt"
while IFS= read -r -d '' big; do
  printf '%s\t%s\t%s\n' "${big#"$dir"/}" "$(stat -c %s "$big")" "$(sha256sum "$big" | cut -d' ' -f1)" \
    >> "$dir/bundle-omitted.txt"
  echo "warning: left out of the bundle (50 MB or more): $big" >&2
done < <(find "$dir" -type f ! -size -50M -print0)
( cd "$(dirname "$dir")" && find "$(basename "$dir")" -type f -size -50M -print0 \
  | tar --null -czf "$out.tmp" -T - )
mv "$out.tmp" "$out"
# (under `just submit`: the bundle's path for it to submit, so nothing else under target/ is
# ever taken for one, such as a tarball a recipe fetched)
[ -z "${SUBMIT_BUNDLES:-}" ] || realpath "$out" >> "$SUBMIT_BUNDLES"
echo
echo "Upload this one file: $(realpath "$out") ($(du -h "$out" | cut -f1))"
