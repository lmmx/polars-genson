#!/usr/bin/env bash
# Build both readers side by side only inside this disposable test archive.
set -eu -o pipefail
base=$(realpath "$1")
rev=$(git rev-parse --verify "$2^{commit}")
held=f82d65e053e94ffee76d51880a5404d132c8f967
d=docs/journal/2026-12-29-directslot-reader/current
dest=$base/differential-${rev:0:8}
mkdir "$dest"
git archive "$rev" Cargo.toml Cargo.lock genson-core genson-cli polars-genson-py \
    polars-jsonschema-bridge vendor | tar -xC "$dest"
src=$dest/genson-core/src
git show "$held:genson-core/src/tape.rs" >"$src/before_tape.rs"
git show "$held:genson-core/src/genson_rs/summary.rs" | \
    sed 's/^use crate::tape::/use crate::before_tape::/' >"$src/genson_rs/before.rs"
grep -q '^use crate::before_tape::' "$src/genson_rs/before.rs"
printf '\n#[cfg(test)]\nmod before_tape;\n' >>"$src/lib.rs"
printf '\n#[cfg(test)]\nmod before;\n#[cfg(test)]\nmod differential;\n' >>"$src/genson_rs/mod.rs"
cp "$d/differential.rs" "$src/genson_rs/"
for path in "$src/genson_rs/"{summary,before}.rs; do
    sed -i -E '/^(pub\(crate\) )?struct (KeySlab|CompactProp|Object|TagWideTable|Summary) \{/i #[derive(Debug)]' "$path"
    cat >>"$path" <<'RS'

#[cfg(test)]
pub(super) fn replay_state(rows: &[String]) -> (usize, bool, Summary) {
    let mut s = Summary::new();
    for (i, row) in rows.iter().enumerate() {
        if s.ingest_row_text(row, s.root).is_err() {
            return (i, false, s);
        }
    }
    (rows.len(), true, s)
}
RS
done
cd "$dest"
export GENSON_IN_PLACE=1 RUST_MIN_STACK=33554432 CARGO_TERM_COLOR=never
cargo test --locked -p genson-core --lib -- genson_rs::differential:: --nocapture \
    >"$dest/test.log" 2>&1 || { tail -35 "$dest/test.log"; exit 1; }
grep -F 'Compiling genson-core ' "$dest/test.log" |grep -F "($dest/genson-core)"
sed -n '/^running [0-9]/,$p' "$dest/test.log" |sed '/^$/d'
