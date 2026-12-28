"""Counterfactual route matrix. No projection, fitting or full workload timings."""

import json
import sys
from pathlib import Path
from tempfile import TemporaryDirectory

import polars as pl

from trace_work import DRIVER, THREADS, capture, check, digest, materialize, profile


def experiment(path):
    rows = pl.read_parquet(path)["claims"].to_list()
    check(
        len(rows) == 120 and sum(len(x.encode()) for x in rows) == 154474659,
        "expected bench/claims_rows.py 120 seed 2201",
    )
    output = []
    with TemporaryDirectory() as tmp:
        for kind, data, mode, sizes in [
            (
                "boundary",
                [json.dumps({"x": i, "k" + str(i): i}) for i in range(32)],
                "default_ndjson",
                (1, 2, 4, 9, 10, 12, 15, 16, 17, 32),
            ),
            ("xl", rows, "claims_infer", (1, 4, 12, 16, 32, 120)),
        ]:
            for n in sizes:
                spec = ["infer", "claims", mode]
                if kind == "xl" and n > 1:
                    sub, info = materialize(data, n, spec, Path(tmp))
                    check(info["rows"] == n, "unexpected slice growth")
                else:
                    from stratified_sample import stratified_indices

                    sub = Path(tmp) / "slice.parquet"
                    pl.DataFrame(
                        {"claims": [data[i] for i in stratified_indices(data, n)]}
                    ).write_parquet(sub)
                for override in (
                    ["auto", "parallel", "sequential"] if n in (4, 9, 10, 12) else ["auto"]
                ):
                    cmd = spec if override == "auto" else spec + [override]
                    print(kind, n, override, flush=True, file=sys.stderr)
                    record = dict(kind=kind, n=n, route=override, sample=digest(sub))
                    for p in THREADS:
                        obj, sched = capture(cmd, sub, p, runs=1)
                        stages = sched["stages"]
                        expected = override == "parallel" or (override == "auto" and n >= 10)
                        check(
                            ("merge" in stages) == expected == bool(stages["rows"]["tasks"]),
                            "bad route",
                        )
                        record[str(p)] = dict(
                            hash=obj["schema_hash"],
                            bytes=obj["bytes"],
                            tasks=stages["rows"]["tasks"],
                            workers=stages["rows"]["workers"],
                            merge_ns=stages.get("merge", {}).get("span", 0),
                            rows_ns=stages["rows"]["span"],
                            glue_ns=sched["glue"],
                        )
                    if kind == "boundary" or (n <= 12 and override != "sequential"):
                        obj, counts, _ = profile(cmd, sub)
                        check(obj["schema_hash"] == record["1"]["hash"], "profile hash mismatch")
                        record["Ir"] = {k: v["Ir"] for k, v in counts.items()}
                        check(("merge" in counts) == expected, "profile mismatch")
                    output.append(record)
    return dict(driver=digest(DRIVER), xl_container=digest(path), records=output)


if __name__ == "__main__":
    print(json.dumps(experiment(Path(sys.argv[1])), indent=2))
