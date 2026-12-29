"""Separate site drilldown for the spaced sensitivity case."""
import json
from pathlib import Path
import sys
from probe import capture, S1
from sites import show
from stress import inputs

base = Path(sys.argv[1]).resolve()
folder = Path(sys.argv[2])
arm = json.loads((folder / "cg.jsonl").read_text().splitlines()[1])["arm"]
path = base / "inputs/extra-spaces.ndjson"
path.write_text("\n".join(dict(inputs(base))["spaces"]) + "\n")
# Request the mixed site filter with the explicit extra input and relabel the result.
c = dict(file=path.name, name="pr336_mixed_500", col="row", mode="default_ndjson", t=1, limit=500)
with (folder / "space-sites.jsonl").open("x") as out:
    for a in (S1, arm):
        r = capture(base, a, c, "cg", base / f"spaces-{a}.cg")
        r["name"] = "spaces"
        assert r["samples"][0][0] and r["bytes"] == sum(map(len, path.read_text().splitlines()))
        print(json.dumps(r, separators=(",", ":")), file=out)
        show(base, r)
