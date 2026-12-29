"""Fresh processes of one unchanged binary. Never use as substitutes for pairs."""
from hashlib import file_digest
import json
from pathlib import Path
import sys

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
from probe import capture, panels, Q

N = 6
REF = dict(map(json.loads, (Q / "raw.jsonl").read_text().splitlines()))


def cases():
    cells, _, slices = panels()
    for c in slices:
        if c["name"] in {"pr336_mixed_500", "php_empties_500"}:
            yield "cg", c
    for c in cells:
        if c["name"] in {"churn_giant", "pr336_mixed"} and c["t"] in {1, 4}:
            yield "alloc", c


def collect(path, base, arm):
    with path.open("x") as f:
        for action, c in cases():
            for idx in range(N):
                profile = base / f'self-{arm}-{c["name"]}-{idx}.out'
                if action == "cg":
                    assert not profile.exists()
                r = capture(base, arm, c, action, profile)
                print(json.dumps(dict(sample=idx, **r), separators=(",", ":")), file=f, flush=True)


def verify(path, arm):
    it = iter(map(json.loads, path.read_text().splitlines()))
    binaries = {}
    print("arm", "cell", "T", "metric", "n", "low", "high", "range", "range_pct_low", sep="\t")
    for action, c in cases():
        name, t = c["name"], c["t"]
        ref = REF[f'{"cg" if action == "cg" else "wall"}-{name}-{t}'][0]
        values = {}
        for i in range(N):
            r = next(it)
            assert [r[k] for k in ("arm", "name", "t", "action", "sample")] == [arm, name, t, action, i]
            assert binaries.setdefault(action, r["binary"]) == r["binary"]
            assert len(r["samples"]) == 1 and r["samples"][0][0] == (name != "churn_giant")
            assert all(r[k] == ref[k] for k in ("bytes", "rows", "hashes"))
            if action == "cg":
                e = r["events"]
                data = dict(Ir=e["Ir"], Bm=e["Bcm"] + e["Bim"])
            else:
                count, req, peak = r["samples"][0][2]
                data = dict(calls=count, requested=req, live=peak)
            for key, x in data.items():
                assert x > 0
                values.setdefault(key, []).append(x)
        for k, xs in values.items():
            lo, hi = min(xs), max(xs)
            print(arm, name, t, k, len(xs), lo, hi, hi-lo, f"{100*(hi/lo-1):.6f}", sep="\t")
    assert next(it, None) is None and len(set(binaries.values())) == 2
    return binaries


if __name__ == "__main__":
    if not __debug__:
        raise SystemExit("Assertions required")
    name, arm, *folders = sys.argv[1:]
    output = Path(name)
    if folders:
        folder, = map(Path, folders)
        collect(output, folder, arm)
    binaries = verify(output, arm)
    if folders:
        for action, digest in binaries.items():
            exe = "plain" if action == "cg" else "alloc"
            with (folder / f"{exe}-{arm}").open("rb") as f:
                assert file_digest(f, "sha256").hexdigest() == digest
