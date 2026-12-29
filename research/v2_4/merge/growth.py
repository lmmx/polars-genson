"""Structural work ratios anchored by one measured instruction slice, no target times."""

import json
import math

from .census import HERE, number, require, validate

STAGES = frozenset({"merge", "write_schema", "rewrite", "materialise", "reorder", "avro"})
PRICES = HERE / "prices.json"
UNFORCED = ("absorbed", "skipped", "fresh", "fresh_objects", "properties", "intersect", "aliases")
VERSION = "merge-prices-1"


def units(c, inside=False):
    """Primitive units for one dispatch family, or the property subset."""
    route = c["route"]
    if route == "forced":
        require(not inside, "forced groups have independent scheduling")
        return {
            "rows": c["input_rows"],
            "force": c["distinct"],
            "expanded": c["expanded"],
            "fixed": 1,
        }
    require(route == "interned", "no merge to price")
    bank = c["parallel" if inside else "merge"]
    return {
        "rows": 0 if inside else c["input_rows"],
        "fixed": int(not inside),
        **{key: bank[key] for key in UNFORCED},
    }


def prices():
    data = json.loads(PRICES.read_text())
    require(data["version"] == VERSION, "unknown price protocol")
    return data["ir"]


def merge_work(c, inside=False, tariff=None):
    """Instruction equivalents. One common price table for all inputs of this route."""
    validate(c)
    if c["route"] in ("known", "sequential"):
        return 0.0
    volume = units(c, inside)
    costs = (tariff if tariff is not None else prices())[c["route"]]
    require(
        costs.keys() == volume.keys() and all(math.isfinite(v) and v > 0 for v in costs.values()),
        "missing or invalid unit prices",
    )
    return sum(volume[k] * costs[k] for k in volume)


def parallel_fraction(c):
    """Fraction of 1T merge work inside property groups, counting nested work once."""
    total = merge_work(c)
    if not total:
        return 0.0
    return merge_work(c, inside=True) / total


def work(stage, c):
    """Count proxy for same-stage scaling only. No comparisons across stages."""
    require(stage in STAGES, "unsupported stage")
    if stage == "merge":
        return merge_work(c)
    require(c["route"] != "known", "no schema stages in known-schema pipe")
    if stage in ("write_schema", "rewrite"):
        # Recursion, interned payload and lookup traffic, including memo hits.
        return sum(c[stage][k] for k in ("term", "get", "words", "intern", "rewritten"))
    # The DAG is expanded to Value before reorder, and Avro also emits a tree.
    return c["materialised"] + (c["output_nodes"] if stage == "avro" else 0)


def grow(stage, low, high, full):
    """Use the higher-coverage anchor. Low is required for a route/coverage check."""
    require(stage in STAGES, "unsupported stage")
    c = full["census"]
    validate(c)
    require(c["route"] != "known" or stage == "merge", "known-schema pipe has no schema stages")
    for record in (low, high, full):
        probe = record["census"]
        validate(probe)
        require(
            (probe["route"], probe["threads"], probe["driver"]) == (c["route"], 1, c["driver"]),
            "different dispatch, thread count or build",
        )
        require(
            record["rows"] == probe["rows"] and record["bytes"] == probe["bytes"], "census mismatch"
        )
        if record.get("schema_hash") is not None:
            require(record["schema_hash"] == probe.get("schema_hash"), "schema mismatch")
    require(low["rows"] <= high["rows"] <= full["rows"], "unordered ladder")
    no_merge = stage == "merge" and c["route"] in ("known", "sequential")
    for sample in (low, high):
        if no_merge:
            require(stage not in sample["counts"], "unexpected merge after bypass")
        else:
            ir = sample["counts"].get(stage, {}).get("Ir")
            require(number(ir) and ir > 0, f"missing {stage} count")
    if no_merge:
        return 0.0
    observed = high["counts"][stage]["Ir"]
    if high["rows"] == full["rows"]:
        require(high["census"].get("schema_hash") == c.get("schema_hash"), "full anchor mismatch")
        return float(observed)
    anchor = work(stage, high["census"])
    target = work(stage, c)
    require(anchor > 0 and target > 0, "empty structural coverage")
    return observed * target / anchor


def coverage(c, anchor):
    """Reasons to escalate a forced schema slice before using grow.

    A forced row is wrapped in a root object. With only flat map values,
    each pre-force schema creates at most two objects (wrapper and map).
    The other flags witness concrete post-force paths. This is a support
    check only, not evidence of representative relative frequencies.
    """
    validate(c)
    validate(anchor)
    require(
        (c["driver"], c["threads"], c["route"])
        == (anchor["driver"], anchor["threads"], anchor["route"]),
        "incompatible coverage witness",
    )
    require(anchor["rows"] <= c["rows"], "anchor larger than full")
    if c["route"] != "forced":
        return []

    def flags(record):
        return {
            "forced_nested_objects": record["merge"]["fresh_objects"] > 2 * record["distinct"],
            "forced_schema_diversity": record["admitted"] > 1,
            "forced_lists": record["accumulator"]["lists"] > 0,
            "forced_property_batches": record["merge"]["property_batches"] > 0,
        }

    present = flags(anchor)
    return [k for k, needed in flags(c).items() if needed and not present[k]]
