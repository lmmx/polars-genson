"""Triage only. Select G1–G4 or the nine additional wall losses, keeping all guards."""
from pathlib import Path
import csv
import json
import runpy
import sys

from probe import Q, build, panels
import panel

WIDE = {"pr336_mixed", "adv_shuffled_order", "pr336_php_empties", "churn_giant"}
CLAIMS = {"wd_r90_claims", "wd_c0_claims", "blind_r70_claims", "blind_s90_claims"}
SLICES = {"pr336_mixed_500", "adv_shuffled_500", "php_empties_500", "churn_giant_16"}


def narrow():
    cells, aliases, slices = panels()
    want = {(n, t) for n in WIDE for t in (1, 4)} | {(n, 2) for n in CLAIMS}
    cells = [c for c in cells if (c["name"], c["t"]) in want]
    slices = [c for c in slices if c["name"] in SLICES]
    assert {(c["name"], c["t"]) for c in cells} == want
    assert {c["name"] for c in slices} == SLICES
    assert len(cells) == 12 and len(slices) == 4
    return cells, aliases, slices


def follow_up():
    """The exact union of the previous and current second-panel wall losses."""
    path = Path(__file__).resolve().parent / "current/qualification/priority.tsv"
    with path.open() as f:
        rows = [r for r in csv.DictReader(f, delimiter="\t") if r["stage"] == "follow-up"]
    want = {(r["name"], int(r["T"])) for r in rows}
    assert len(want) == len(rows) == 9
    assert all("blind-wall" in (r["HOLD_flags"], r["current_flags"]) for r in rows)
    cells, aliases, _ = panels()
    cells = [c for c in cells if (c["name"], c["t"]) in want]
    assert len(cells) == 9 and all(any(s == "l1_new_blind" for s, _ in aliases[key]) for key in want)
    return cells, aliases, []


def report(path, select=narrow):
    # Import only after setting the second revision, as in probe.py.
    import score

    if path.is_dir():
        data = {f.stem: json.loads(f.read_text()) for f in path.glob("*.json")}
    else:
        raw = list(map(json.loads, path.read_text().splitlines()))
        data = dict(raw)
        assert len(data) == len(raw)
    cells, aliases, slices = select()
    print("Triage only", *score.ARMS)
    for c in cells:
        n, t = c["name"], c["t"]
        k = f"{n}-{t}"
        if f"check-{k}" not in data and f"wall-{k}" not in data:
            assert n == "adv_shuffled_order"
            print(k, "MISSING")
            continue
        checks, samples = data[f"check-{k}"], data[f"wall-{k}"]
        score.check(checks + samples, c)
        assert len(checks) == 2 and len(samples) == 2 * (1 + c["rounds"])
        a, b = [score.metrics(*parts) for parts in zip(
            score.paired(checks, "check", 1), score.paired(samples, "alloc", 1),
            score.paired(samples, "wall", c["rounds"]), strict=True)]
        flags = list(score.gates(n, t, [s for s, _ in aliases[n, t]], a, b))
        print(k, "full_ms", f'{a["full_ms"]:.6f}', f'{b["full_ms"]:.6f}', ",".join(flags) or "ok")
    for c in slices:
        n = c["name"]
        if f"cg-{n}-1" not in data:
            assert n == "adv_shuffled_500"
            print(n, "MISSING")
            continue
        (a,), (b,) = score.paired(data[f"cg-{n}-1"], "cg", 1)
        assert all(a[k] == b[k] for k in ("rows", "bytes", "hashes"))
        assert a["rows"] == (c["limit"] or 16)
        x, y = score.counters(a), score.counters(b)
        flags = list(score.cg_gates(n, x, y))
        for r in (a, b):
            if r["samples"][0][0] != (n != "churn_giant_16"):
                flags.append(r["arm"] + "-route")
        print(n, "Ir", x["Ir"], y["Ir"], "Bm", x["Bm"], y["Bm"], ",".join(flags) or "ok")
    print("HOLD pending full qualification")


if __name__ == "__main__":
    if not __debug__:
        raise SystemExit("Assertions required")
    path, rev, stage = sys.argv[1:]
    build.L1 = build.git("rev-parse", "--verify", rev + "^{commit}").decode().strip()
    assert build.L1 != build.S1
    select = narrow
    if stage.startswith("follow-"):
        select = follow_up
        stage = stage.removeprefix("follow-")
        assert stage in {"check", "wall", "report"}
    if stage == "report":
        report(Path(path), select)
    else:
        assert stage in {"check", "cg", "wall"}
        panel.panels = select
        sys.argv = ["run", str(Path(path).resolve()), stage]
        runpy.run_path(str(Q / "run.py"), run_name="__main__")
