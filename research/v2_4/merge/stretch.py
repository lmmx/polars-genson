"""Compute elapsed and CPU service stretch from balanced control rotations."""

import hashlib
import json
from statistics import median

if __package__:
    from .census import HERE, require, validate
else:
    from census import HERE, require, validate


def verify(c, obs, p):
    require(
        len(obs["samples"]) == 48
        and all(m == (i // 3 + i % 3) % 3 for i, (m, _, _) in enumerate(obs["samples"])),
        "bad mode sequence",
    )
    require(obs["schema_hash"] == c["schema_hash"], "timer schema mismatch")
    require(
        all(len(group) == p and all(v[2] == 4096 for v in group) for group in obs["overhead"]),
        "timer calibration",
    )
    for mode, (total, group, batches), workers in obs["samples"]:
        require(
            total >= group > 0 and len(workers) == p and batches == len(c["property_groups"]),
            "bad outer group",
        )
        require(all(0 <= w[0] <= group for w in workers), "bad interval union")
        if mode:
            require(
                sum(w[2] + w[3] for w in workers) == c["merge"]["property_tasks"],
                "missing callbacks",
            )


def summary(c, obs, p):
    verify(c, obs, p)
    samples = obs["samples"][12:]  # four complete rotations
    disabled = [g for m, (_, g, _), _ in samples if m == 0]
    base = median(disabled)
    result = {"group_ns": base, "min_group_ns": min(disabled), "max_group_ns": max(disabled)}
    for mode, kind in [(1, "elapsed"), (2, "cpu")]:
        active = [(g, ws) for m, (_, g, _), ws in samples if m == mode]
        # Subtract the empty-pair cost once per union interval on each
        # worker. Retain unadjusted samples and report perturbation.
        rates = [w[mode - 1] / w[2] for w in obs["overhead"][mode - 1]]
        corrected = [
            sum(w[mode - 1] - w[2] * cost for w, cost in zip(ws, rates, strict=True))
            for _, ws in active
        ]
        require(median(corrected) > 0, "resolution limit")
        raw = [sum(w[mode - 1] for w in ws) for _, ws in active]
        result[kind] = {
            "median_ns": median(corrected),
            "raw_ns": median(raw),
            "perturbation_pct": 100 * (median(g for g, _ in active) / base - 1),
            "min_ns": min(corrected),
            "max_ns": max(corrected),
        }
    return result


def calibrate(directory=HERE / "receipts"):
    paths = [directory / f"stretch{suffix}.json" for suffix in ("", "1", "2")]
    sweeps = [json.loads(p.read_text()) for p in paths]
    controls = sweeps[0]["records"]
    require(
        set(controls) == {"compact", "broad", "concentrated", "nested", "repeat", "hierarchy"},
        "missing stretch controls",
    )
    require(
        all(
            s["records"].keys() == controls.keys() and s["service"] == sweeps[0]["service"]
            for s in sweeps
        ),
        "inconsistent stretch protocol",
    )
    ratios = {"elapsed": {}, "cpu": {}}
    for name, control in controls.items():
        validate(control["census"])
        for s in sweeps:
            item = s["records"][name]
            require(
                control["source"] == item["source"] and control["census"] == item["census"],
                "different sweep inputs",
            )
            stats = {
                p: summary(control["census"], item["sweeps"][p], int(p)) for p in ("1", "2", "4")
            }
            for mode, by_name in ratios.items():
                per_thread = by_name.setdefault(name, {"1": [], "2": [], "4": []})
                for p, rec in stats.items():
                    per_thread[p].append(rec[mode]["median_ns"] / stats["1"][mode]["median_ns"])
    prices = {
        mode: {p: median(median(s[p]) for s in measurements.values()) for p in ("1", "2", "4")}
        for mode, measurements in ratios.items()
    }
    return {
        "version": "property-stretch-1",
        "driver": sweeps[0]["service"],
        "sources": {p.name: hashlib.sha256(p.read_bytes()).hexdigest() for p in paths},
        **prices,
        "controls": ratios,
    }


if __name__ == "__main__":
    print(json.dumps(calibrate(), indent=2, sort_keys=True))
