"""Sensitivity to row order, key order, whitespace and slice. No gate substitutions."""
import json
from pathlib import Path
from hashlib import sha256
import sys

from probe import S1, HOLD, capture, build


def inputs(base):
    raw = (base / "inputs/mixed.ndjson").read_bytes()
    assert sha256(raw).hexdigest() == "ed2ad072c239370f6b341ada3031db05d7656b7e0fb3b36a66c1d7a4e8b28b6e"
    rows = raw.decode().splitlines()
    yield "next", rows[500:1000]
    yield "last", rows[-500:]
    yield "reversed", rows[:500][::-1]
    first = [json.loads(s) for s in rows[:500]]
    yield "spaces", [json.dumps(r, separators=(" , ", " : ")) for r in first]
    yield "sorted", [json.dumps(r, sort_keys=True, separators=(",", ":")) for r in first]


def main(base, arm, dest):
    with dest.open("x") as out:
        for idx, (name, lines) in enumerate(inputs(base)):
            path = base / "inputs" / f"extra-{name}.ndjson"
            path.write_text("\n".join(lines) + "\n")
            digest = sha256(path.read_bytes()).hexdigest()
            c = dict(name=name, file=path.name, col="row", mode="default_ndjson", t=1, limit=500)
            ref = None
            for action in ("check", "cg", "alloc"):
                for a in (S1, HOLD, arm)[::(-1)**idx]:
                    r = capture(base, a, c, action, base / f"{name}-{a}.cg")
                    print(json.dumps(dict(input_sha256=digest, **r), separators=(",", ":")),
                          file=out, flush=True)
                    assert r["rows"] == 500 and r["bytes"] == sum(map(len, lines))
                    if ref is None:
                        ref = r["hashes"]
                    if action == "check":
                        assert r["route"] == [True, True] and r["hashes"] == ref
                    else:
                        assert r["samples"][0][0] and r["hashes"] == ref[1:]
                    if action == "cg":
                        e = r["events"]
                        print(name, a, e["Ir"], e["Bcm"]+e["Bim"], flush=True)
                    if action == "alloc":
                        assert min(r["samples"][0][2]) > 0


if __name__ == "__main__":
    if not __debug__:
        raise SystemExit("Assertions required")
    main(Path(sys.argv[1]).resolve(), build.git("rev-parse", sys.argv[2]).decode()[:8],
         Path(sys.argv[3]))
