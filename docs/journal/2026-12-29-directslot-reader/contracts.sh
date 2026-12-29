#!/usr/bin/env bash
# Run from the repo root in a fresh scratch directory with the project's test venv.
set -eu -o pipefail
d=docs/journal/2026-12-29-directslot-reader
base=$(realpath "$1")
rev=$(git rev-parse "$2")
result=$base/contracts-${rev:0:8}
root=$result/src
mkdir -p "$result"
mkdir "$root"
git archive "$rev" Cargo.toml Cargo.lock genson-core genson-cli polars-genson-py \
    polars-jsonschema-bridge vendor | tar -xC "$root"
export L1_CASES="$base/cases"
export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$result/target}"
export CARGO_TERM_COLOR=never
export PYO3_PYTHON="$PWD/polars-genson-py/.venv/bin/python"
unset GENSON_PARALLEL GENSON_STREAM_DECODE
export GENSON_IN_PLACE=1
cp "$d/reader-tests.rs" "$result/extra.rs"
cd "$root"
run_test() {
    local label=$1
    shift
    if [[ $1 == cargo ]]; then
        # Invalidate the package immediately before each invocation, including
        # when an explicit shared dependency cache is in use.
        touch genson-core/src/tape.rs genson-core/src/genson_rs/summary.rs polars-genson-py/src/lib.rs
    fi
    if ! "$@" > "$result/$label.log" 2>&1; then
        tail -60 "$result/$label.log"
        return 1
    fi
    if [[ $1 == cargo ]]; then
        grep -F 'Compiling genson-core ' "$result/$label.log" | grep -F "($root/genson-core)"
    fi
    grep -E 'test result:|passed.* in [0-9]' "$result/$label.log" || true
}
run_test default cargo test --locked -p genson-core
cp "$L1_CASES/replay.rs" genson-core/tests/l1_replay.rs
run_test replay cargo test --locked -p genson-core --features avro,parquet --test l1_replay
cat "$result/extra.rs" >>genson-core/src/tests/in_place.rs
run_test extra cargo test --locked -p genson-core --features avro,parquet --lib
run_test extension cargo build --locked -p polars-genson-py
grep -F 'Compiling polars-genson-py ' "$result/extension.log" | grep -F "($root/polars-genson-py)"
cd polars-genson-py
cp "$CARGO_TARGET_DIR/debug/lib_polars_genson.so" python/polars_genson/_polars_genson.abi3.so
export PYTHONPATH="$PWD/python"
"$PYO3_PYTHON" -c 'from pathlib import Path
from hashlib import file_digest
import os
import polars_genson._polars_genson as module
loaded = Path(module.__file__).resolve()
built = Path(os.environ["CARGO_TARGET_DIR"]) / "debug/lib_polars_genson.so"
assert loaded.parent == Path("python/polars_genson").resolve()
def digest(path):
    with path.open("rb") as stream:
        return file_digest(stream, "sha256").hexdigest()
assert digest(built) == digest(loaded)
print(digest(loaded), loaded)' | tee "$result/loaded.log"
for place in 0 1; do
    for stream in 0 1; do
        run_test "python-$place-$stream" env GENSON_IN_PLACE=$place GENSON_STREAM_DECODE=$stream \
            "$PYO3_PYTHON" -m pytest -q tests/
    done
done
