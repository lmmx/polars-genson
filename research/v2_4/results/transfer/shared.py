"""The post-A experiment reuses the locked interface as an immutable dependency."""

import sys
from pathlib import Path

HERE = Path(__file__).resolve().parent
BASE = HERE.parents[1]
sys.path.insert(1, str(BASE))
from common import (
    BARE,
    check as check,
    read as read,
    write as write,
    digest as digest,
    P as P,
)

LOCAL = BARE.with_name("reuse_census")

VERSION = "2.5.0"
