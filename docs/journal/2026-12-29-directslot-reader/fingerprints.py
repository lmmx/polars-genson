"""Match copied measurement executables to Cargo's release output and feature sets."""
from hashlib import file_digest
import json
from pathlib import Path
import sys


def digest(path):
    with path.open("rb") as stream:
        return file_digest(stream, "sha256").hexdigest()


def verify(base, arms):
    receipts = {}
    profiles = set()
    for path in (base / "target/release/build/genson-core").glob("*/fingerprint/bin-l1_window.json"):
        record = json.loads(path.read_text())
        enabled = set(json.loads(record["features"]))
        names = [f[5:] for f in enabled if f.startswith("probe")]
        if not names:
            continue
        arm, = names
        if arm not in arms:
            continue
        alloc = "alloc-stats" in enabled
        kind = "alloc" if alloc else "plain"
        expect = {"default", "avro", "avrotize", "parquet", "probe" + arm}
        assert enabled == expect | ({"alloc-stats"} if alloc else set())
        assert "record-avro" not in enabled
        profiles.add((record["rustc"], record["target"], record["profile"]))
        package = path.parent.parent
        sha = digest(package / "out/l1_window")
        assert sha == digest(base / f"{kind}-{arm}")
        assert (arm, kind) not in receipts
        receipts[arm, kind] = (package.name, sha, ",".join(sorted(enabled)))
    assert len(profiles) == 1
    assert set(receipts) == {(arm, kind) for arm in arms for kind in ("plain", "alloc")}
    assert len({v[1] for v in receipts.values()}) == len(receipts)
    print("arm", "probe", "cargo_unit", "sha256", "enabled", sep="\t")
    for arm in arms:
        for kind in ("plain", "alloc"):
            print(arm, kind, *receipts[arm, kind], sep="\t")


if __name__ == "__main__":
    if not __debug__:
        raise SystemExit("Assertions required")
    verify(Path(sys.argv[1]), sys.argv[2:])
