#!/usr/bin/env bash
# Only add the calling binary in a disposable archive. Preserve the same
# source path, dependency feature set and release profile across arms.
set -eu -o pipefail
q=$(realpath "$1")
d=docs/journal/2026-12-29-directslot-reader/current/public
target=${CARGO_TARGET_DIR:-$q/target}
mkdir "$q/public-api"
p=$q/public-api
for rev in b07d875a f82d65e0 f74dbb59; do
    sha=$(git rev-parse --verify "$rev^{commit}")
    src=$p/current
    mkdir "$src"
    git archive "$sha" Cargo.toml Cargo.lock genson-core genson-cli polars-genson-py \
        polars-jsonschema-bridge vendor | tar -xC "$src"
    mkdir -p "$src/genson-core/src/bin"
    program=genson-core/src/bin/directslot_public.rs
    test ! -e "$src/$program"
    cp "$d/read.rs" "$src/$program"
    # Force recompilation of this package despite a shared dependency cache.
    find "$src/genson-core/src" -type f -name '*.rs' -exec touch {} +
    export CARGO_TARGET_DIR="$target" CARGO_PROFILE_RELEASE_STRIP=none CARGO_TERM_COLOR=never
    (cd "$src" && cargo build --locked --release -p genson-core --bin directslot_public \
      --features avro,parquet) > "$p/$rev.log" 2>&1 || { tail -24 "$p/$rev.log"; exit 1; }
    grep -F 'Compiling genson-core ' "$p/$rev.log" |grep -F "($src/genson-core)"
    cp "$target/release/directslot_public" "$p/public-$rev"
    for file in Cargo.lock Cargo.toml genson-core/Cargo.toml genson-core/src/{schema,phase,tape,genson_rs/summary}.rs; do
        cmp <(git show "$sha:$file") "$src/$file"
    done
    (cd "$p" && sha256sum "public-$rev" |tee "$rev.sha256"
     nm -CS "public-$rev" |grep -F "summary::Reading>>::value" |grep "::value$" > "$rev.nm"
     cat "$rev.nm")
    mv "$src" "$p/$rev"
done
