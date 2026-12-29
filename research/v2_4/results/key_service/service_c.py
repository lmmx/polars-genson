"""2.6.0 isolates repeated key probes inside the flat-row service budget."""

from pathlib import Path
from statistics import median
import math
from context_c import HERE, P, VERSION, WITNESS, check, read, write, digest

from merge.census import census
from book import MODEL as PRIOR_MODEL
from evidence import validate as validate_b, distill as distill_b, needs_paths
from kernels import component, robust
from paths import fixed, charge, counter
from projector_b import project as project_b, loadings as previous_loadings
from uncertainty import interval
from evaluate import decide
import key_order
from verify_prices import validate_control

MODEL = HERE / "prices.json"


def calibrate(driver=None):
    records = read(key_order.RAW)
    validate_control(records)
    summary = key_order.analyze(records)
    check(
        summary == read(key_order.REPORT) and summary["warrants_trial"],
        "missing transfer test",
    )
    rates = {}
    for p in P:
        rates[p] = {}
        for length in key_order.KEYS:
            centers = []
            process_samples = []
            for c in records["cases"]:
                if c["name"] != "calibration" or c["length"] != length:
                    continue
                a, b = c["arms"]["static"], c["arms"]["rotate"]
                extra = a["inventory"][p]["key_hits"] - b["inventory"][p]["key_hits"]
                delta = [
                    (v["work"] - u["work"]) / extra
                    for u, v in zip(a["runs"][p], b["runs"][p], strict=True)
                ]
                check(len(delta) == 12 and extra > 0, "incomplete control")
                centers.append(median(delta))
                process_samples.extend(
                    median(delta[i : i + 3]) for i in range(0, len(delta), 3)
                )
            check(len(centers) == 2 and min(centers) > 0, "unidentified key cost")
            point = median(centers)
            rates[p][str(length)] = dict(
                ns=point,
                width_prices=centers,
                dispersion_ns=robust(x - point for x in process_samples),
            )
    return dict(
        version=VERSION,
        driver=driver or digest(WITNESS),
        controls=digest(key_order.RAW),
        parent=digest(PRIOR_MODEL),
        prices=rates,
    )


def extend(d, path):
    validate_b(d)
    t = d["primary"]
    check(digest(path) == t["sha256"], "changed source")
    profile = None
    if needs_paths(t):
        _, blocks = counter(t, d["reuse"])
        histograms = {}
        for p in P:
            c = census(t["spec"], path, int(p), binary=WITNESS)
            check(
                all(
                    c[k] == t["census"][k]
                    for k in (
                        "rows",
                        "bytes",
                        "schema_hash",
                        "route",
                        "growth",
                        "admitted",
                        "accumulator",
                    )
                ),
                "changed recipe",
            )
            reported = c["blocks"]
            histograms[p] = [b.pop("repeat") for b in reported]
            check(reported == blocks[p], "different table ownership")
        profile = dict(driver=digest(WITNESS), histograms=histograms)
    out = dict(version=VERSION, prior=d, key_profile=profile)
    validate(out, read(MODEL))
    return out


def distill(spec, path):
    return extend(distill_b(spec, Path(path)), path)


def validate(out, book):
    check(
        set(out) == {"prior", "key_profile", "version"}
        and out["version"] == book["version"] == VERSION
        and book["parent"] == digest(PRIOR_MODEL),
        "incompatible version",
    )
    d = out["prior"]
    validate_b(d)
    t = d["primary"]
    record = out["key_profile"]
    if not needs_paths(t):
        check(record is None, "unsupported price profile")
        return
    check(
        isinstance(record, dict)
        and set(record) == {"driver", "histograms"}
        and record["driver"] == book["driver"]
        and set(record["histograms"]) == set(P),
        "missing key profile",
    )
    _, blocks = counter(t, d["reuse"])
    for p in P:
        histograms = record["histograms"][p]
        check(len(histograms) == len(blocks[p]), "missing worker")
        for frequencies, b, size in zip(
            histograms, blocks[p], t["chunks"][p], strict=True
        ):
            check(
                isinstance(frequencies, list)
                and len(frequencies) == 32
                and all(type(n) is int and n >= 0 for n in frequencies)
                and sum(i * n for i, n in enumerate(frequencies)) <= size
                and sum(frequencies) + b["keys"] + b["key_hits"] == b["key_visits"],
                "key coverage",
            )


def mix(freq):
    # 0..7 saturate at the short price, 31 is the overflow bin.
    long = sum(v * max(0, i - 7) for i, v in enumerate(freq)) / 24
    return {"7": sum(freq) - long, "31": long}


def replacement(d, old, record, rates):
    prior = read(PRIOR_MODEL)["rows"]
    unit = prior["unit"]
    t = d["primary"]
    samples, blocks = counter(t, d["reuse"])
    hi = t["samples"][-1]
    stream = (
        hi["counts"]["rows"]["Ir"] - sum(fixed(b, unit) for b in samples[-1])
    ) / hi["bytes"]
    tasks = {}
    exposure = {}
    for p in P:
        tariff = prior["rates"][p]
        ir, before = charge(blocks[p], t["chunks"][p], stream, prior, p)
        check(
            ir == old["ir"][p]
            and math.isclose(sum(before), old["detail"][p]["service_ns"]),
            "unmatched prior service",
        )
        updated = []
        counts = {"7": 0, "31": 0}
        debited = paid = 0
        for amount, b, h in zip(
            before, blocks[p], record["histograms"][p], strict=True
        ):
            previous = b["object_hits"] / b["object_visits"]
            blend = previous * tariff["stable"] + (1 - previous) * tariff["lookup"]
            debit = unit["miss"] * sum(h) * blend
            weights = mix(h)
            bill = sum(n * rates[p][key]["ns"] for key, n in weights.items())
            check(0 <= debit < amount and bill >= 0, "negative lookup budget")
            for key, n in weights.items():
                counts[key] += n
            updated.append(amount + (bill - debit))
            paid += bill
            debited += debit
        tasks[p] = updated
        exposure[p] = dict(
            before_ns=sum(before),
            debit_ns=debited,
            paid_ns=paid,
            counts=counts,
            uncertainty_ns={
                k: n * rates[p][k]["dispersion_ns"] for k, n in counts.items()
            },
        )
    stage = component(
        old["ir"], tasks, dict.fromkeys(P, 0), old["service"], old["anchor_drift"]
    )
    stage["lookup"] = exposure
    return stage


def loadings(v, p):
    result = previous_loadings(v, p)
    row = v["stages"].get("rows", {})
    if "lookup" not in row:
        return result
    f = row["detail"][p]
    x = row["lookup"][p]
    share = x["paid_ns"] / f["service_ns"]
    for k in list(result):
        if k.startswith(("price.rows.", f"stretch.{p}.rows.")):
            result[k] *= 1 - share
    for length, ns in x["uncertainty_ns"].items():
        result[f"key.{length}.{p}"] = (
            f["task_ns"] / f["service_ns"] * ns / (v["ms"][p] * 1e6)
        )
    return result


def bounds(v):
    t = v["ms"]
    errors = {p: loadings(v, p) for p in P}
    return {
        **{"wall" + p: interval(t[p], errors[p]) for p in P},
        **{"scale" + p: interval(t[p] / t["1"], errors[p], errors["1"]) for p in P[1:]},
    }


def pair(a, b, p):
    factor = b["ms"][p] / a["ms"][p]
    delta = 100 * (factor - 1)
    limits = [100 * (x - 1) for x in interval(factor, loadings(b, p), loadings(a, p))]
    return dict(pred=delta, interval=limits, decision=decide(delta, limits))


def project(out):
    book = read(MODEL)
    validate(out, book)
    d = out["prior"]
    value = project_b(d)
    value["version"] = VERSION
    if "rows" not in value["replaced"]:
        return value
    old = value["stages"]["rows"]
    row = replacement(d, old, out["key_profile"], book["prices"])
    value["stages"]["rows"] = row
    for p in P:
        total = value["dispatch_ns"][p]
        for stage in value["stages"].values():
            total += stage["ns"][p]
        value["ms"][p] = total / 1e6
        f = row["detail"][p]
        x = row["lookup"][p]
        check(
            math.isclose(f["service_ns"], x["before_ns"] + x["paid_ns"] - x["debit_ns"])
            and math.isclose(
                f["idle_ns"] + f["service_ns"], int(p) * f["ns"], abs_tol=1e-5
            )
            and f["tasks"] == old["detail"][p]["tasks"],
            "new service conservation",
        )
    value["bounds"] = bounds(value)
    return value


if __name__ == "__main__":
    write(MODEL, calibrate())
