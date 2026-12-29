"""Shared provenance and read-only imports from 2.3."""

import json
import os
from pathlib import Path
import sys

HERE = Path(__file__).resolve().parent
PRIOR = HERE.parent / "v2_3"
sys.path.insert(1, str(PRIOR))

from trace_work import (
    check as check,
    digest as digest,
    run as run,
    STAGES as STAGES,
    THREADS,
    DRIVER,
)  # noqa: E402

REC = Path(os.getenv("CFAR24_DRIVER", DRIVER.with_name("inventory_driver")))
BARE = DRIVER.with_name("bare_driver")
P = tuple(map(str, THREADS))
VERSION = "2.4.0"


def load(path):
    return Path(path).read_text()


def read(path):
    return json.loads(load(path))


def write(path, value, compact=False):
    with Path(path).open("x") as stream:
        json.dump(value, stream, indent=None if compact else 2, allow_nan=False)
        stream.write("\n")
