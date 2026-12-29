"""Augment spent traces without repeating earlier simulations or rescoring reserves."""

from pathlib import Path
from tempfile import TemporaryDirectory
import sys

from common import HERE, PRIOR, BARE, REC, P, VERSION, check, digest, read, write, run
from capture import observe, simulate
from trace_work import materialize, _load_all_rows

DEV = HERE / "receipts" / "development"
CASES = ("r30_claims", "r30_sites", "s10_labels", "s50_cold", "s50_known", "s50_serial")


def upgrade(path, old):
    spec = old["spec"]
    check(digest(path) == old["sha256"], "prior source mismatch")
    rows = _load_all_rows(str(path), spec[1], 2**63 - 1)
    samples = []
    with TemporaryDirectory() as tmp:
        for prev in old["samples"]:
            sub, info = materialize(rows, prev["rows"], spec, Path(tmp))
            check(all(prev[k] == v for k, v in info.items()), "different sample")
            sample = observe(spec, sub, info, False)
            check(sample["schema_hash"] == prev["schema_hash"], "different hash")
            counts = {k: {"Ir": v["Ir"]} for k, v in prev["counts"].items()}
            sample.update(
                counts=counts,
                visits=prev["visits"],
                total_ir=sum(v["Ir"] for v in counts.values()),
                order=[k for k in counts if k != "glue"],
            )
            samples.append(sample)
    full = observe(spec, path, {k: old[k] for k in ("rows", "bytes", "sha256")}, False)
    if spec[0] != "infer":
        full["read_ir"] = simulate(spec, path, read_only=True)
    return dict(
        **full,
        spec=spec,
        samples=samples,
        version=VERSION,
        chunks=old["chunks"],
        driver=digest(REC),
        legacy_simulation=old["driver"],
        schema_sha256=old["schema_sha256"],
    )


def main(data):
    DEV.mkdir(exist_ok=True, parents=True)
    for key in CASES:
        print(key, flush=True)
        path = data / (key.split("_")[0] + ".parquet")
        prior = PRIOR / "results" / (key + ".json")
        dest = DEV / (key + ".json")
        if not dest.exists():
            write(dest, upgrade(path, read(prior)), compact=True)


def bare(data):
    for key in CASES:
        if key == "r30_sites":
            continue  # independent scheduler receipt
        dest = DEV / (key + ".bare.json")
        trace = read(DEV / (key + ".json"))
        path = data / (key.split("_")[0] + ".parquet")
        check(digest(path) == trace["sha256"], "development source")
        raw = {}
        for p in P:
            raw[p] = []
            for _ in range(3):
                cost = run(trace["spec"], path, int(p), 11, binary=BARE)
                check(
                    all(cost[k] == trace[k] for k in ("rows", "bytes"))
                    and cost.get("schema_hash") == trace["schema_hash"],
                    "bare input mismatch",
                )
                raw[p].append([r["wall"] for r in cost["runs"]])
        write(dest, dict(binary=digest(BARE), source=trace["sha256"], seconds=raw))


if __name__ == "__main__":
    (bare if "--bare" in sys.argv else main)(Path(sys.argv[1]))
