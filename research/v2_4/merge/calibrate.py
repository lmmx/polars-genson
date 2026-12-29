"""Solve measured, isolated finite differences in dependency order."""

import hashlib
import json
from pathlib import Path

from .census import HERE, require, validate
from .growth import VERSION, units

SOURCE = HERE / "receipts/primitives.json"


def calibrate(path=SOURCE):
    raw = Path(path).read_bytes()
    data = json.loads(raw)
    require(data["study"] == "primitives", "independent primitive probes required")
    records = data["records"]
    rates = {"interned": {}, "forced": {}}
    contrasts = {}

    def price(route, key, positive, negative=()):
        # Integer contrasts. At each step exactly one still-unpriced unit
        # differs between the two sides. Fail if the controls drift.
        delta = {}
        ir = 0
        for sign, names in ((1, positive), (-1, negative)):
            for name in names:
                record = records[name]
                c = record["census"]
                validate(c)
                require(c["route"] == route and c["threads"] == 1, "wrong primitive control")
                ir += sign * record["Ir"]["merge"]
                for k, n in units(c).items():
                    delta[k] = delta.get(k, 0) + sign * n
        nonzero = {k: n for k, n in delta.items() if n}
        require(
            nonzero.keys() - rates[route].keys() == {key} and delta[key] > 0,
            f"uncontrolled contrast for {key}",
        )
        residual = ir - sum(rate * delta[k] for k, rate in rates[route].items())
        require(residual > 0, f"unresolved price for {key}")
        rates[route][key] = residual / delta[key]
        contrasts[f"{route}.{key}"] = {
            "plus": list(positive),
            "minus": list(negative),
            "delta": nonzero,
            "Ir": ir,
            "residual": residual,
        }

    def slope(key, k, reference=None):
        # Marginal rate per 1,792 extra rows, differenced once more when
        # a second series is needed to cancel common changing work.
        pos = [k + "_2048"]
        neg = [k + "_256"]
        if reference:
            pos.append(reference + "_256")
            neg.append(reference + "_2048")
        price("interned", key, pos, neg)

    slope("rows", "repeat")
    slope("properties", "perm_48", "perm_8")
    slope("skipped", "skip", "perm_48")
    slope("intersect", "intersect", "perm_48")
    slope("absorbed", "perm_8")
    slope("aliases", "alias")
    price("interned", "fresh", ["leaf_12"], ["leaf_1"])
    price("interned", "fresh_objects", ["object_12"], ["object_1"])
    price("interned", "fixed", ["repeat_256"])
    price("forced", "rows", ["force_repeat_2048"], ["force_repeat_256"])
    price("forced", "expanded", ["force_12"], ["force_1"])
    price("forced", "force", ["force_1"], ["force_repeat_256"])
    price("forced", "fixed", ["force_repeat_256"])
    return {
        "version": VERSION,
        "source_sha256": hashlib.sha256(raw).hexdigest(),
        "ir": rates,
        "contrasts": contrasts,
    }


if __name__ == "__main__":
    print(json.dumps(calibrate(), indent=2, sort_keys=True))
