"""Factorial controls on identical physical inputs. Never imported by prediction."""

from pathlib import Path
from tempfile import TemporaryDirectory
import random
import polars as pl
from shared import HERE, P, check, digest, read, write
from common import run
from trace_work import schedule
from build_reader import INTERVENTION
from reader_probe import readers
from probes import KNOWN, PRICES


def record(path, want, p, log):
    obj = run(
        KNOWN,
        path,
        int(p),
        6,
        log,
        parity=True,
        binary=INTERVENTION,
        prefix=["env", f"READER_CONTROL={want}"],
    )
    header = log.read_bytes().split(b"\nend\n", 1)[0].decode().splitlines()
    stamps = {
        k: int(v)
        for line in header
        if line.startswith("meta ")
        for _, k, v in [line.split()]
        if k in {"read_parts", "readers", "body", "prep"}
    }
    obs = schedule(log)["stages"]["parquet_read"]
    check(
        stamps["readers"] == max(1, obs["tasks"]) <= want
        and obs["tasks"] == stamps["read_parts"],
        "unexpected fanout",
    )
    check(
        stamps["body"] > 0
        and stamps["prep"] > 0
        and stamps["body"] + stamps["prep"]
        <= (obs["work"] if obs["tasks"] else obs["span"]),
        "bad reader accounting",
    )
    return obj["arrow_hash"], dict(**obs, **stamps)


def controls():
    results = {}
    with TemporaryDirectory() as d:
        path = Path(d) / "column.parquet"
        log = Path(d) / "run.sched"
        for name, rows, opts in readers():
            if name.split("-")[1] != "bulk" or name.split("-")[2] not in {
                "many",
                "dense",
                "pages",
                "plainmany",
            }:
                continue
            pl.DataFrame({"labels": rows}).write_parquet(path, **opts)
            check(
                digest(path) == read(PRICES / (name + ".json"))["sha256"],
                "changed file",
            )
            print(name, flush=True)
            series = {p: {str(w): [] for w in (1, 4, 8, 16)} for p in P}
            jobs = [(p, w) for p, t in series.items() for w in t]
            rng = random.Random(60612)
            hashes = {}
            for _ in range(7):
                rng.shuffle(jobs)
                for p, w in jobs:
                    result, rec = record(path, int(w), p, log)
                    check(hashes.setdefault(p, result) == result, "different hash")
                    series[p][w].append(rec)
            results[name] = dict(file=digest(path), hashes=hashes, series=series)
    return dict(driver=digest(INTERVENTION), results=results)


if __name__ == "__main__":
    write(HERE / "intervention.json", controls(), compact=True)
