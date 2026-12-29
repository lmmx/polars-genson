#!/usr/bin/env bash
# Test-only observer using both original tokenizers in the same process.
set -eu -o pipefail
base=$(realpath "$1")
rev=f74dbb59971491f47dfc6668eda915b9e574339b
held=f82d65e053e94ffee76d51880a5404d132c8f967
d=docs/journal/2026-12-29-directslot-reader/current
dest=$base/callbacks-${rev:0:8}
mkdir "$dest"
git archive "$rev" Cargo.toml Cargo.lock genson-core genson-cli polars-genson-py \
    polars-jsonschema-bridge vendor | tar -xC "$dest"
src=$dest/genson-core/src
git show "$held:genson-core/src/tape.rs" >"$src/before_tape.rs"
cmp "$src/tape.rs" <(git show "$rev:genson-core/src/tape.rs")
printf '\n#[cfg(test)]\nmod before_tape;\n#[cfg(test)]\nmod callbacks;\n' >>"$src/lib.rs"
cp "$d/callbacks.rs" "$src/"
cd "$dest"
touch "$src/tape.rs"
export GENSON_IN_PLACE=1 RUST_MIN_STACK=33554432 CARGO_TERM_COLOR=never
cargo test --locked -j2 -p genson-core --lib -- callbacks:: --nocapture \
    >"$dest/test.log" 2>&1 || { tail -35 "$dest/test.log"; exit 1; }
grep -F 'Compiling genson-core ' "$dest/test.log" |grep -F "($dest/genson-core)"
sed -n '/^running [0-9]/,$p' "$dest/test.log" |sed '/^$/d'
