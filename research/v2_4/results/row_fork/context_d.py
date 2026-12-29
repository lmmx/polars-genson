"""Read the unaltered B projector and the separately locked scan controls."""

import sys
from pathlib import Path

HERE = Path(__file__).resolve().parent
SCAN = HERE.parent / "dispersion"
sys.path.insert(0, str(SCAN))
from scan_book import PRICE, RAW, tables

# isort: split
from context_c import BARE, B, P, check, digest, read, write

VERSION = "2.7.0"

__all__ = [
    "BARE",
    "HERE",
    "PRICE",
    "RAW",
    "SCAN",
    "VERSION",
    "B",
    "P",
    "check",
    "digest",
    "read",
    "tables",
    "write",
]
