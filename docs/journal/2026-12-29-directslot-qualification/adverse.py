"""Replay available 1T/4T cases of parity_adverse_and_blind_wikidata_corpora."""

import hashlib
import json
import os
from pathlib import Path
import subprocess
import sys
from build import git, S1, L1

ROOT = "aa5e89739d89e5df19354a1fb10db42e015211c0:docs/journal/2026-12-26-cost-model/"
base = Path(sys.argv[1]).resolve()
extra = base / "extra"
extra.mkdir(exist_ok=True)
source = git("show", ROOT + "scripts/gen_corpora.py").decode()
ctx = {"__file__": str(extra / "gen_corpora.py")}
# Use the original row generators without the Parquet export dependency.
exec(source[: source.index("def write_ndjson_and_parquet")].replace("import polars as pl", ""), ctx)
meta = json.loads(git("show", ROOT + "corpora_manifest.json"))
refs = {**meta["heldout"], **meta["calibration"]}
cases = []
for n, fn in [
    ("cal_syn_wide_record", "gen_wide_record"),
    ("cal_syn_deep_escaped", "gen_deep_escaped"),
    ("cal_syn_hetero_unions", "gen_hetero_unions"),
    ("ho_github_events_and_usual", "gen_events"),
    ("ho_adversarial_map_churn", "gen_adversarial_map_churn"),
]:
    path = extra / (n + ".ndjson")
    path.write_text("\n".join(ctx[fn]()) + "\n")
    assert hashlib.sha256(path.read_bytes()).hexdigest() == refs[n]["ndjson_sha256"], n
    cases.append((path, "row", "default_ndjson", 500))
for name in ("adv_unique_keys_per_row", "adv_shuffled_key_order", "adv_dup_null_num", "adv_late_drift"):
    cases.append((base / "inputs" / (name + ".ndjson"), "row", "default_ndjson", 500))
for stem, lim in [("r50", 500), ("r90", 500), ("c0", 200), ("s30", 500)]:
    cases.append((base / "bench-data" / (stem + ".parquet"), "claims", "claims_infer", lim))
cases.append((Path("genson-cli/tests/data/claims_fixture_x30.jsonl"), "claims", "claims_infer", 10))
for mode in ["map_labels", "map_descriptions", "map_aliases", "sitelinks_unforced", "sitelinks_forced"]:
    cases.append((base / "bench-data/c0.parquet", mode.removeprefix("map_").split("_")[0], mode, 1000))
env = dict(os.environ, GENSON_IN_PLACE="1")
env.pop("GENSON_PARALLEL", None)
env.pop("GENSON_STREAM_DECODE", None)
print(
    "file",
    "mode",
    "limit",
    "threads",
    "status",
    "rows",
    "bytes",
    "json_hash",
    "avro_hash",
    "arrow_hash",
    "S1_fast",
    "L1_fast",
    sep="\t",
)
for path, col, mode, lim in cases:
    ref = None
    for t in (1, 4):
        if not path.exists():
            assert path.name.startswith("adv_")
            print(path.name, mode, lim, t, "MISSING", sep="\t")
            continue
        dispatch = []
        for sha in (S1, L1):
            args = [
                "taskset",
                "-c",
                env.get("CPUS", "0-3"),
                base / (("forced-" if mode == "sitelinks_forced" else "plain-") + sha[:8]),
                path,
                col,
                mode,
                str(t),
                "check",
                str(lim),
            ]
            r = subprocess.run(args, check=True, capture_output=True, env=env)
            assert not r.stderr, r.stderr[:1024]
            obj = json.loads(r.stdout)
            routes = obj.pop("route")
            assert routes[0] == routes[1]
            if mode == "sitelinks_forced":
                assert not routes[0]
            dispatch.append(routes[0])
            if ref is None:
                ref = obj
            assert ref == obj, (path, mode, t, sha, obj)
        print(
            path.name,
            mode,
            lim,
            t,
            "ok",
            ref["rows"],
            ref["bytes"],
            *ref["hashes"],
            *dispatch,
            sep="\t",
            flush=True,
        )
