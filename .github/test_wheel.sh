#!/usr/bin/env bash
# Install the one wheel in a directory and run the Python tests against it.
#
#   test_wheel.sh DIST
#
# They run from polars-genson-py, whose sources are in python/, so import the installed package.
set -euo pipefail

wheels=("$1"/*.whl)
if [ "${#wheels[@]}" -ne 1 ] || [ ! -f "${wheels[0]}" ]; then
  echo "Expected one wheel in $1, found: ${wheels[*]}" >&2
  exit 1
fi

venv=$(mktemp -d)/venv
python3 -m venv "$venv"
"$venv/bin/python" -m pip install --quiet --only-binary :all: "${wheels[0]}[polars]" \
  "pyarrow>=21.0.0" "pytest>=8.4.1" "pytest-benchmark>=5.1.0"

cd "$(dirname "$0")/../polars-genson-py"
"$venv/bin/python" -c "
import platform, polars_genson
print(platform.machine(), polars_genson.__file__)
assert 'site-packages' in polars_genson.__file__
"
"$venv/bin/python" -m pytest tests -q
