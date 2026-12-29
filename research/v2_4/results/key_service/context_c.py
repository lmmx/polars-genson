"""Read-only imports from the locked two studies."""

import sys
from pathlib import Path

HERE = Path(__file__).resolve().parent
B = HERE.parent / "transfer"
POST = HERE.parent / "followup"
sys.path[:0] = [str(B), str(POST)]
from shared import BARE, P, check, digest, read, write

WITNESS = BARE.with_name("key_census")
VERSION = "2.6.0"
__all__ = [
    "P",
    "check",
    "digest",
    "read",
    "write",
    "HERE",
    "B",
    "POST",
    "WITNESS",
    "VERSION",
]
