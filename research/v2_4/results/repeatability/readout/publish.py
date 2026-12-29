"""Render the locked AA1 summaries as a chart and an accessible table."""

import csv
import json
from html import escape
from pathlib import Path

HERE = Path(__file__).resolve().parent
RECORDS = HERE.parent / "records"
INK = "#142D40"
TEXT = "#4C6273"
PASS = "#076749"
BAND = "#DCF1E6"
X = (452, 1060)
SCALE = 5.55


def load(name):
    return json.loads((RECORDS / name).read_text())["contracts"]


def percent(x):
    return f"{x:+.2f}%".replace("-", "−")


def low_power(d):
    return 100 * min(d["bootstrap"]["power_minus"], d["bootstrap"]["power_plus"])


def emit_csv():
    rows = []
    for phase in ("planning", "confirmation"):
        for mode, data in load(phase + ".json").items():
            for cell, d in data["cells"].items():
                source, p = cell.split("/")
                rows.append(
                    {
                        "phase": phase,
                        "source": source,
                        "threads": int(p[:-1]),
                        "contract": mode,
                        "n_per_label": d["n"],
                        "processes": d["processes"],
                        "calls_kept_per_label": d["per_arm_retained_calls"],
                        "change_pct": d["pct"],
                        "low95_pct": d["point_95"][0],
                        "high95_pct": d["point_95"][1],
                        "family_low95_pct": d["family_95"][0],
                        "family_high95_pct": d["family_95"][1],
                        "power_minus_fraction": d["bootstrap"]["power_minus"],
                        "power_plus_fraction": d["bootstrap"]["power_plus"],
                        "sd_log_unit": d["log_sd_unit"],
                        "sd_log_epoch_sqrt_n": d["log_sd_epoch_sqrt_n"],
                        **{"n_" + k: v for k, v in d["budget"].items()},
                        "max_planning_n": max(d["budget"].values()),
                        "max_n_sensitivity": max(d["budget_q90"].values()),
                        **d["gates"],
                        "confirmation_pass": d["adequate"]
                        if phase == "confirmation"
                        else "",
                    }
                )
    with (HERE / "cells.csv").open("w", newline="") as f:
        writer = csv.DictWriter(f, fieldnames=rows[0], lineterminator="\n")
        writer.writeheader()
        writer.writerows(rows)


def plot():
    doc = load("confirmation.json")
    out = [
        '<svg xmlns="http://www.w3.org/2000/svg" width="1480" height="786" viewBox="0 0 1480 786" role="img" aria-labelledby="title desc">',
        '<title id="title">Precision on held-out identical work</title>',
        '<desc id="desc">Each panel compares two labels with identical work. Zero of nine fresh-process results and two of nine warm-pool results pass. The accompanying CSV includes every interval and power estimate.</desc>',
        '<rect width="1480" height="786" fill="#fff"/>',
        '<g font-family="DejaVu Sans, sans-serif" fill="#142D40">',
    ]

    def label(x, y, s, size=17, weight=400, color=INK, anchor="start"):
        out.append(
            f'<text x="{x}" y="{y}" font-size="{size}" font-weight="{weight}" fill="{color}" text-anchor="{anchor}">{escape(s)}</text>'
        )

    def line(x, y, end, down, color=TEXT, stroke=1):
        out.append(
            f'<path d="M{x:.2f} {y} L{end:.2f} {down}" stroke="{color}" stroke-width="{stroke}" fill="none"/>'
        )

    label(26, 44, "Can repeated runs resolve a 5% change?", 31, 700)
    label(
        26,
        77,
        "Identical inputs  ·  64 independent starts per arm or 64 paired pools  ·  Eight retained calls per label in each",
        19,
        400,
        TEXT,
    )
    label(26, 150, "Source", 16, 700, TEXT)
    label(188, 150, "Pool", 16, 700, TEXT, "middle")
    for center, heading in zip(
        X, ["Fresh processes", "Interleaved in a warmed pool"], strict=True
    ):
        label(center, 120, heading, 21, 700, INK, "middle")
        label(center + 312, 150, "Change", 16, 700, TEXT, "end")
        label(center + 396, 150, "Power", 16, 700, TEXT, "end")
        out.append(
            f'<rect x="{center - 5 * SCALE}" y="165" width="{10 * SCALE}" height="497" fill="{BAND}"/>'
        )
        for t in (-30, -15, 0, 15, 30):
            px = center + SCALE * t
            label(
                px,
                150,
                ("0%" if not t else f"{t:+d}%").replace("-", "−"),
                15,
                400,
                TEXT,
                "middle",
            )
            line(
                px, 165, px, 662, "#699289" if not t else "#DFE7EC", 1.6 if not t else 1
            )
    for j, (name, short) in enumerate(
        [
            ("co2-concentration", "CO₂ records"),
            ("verse", "verse"),
            ("ledgerlines", "ledgerlines"),
        ]
    ):
        top = 165 + j * 166
        line(24, top, 1456, top, "#B9C9D2", 1.5)
        label(26, top + 87, short, 18, 700)
        for i, threads in enumerate((1, 2, 4)):
            cy = top + 27 + i * 55
            label(188, cy + 6, f"{threads}T", 17, 400, INK, "middle")
            for center, m in zip(X, ("fresh", "warm"), strict=True):
                d = doc[m]["cells"][f"{name}/{threads}T"]
                color = PASS if d["adequate"] else "#365C82"
                if max(map(abs, d["family_95"])) > 40:
                    raise ValueError("plot outside domain")
                a, b = [center + q * SCALE for q in d["family_95"]]
                line(a, cy, b, cy, color, 2)
                for x in (a, b):
                    line(x, cy - 6, x, cy + 6, color, 2)
                lo, hi = d["point_95"]
                line(center + lo * SCALE, cy, center + hi * SCALE, cy, color, 6)
                x = center + d["pct"] * SCALE
                if d["adequate"]:
                    out.append(
                        f'<rect x="{x - 7:.2f}" y="{cy - 7}" width="14" height="14" fill="{color}" stroke="white" stroke-width="1.8"/>'
                    )
                else:
                    out.append(
                        f'<circle cx="{x:.2f}" cy="{cy}" r="6.5" fill="{color}" stroke="white" stroke-width="1.8"/>'
                    )
                label(
                    center + 312,
                    cy + 6,
                    percent(d["pct"]),
                    17,
                    700 if d["adequate"] else 400,
                    color,
                    "end",
                )
                label(
                    center + 396,
                    cy + 6,
                    f"{low_power(d):.1f}%",
                    17,
                    700 if d["adequate"] else 400,
                    color,
                    "end",
                )
    line(24, 663, 1456, 663, "#B9C9D2", 1.5)
    line(28, 700, 106, 700, INK, 2)
    line(28, 694, 28, 706, INK, 2)
    line(106, 694, 106, 706, INK, 2)
    line(43, 700, 91, 700, INK, 6)
    label(
        122, 706, "95% intervals, individual (thick) and across nine tests (thin)", 17
    )
    out.append(f'<rect x="764" y="690" width="28" height="20" fill="{BAND}"/>')
    label(805, 706, "±5% band", 17)
    out.append(f'<rect x="956" y="693" width="14" height="14" fill="{PASS}"/>')
    label(984, 706, "Meets interval and power requirements", 17)
    label(
        26,
        753,
        "Power is the lower estimate for a −5% or +5% shift from zero. Each contract required all nine results to pass.",
        18,
        400,
        TEXT,
    )
    out.append("</g></svg>")
    (HERE / "intervals.svg").write_text("\n".join(out) + "\n")


if __name__ == "__main__":
    emit_csv()
    plot()
