"""After measurement, compare projected work with unsampled Callgrind counts."""

import json
import sys
from pathlib import Path

HERE = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(HERE))
from model import project
from trace_work import DRIVER, check, digest, profile


def full_trace(trace_file, source):
    trace = json.loads(trace_file.read_text())
    check(
        trace["driver"] == digest(DRIVER) and trace["sha256"] == digest(source),
        "full trace source mismatch",
    )
    obj, counts, visits = profile(trace["spec"], source)
    check(obj["rows"] == trace["rows"] and obj["bytes"] == trace["bytes"], "size")
    projection = project(trace)
    predicted = {k: v["Ir"] for k, v in projection["stages"].items()}
    actual = {k: v["Ir"] for k, v in counts.items()}
    check(actual.keys() == predicted.keys(), "unexpected phases")
    predicted["total"] = sum(predicted.values())
    actual["total"] = sum(actual.values())
    return dict(
        trace=digest(trace_file),
        source=digest(source),
        schema=obj["schema_hash"],
        counts=counts,
        visits=visits,
        predicted_ir=predicted,
        actual_ir=actual,
        errors_pct={k: 100 * (predicted[k] / v - 1) for k, v in actual.items()},
    )


if __name__ == "__main__":
    print(json.dumps(full_trace(Path(sys.argv[1]), Path(sys.argv[2])), indent=2))
