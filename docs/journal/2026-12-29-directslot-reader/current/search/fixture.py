"""Reject shuffled lookalikes. Census agreement does not establish provenance."""
from collections import Counter, defaultdict
import hashlib
import json
import math
from pathlib import Path
import subprocess
import sys

IR = "c033a83072bc3988013b69c4d5ecc243172501ac"
FILE = "adv_shuffled_key_order"
ORDER = ("global_last_key", "node_slot_key", "shape_pred_key", "node_first_key")
COUNTS = ("rows_total", "total_bytes", "total_tokens", "total_objects", "total_empty_objects",
          "total_nulls", "total_keys", "distinct_keys", "unique_raw_rows", "unique_ordered_shapes",
          "unique_unordered_key_sets", "root_props")
CONTROLS = {"syn_wide": "cal_syn_wide_record", "ho_adversarial_map_churn": "ho_adversarial_map_churn"}


def archive():
    path = IR + ":research/exact_ir/data/structural_census.json"
    records = json.loads(subprocess.check_output(["git", "show", path]))
    return {r["workload"]: r for r in records}


def invalid(text):
    raise ValueError(text)


def keys_only(pairs):
    out = dict(pairs)
    if len(pairs) != len(out):
        raise ValueError("duplicate member")
    return out


def census(lines):
    """Replay the four key predictors from exact_ir/census.rs for object-only rows."""
    shape_ids, newest, last = {}, {}, []
    ordered, unordered, names, raw = set(), set(), set(), set()
    props = defaultdict(list)
    seen = defaultdict(set)
    n = Counter()
    at = 0

    def visit(value, path):
        nonlocal at
        n["total_tokens"] += 1
        if isinstance(value, list):
            raise ValueError("array in object-only input")
        if not isinstance(value, dict):
            n["total_nulls"] += value is None
            return
        n["total_objects"] += 1
        n["total_empty_objects"] += not value
        shape = 0
        slots = props[path]
        for i, (key, child) in enumerate(value.items()):
            names.add(key)
            n["total_tokens"] += 1
            n["total_keys"] += 1
            if at == len(last):
                last.append(key)
            else:
                n["global_last_key"] += last[at] == key
                last[at] = key
            at += 1
            n["node_slot_key"] += i < len(slots) and slots[i] == key
            if i == 0 and slots:
                n["first_checks"] += 1
                n["node_first_key"] += slots[0] == key
            n["shape_pred_key"] += newest.get(shape) == key
            newest[shape] = key
            shape = shape_ids.setdefault((shape, key), len(shape_ids) + 1)
            if key not in seen[path]:
                seen[path].add(key)
                slots.append(key)
            visit(child, path + (key,))
        ordered.add(shape)
        unordered.add(frozenset(value))

    for row in lines:
        at = 0
        text = row.decode("utf-8").strip()
        if not text:
            raise ValueError("empty row")
        obj = json.loads(text, object_pairs_hook=keys_only, parse_constant=invalid)
        if not isinstance(obj, dict):
            raise ValueError("expected object")
        n["rows_total"] += 1
        n["total_bytes"] += len(text.encode())
        raw.add(text)
        visit(obj, ())
    n.update(distinct_keys=len(names), unique_raw_rows=len(raw), unique_ordered_shapes=len(ordered),
             unique_unordered_key_sets=len(unordered), root_props=len(props[()]))
    return n


def reference(r):
    assert not any(r[k] for k in ("total_arrays", "dup_key_objects", "rows_unsupported"))
    return {k: r[k] for k in COUNTS} | {k: r[k + "_hit_pct"] for k in ORDER}


def errors(n, ref):
    result = []
    for k, expected in ref.items():
        actual = n[k]
        if k in ORDER:
            checks = n["first_checks" if k == "node_first_key" else "total_keys"]
            actual = (100 * actual / checks) if checks else 0
        if not math.isclose(actual, expected, rel_tol=0, abs_tol=1e-10):
            result.append(f"{k} {actual} vs {expected}")
    return result


def audit(path, r, control):
    data = path.read_bytes()
    digest = hashlib.sha256(data).hexdigest()
    lines = data.splitlines()
    ref = reference(r)
    print(path.name, digest, "file bytes", len(data))
    result = census(lines)
    print("counts", *(result[k] for k in COUNTS))
    print("hits", *(result[k] for k in ORDER), "first_checks", result["first_checks"])
    discrepancies = errors(result, ref)
    if discrepancies:
        raise SystemExit("Census disagreement\n" + "\n".join(discrepancies))
    print("16 census fields agree")
    if control:
        reverse = errors(census(reversed(lines)), ref)
        assert any(d.split()[0] in ORDER for d in reverse)
        print("Reversed rows rejected by", ", ".join(d.split()[0] for d in reverse))
    else:
        print("Still require independent source provenance, raw digest and all original guards.")


if __name__ == "__main__":
    if not __debug__:
        raise SystemExit("Assertions required")
    records = archive()
    print("Reference", FILE, IR)
    print(json.dumps(reference(records[FILE]), sort_keys=True))
    if sys.argv[1:2] == ["--controls"]:
        for name, stem in CONTROLS.items():
            audit(Path(sys.argv[2]) / (stem + ".ndjson"), records[name], True)
    elif len(sys.argv) == 2:
        audit(Path(sys.argv[1]), records[FILE], False)
    else:
        raise SystemExit("Pass a proposed fixture or --controls and the supplemental inputs directory")
