"""Build a self-contained review copy from sealed score and prediction receipts."""

import argparse
import hashlib
import json
import math
from pathlib import Path
from statistics import median

HERE = Path(__file__).resolve().parent
ROOT = HERE.parent
STUDIES = {
    "A": ("Structure", ROOT, "v23", "v24", 27, 36, ROOT.parent / "split.json"),
    "B": (
        "Transfer",
        ROOT / "transfer/validation",
        "v24",
        "v25",
        42,
        72,
        ROOT / "transfer/split_b.json",
    ),
    "C": (
        "Key reuse",
        ROOT / "key_service/validation",
        "v25",
        "v26",
        56,
        126,
        ROOT / "key_service/split_c.json",
    ),
    "D": (
        "Row fork",
        ROOT / "row_fork/validation",
        "v25",
        "v27",
        60,
        120,
        ROOT / "row_fork/split_d.json",
    ),
}
POOLS = ("1", "2", "4")


def require(ok, message):
    if not ok:
        raise ValueError(message)


def signature(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


def read(path):
    return json.loads(path.read_text())


def same(x, y):
    require(math.isclose(x, y, abs_tol=1e-9), f"expected {x}, got {y}")


def stage_table(a):
    out = {}
    for key, d in a["stages"].items():
        rows = []
        for p in POOLS:
            if d.get("empty"):
                same(0, d["ns"][p])
                row = [0, 0, 0, 0, "empty"]
            else:
                detail = d["detail"][p]
                same(
                    d["ns"][p], detail["serial_ns"] + detail["remote_ns"] + detail["ns"]
                )
                same(detail["idle_ns"] + detail["service_ns"], detail["ns"] * int(p))
                row = [
                    d["ns"][p] / 1e3,
                    d["ir"][p] / 1e6,
                    detail["tasks"],
                    detail["groups"],
                    "counted",
                ]
            rows.append(row)
        out[key] = rows
    out["dispatch"] = [
        [a["dispatch_ns"][p] / 1e3, None, None, None, "dispatch"] for p in POOLS
    ]
    for i, p in enumerate(POOLS):
        same(sum(g[i][0] for g in out.values()), a["ms"][p] * 1e3)
    return out


def annotated_pairs():
    folder = ROOT / "paired_pool"
    r = read(folder / "results.json")
    require(
        r["raw"] == signature(folder / "observations.json.gz")
        and r["counts"] == signature(folder / "counts.json"),
        "changed diagnostic",
    )
    out = {}
    for c in r["cells"]:
        by_mode = out.setdefault((c["source"], c["arm"], c["p"]), {})
        by_mode[c["mode"]] = [
            c["actual"]["pooled"],
            c["copy"]["pooled"],
            c["actual"]["iqr_pp"],
        ]
    require(
        len(out) == 19 and all(len(x) == 3 for x in out.values()), "pool diagnostics"
    )
    return out


def study(letter):
    label, folder, old, model, n, m, split = STUDIES[letter]
    score = read(folder / "score.json")
    for k, key in [("measured", "measurements"), ("predictions", "predictions")]:
        require(score[key] == signature(folder / (k + ".json")), "receipt hash")
    public = set(read(split)["blobs"])
    predictions = read(folder / "predictions.json")
    s, r = score[model], score[old]
    require(len(s["workloads"]) == n and len(s["cells"]) == m, "missing coverage")
    arms = {}
    for name, w in s["workloads"].items():
        p = predictions["arms"][name][model]
        ref = r["workloads"][name]
        require(ref["actual"] == w["actual"], "incomparable")
        for k, v in w["pred"].items():
            lo, hi = w["bounds"][k]
            require(0 < lo <= v <= hi, "interval")
            same(100 * (v / w["actual"][k] - 1), w["error"][k])
        for thread in POOLS:
            k = "wall" + thread
            same(p["ms"][thread], w["pred"][k])
            same(w["actual"][k], s["observed"][name][thread]["ms"])
        item = {
            "pred": w["pred"],
            "actual": w["actual"],
            "bounds": w["bounds"],
            "prior": ref["pred"],
            "public": name.split("/")[0] in public,
            "stages": stage_table(p),
            "observed": s["observed"][name],
            "flags": p["flags"],
        }
        if "row_schedule" in p:
            item["schedule"] = {
                k: v
                for k, v in p["row_schedule"].items()
                if k not in ("price", "service_by_task_ns")
            }
            item["duration"] = score["duration"]["workloads"][name]["pred"]
        arms[name] = item
    checks = annotated_pairs() if letter == "D" else {}
    pairs = []
    for i, (a, b) in enumerate(zip(s["cells"], r["cells"], strict=True)):
        require(
            all(
                a[k] == b[k]
                for k in (
                    "base",
                    "candidate",
                    "p",
                    "mechanism",
                    "actual",
                    "blocks",
                    "parity",
                )
            ),
            "unmatched comparisons",
        )
        axis = "wall" + a["p"]
        left, right = arms[a["base"]], arms[a["candidate"]]
        for k, t in (
            ("actual", a["actual"]),
            ("pred", a["pred"]),
            ("prior", b["pred"]),
        ):
            same(t, 100 * (right[k][axis] / left[k][axis] - 1))
        same(a["error_pp"], a["pred"] - a["actual"])
        rec = {**a, "prior": b["pred"], "previous": b["decision"]}
        if "duration" in score:
            rec["duration"] = score["duration"]["cells"][i]["pred"]
        extra = checks.get((a["base"].split("/")[0], a["mechanism"], a["p"]))
        if extra is not None:
            rec["diagnostic"] = extra
        pairs.append(rec)
    same(
        median(abs(v["error_pp"]) for v in pairs),
        s["paired"]["all"]["delta_error_pp"]["median"],
    )
    for k in s["overall"]:
        same(
            median(
                abs(100 * (x["pred"][k] / x["actual"][k] - 1)) for x in arms.values()
            ),
            s["overall"][k]["median"],
        )
    failed = [k for k, v in s["gates"].items() if not v]
    tests = score.get("improved", score.get("test", {}).get("improvement", {}))
    passed = not failed and all(tests.values())
    if "promote" in score:
        require(passed == score["promote"], "gate discrepancy")
    return {
        "topic": label,
        "model": model,
        "old": old,
        "arms": arms,
        "pairs": pairs,
        "passed": passed,
        "failures": failed,
        "checks": tests,
        "sha": signature(folder / "score.json"),
        "overall": s["overall"],
        "prior": r["overall"],
        "outside": s["paired"]["outside"],
        "ties": s["paired"]["ties"],
        "all": s["paired"]["all"],
    }


def build(dest):
    studies = {k: study(k) for k in STUDIES}
    payload = json.dumps(studies, separators=(",", ":"), allow_nan=False).replace(
        "<", "\\u003c"
    )
    text = (HERE / "layout.html").read_text()
    for tag, body in [
        ("__STYLE__", (HERE / "style.css").read_text()),
        ("__CODE__", (HERE / "view.js").read_text()),
        ("__DATA__", payload),
    ]:
        require(text.count(tag) == 1, tag)
        text = text.replace(tag, body)
    dest.write_text(text)
    print(dest, signature(dest))


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("--out", type=Path, default=HERE / "cfar-explorer.html")
    build(parser.parse_args().out)
