"""Separate plan construction and array assembly from task coordination."""

from pathlib import Path
from tempfile import TemporaryDirectory
from statistics import median
import polars as pl
from shared import P, HERE, read, write, digest, check
from build_boundary import BOUNDARY
from reader_probe import readers, KNOWN, PRICES
from trace_work import schedule, run

DEST = HERE / "ordered.json"


def native():
    data = {}
    with TemporaryDirectory() as d:
        path = Path(d) / "column.parquet"
        log = Path(d) / "record"
        for name, rows, opts in readers():
            if name.startswith("reader-check-"):
                continue
            print(name, flush=True)
            pl.DataFrame({"labels": rows}).write_parquet(path, **opts)
            active = read(PRICES / (name + ".json"))
            check(digest(path) == active["sha256"], "different physical source")
            series = {p: [] for p in P}
            for p in P:
                for _ in range(7):
                    obj = run(KNOWN, path, int(p), 6, log, parity=True, binary=BOUNDARY)
                    lines = (
                        log.read_bytes().split(b"\nend\n", 1)[0].decode().splitlines()
                    )
                    markers = {
                        k: int(v)
                        for line in lines
                        if line.startswith("meta ")
                        for _, k, v in [line.split()]
                        if k in {"plan", "finish", "read_parts"}
                    }
                    record = schedule(log)["stages"]["parquet_read"]
                    series[p].append(
                        dict(**markers, **record, output=obj["arrow_hash"])
                    )
            data[name] = dict(sha256=digest(path), series=series)
    return dict(driver=digest(BOUNDARY), data=data)


def decode(raw, controls):
    records = raw["data"]
    needed = {
        k
        for k in controls
        if k.startswith("reader-") and not k.startswith("reader-check-")
    }
    check(set(records) == needed and len(needed) == 21, "partial boundary panel")
    prices = {}
    outputs = {}
    for name, r in records.items():
        check(
            r["sha256"] == controls[name]["sha256"] and set(r["series"]) == set(P),
            "different physical input",
        )
        prices[name] = {}
        for p, group in r["series"].items():
            identity = (name.split("-")[1], p)
            check(len(group) == 7, "missing repetitions")
            for x in group:
                check(
                    x["tasks"]
                    == x["read_parts"]
                    == controls[name]["sched"][p]["read_parts"]
                    and x["plan"] > 0
                    and x["finish"] >= 0
                    and x["plan"] + x["finish"] <= x["gap"] <= x["span"]
                    and x["output"] == outputs.setdefault(identity, x["output"])
                    and len(x["output"]) == 16
                    and int(x["output"], 16) > 0,
                    "invalid reader boundaries",
                )
            prices[name][p] = median(x["plan"] + x["finish"] for x in group)
    return prices


if __name__ == "__main__":
    raw = native()
    print(decode(raw, {n: read(PRICES / (n + ".json")) for n in raw["data"]}))
    write(DEST, raw, compact=True)
