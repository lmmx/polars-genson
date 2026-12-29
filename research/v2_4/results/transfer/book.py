"""Control-derived price book with audit checks on every receipt."""

from shared import P, HERE, BASE, VERSION, check, read
from inventory import verify
from evidence import checked, OLD, EVENTS, physical_check
from probes import PRICES, FLAT, KNOWN
import readers
import paths
from crosscheck import assess

MODEL = HERE / "prices_ordered.json"
CONTROL_CHECK = HERE / "checks_ordered.json"


def receipts():
    data = {f.stem: read(f) for f in sorted(PRICES.glob("*.json"))}
    expected = {
        f"path-{w}-{kind}"
        for w in [4, 12, 24]
        for kind in ("stable", "alt", "lookup", "build", "repeat", "permute", "switch")
    }
    expected |= {
        f"stream-{w}-{kind}" for w in [6, 9, 16] for kind in ("text", "real", "int")
    }
    expected.update(readers.shapes([*readers.TRAIN, "check"]))
    check(expected == data.keys(), "lost price probe")
    driver = read(BASE / "model.json")["calibration_driver"]
    for name, c in data.items():
        verify(c["spec"], c, calibration=True)
        check(c["driver"] == driver and set(c["native"]) == set(P), "changed price run")
        if name.startswith("reader"):
            check(c["spec"] == KNOWN, "changed reader configuration")
            physical_check(c["physical"], c)
        else:
            check(
                c["spec"] == FLAT
                and set(c["blocks"]) == set(P)
                and c["local"] == data["path-4-alt"]["local"],
                "changed path driver",
            )
            for p in P:
                b = c["blocks"][p]
                checked(
                    [{k: v[k] for k in OLD} for v in b],
                    [{k: v[k] for k in EVENTS} for v in b],
                )
                check(
                    len(b) == c["sched"][p]["stages"]["rows"]["tasks"]
                    and sum(v["rows"] for v in b) == c["rows"]
                    and all(map(paths.flat, b)),
                    "missing control paths",
                )
        for p, observations in c["native"].items():
            plan = c["sched"][p]["stages"]
            check(len(observations) == 7, "missing repetition")
            for obs in observations:
                stages = obs["stages"]
                check(
                    set(stages) == set(plan)
                    and obs["window"]
                    == obs["glue"] + sum(r["span"] for r in stages.values()),
                    "control budget",
                )
                for k, v in stages.items():
                    check(
                        all(v[f] == plan[k][f] for f in ("tasks", "weight", "visits"))
                        and 0 <= v["gap"] <= v["span"]
                        and v["span"] - v["gap"]
                        <= v["work"]
                        <= int(p) * (v["span"] - v["gap"]),
                        "worker coverage",
                    )
    return data


def calibrate():
    data = receipts()
    train = {
        k: v
        for k, v in data.items()
        if not k.startswith(("reader-check-", "stream-9-", "path-12-"))
    }
    book = dict(
        version=VERSION,
        local=train["path-4-stable"]["local"],
        rows=paths.derive(train),
        physical=readers.derive(train),
    )
    return book, assess(book, data)


if __name__ == "__main__":
    from shared import write

    b, c = calibrate()
    write(MODEL, b)
    write(CONTROL_CHECK, c)
    print(c["rows"], c["physical"])
