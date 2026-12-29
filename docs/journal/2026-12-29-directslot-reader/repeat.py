"""Repeat G1 mixed and thin G2 PHP on the original, unmodified stock window."""
from hashlib import sha256
import json
from pathlib import Path
import subprocess
import sys

from probe import ENV, EVENTS, S1, locate, panels


def repeats(base, arm, dest):
    rows = dict(map(json.loads, (dest / "panel.jsonl").read_text().splitlines()))
    with (dest / "repeats.jsonl").open("x") as receipt:
        for cell in panels()[2]:
            name = cell["name"]
            if name not in ("pr336_mixed_500", "php_empties_500"):
                continue
            assert cell["limit"] == 500 and cell["t"] == 1
            primary = rows[f"cg-{name}-1"]
            assert [r["arm"] for r in primary] == [S1, arm]
            for i in (1, 2):
                pair = []
                for ref in primary[::(-1)**i]:
                    a = ref["arm"]
                    exe = base / ("plain-" + a)
                    profile = base / "runs" / f"repeat-{i}-{name}-{a}.out"
                    assert not profile.exists()
                    cmd = ["taskset", "-c", ENV.get("CPUS", "0-3"), "valgrind", "--tool=callgrind",
                           "--cache-sim=yes", "--branch-sim=yes", "--collect-atstart=no",
                           "--toggle-collect=*infer_window*", f"--callgrind-out-file={profile}",
                           exe, locate(base, cell), cell["col"], cell["mode"], "1", "cg", "500"]
                    result = subprocess.run(cmd, check=True, capture_output=True, text=True, env=ENV)
                    assert "panicked" not in result.stderr
                    row = json.loads(result.stdout)
                    assert all(row[k] == ref[k] for k in ("bytes", "hashes", "rows"))
                    assert len(row["samples"]) == 1 and row["samples"][0][0]
                    lines = profile.read_text(errors="replace").splitlines()
                    assert "events: " + " ".join(EVENTS) in lines
                    totals = next(line.split()[1:] for line in lines if line.startswith("summary: "))
                    row.update(events=dict(zip(EVENTS, map(int, totals), strict=True)),
                               arm=a, binary=sha256(exe.read_bytes()).hexdigest(), pair=i,
                               name=name, action="cg", t=1)
                    print(json.dumps(row, separators=(",", ":")), file=receipt, flush=True)
                    pair.append(row["events"])
                x, y = pair[::(-1)**i]
                print(name, i, x["Ir"], y["Ir"], x["Bcm"] + x["Bim"], y["Bcm"] + y["Bim"],
                      flush=True)


if __name__ == "__main__":
    if not __debug__:
        raise SystemExit("Assertions required")
    repeats(Path(sys.argv[1]).resolve(), sys.argv[2], Path(sys.argv[3]))
