"""Cross-check the primary and repeat event receipts against the profile archive."""
from collections import Counter
import json
from pathlib import Path
import sys

from subjects import S1
import tarfile


def read(path):
    return list(map(json.loads, path.read_text().splitlines()))


def check(folder):
    panel = dict(read(folder / "panel.jsonl"))
    repeats = read(folder / "repeats.jsonl")
    assert len(panel) == 12 and len(repeats) == 8
    hashes = {r["arm"]: r["binary"] for r in read(folder / "cg.jsonl")}
    assert len(hashes) == 2 and S1 in hashes
    primary = {}
    profiles = {}
    for key, pair in panel.items():
        name = key.removeprefix("cg-").removesuffix("-1")
        assert len(pair) == 2
        assert [r["arm"] for r in pair] == list(hashes)
        for r in pair:
            assert r["action"] == "cg" and r["pair"] == 0
            primary[name, r["arm"]] = r
            profiles[f'{name}-{r["arm"]}.out'] = r
    mixed = "pr336_mixed_500"
    php = "php_empties_500"
    counts = Counter()
    for r in repeats:
        name, i, arm = r["name"], r["pair"], r["arm"]
        assert name in (mixed, php) and i in (1, 2)
        assert r["t"] == 1 and r["binary"] == hashes[arm]
        assert all(r[k] == primary[name, arm][k] for k in ("action", "rows", "bytes", "hashes"))
        assert r["samples"][0][0] is True and r["rows"] == 500
        assert arm == list(hashes)[::(-1)**i][counts[name, i]]
        counts[name, i] += 1
        profiles[f"repeat-{i}-{name}-{arm}.out"] = r
    assert len(counts) == 4 and all(n == 2 for n in counts.values())
    assert len(profiles) == 32
    with tarfile.open(folder / "profiles.tar.xz", mode="r:xz") as archive:
        for item in archive:
            row = profiles.pop(item.name)
            assert item.isfile()
            lines = archive.extractfile(item).read().decode(errors="replace").splitlines()
            header = {line.partition(":")[0]: line.partition(":")[2].strip() for line in lines
                      if line.startswith(("cmd:", "creator:", "events:", "summary:", "totals:", "positions:"))}
            assert header["creator"] == "callgrind-3.24.0" and header["positions"] == "line"
            cmd = header["cmd"].split()
            assert Path(cmd[0]).name == "plain-" + row["arm"]
            assert cmd[4:6] == ["1", "cg"]
            for field in ("summary", "totals"):
                costs = dict(zip(header["events"].split(), map(int, header[field].split()), strict=True))
                assert costs == row["events"], (item.name, field)
    assert not profiles
    print("32 stock Callgrind profiles, summary and totals agree with every event receipt")
    for name in (mixed, php):
        for i in range(3):
            arms = list(hashes)
            a, b = ([primary[name, arm]["events"] for arm in arms] if not i else
                    [r["events"] for r in repeats if (r["name"], r["pair"]) == (name, i)][::(-1)**i])
            ir = b["Ir"] / a["Ir"]
            bm = (b["Bcm"] + b["Bim"]) / (a["Bcm"] + a["Bim"])
            print(name, i, f"Ir {ir:.6f} Bm {bm:.6f}",
                  "ok" if ir <= 1 and (name == php or bm <= 1.02) else "FAIL")


if __name__ == "__main__":
    if not __debug__:
        raise SystemExit("Assertions required")
    check(Path(sys.argv[1]))
