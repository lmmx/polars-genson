"""End-to-end provenance, chronology, non-leakage, and replay audit for mechanisms/.

Verifies:
  1. Zero edits outside research/v2_4/results/mechanisms/ since base 0da98b4.
  2. Strict git commit chronology: freeze -> raw capture -> scoring for both Wave 1 & Wave 2.
  3. Cryptographic SHA-256 chains across freeze_m1, c1..c5, m1_summary, m2_calibration,
     freeze_m2, c6_predictions, c6.json.gz, and c6_scores.json.
  4. Non-leakage: no Python/Rust source reads confirmation.json.gz or reserve datasets.
  5. Independent replay of C6 headline metrics from raw c6.json.gz + c6_predictions.json.
"""

import gzip
import hashlib
import json
import math
import statistics
import subprocess
import sys
from pathlib import Path

HERE = Path(__file__).resolve().parent
REPO = HERE.parents[3]
RECORDS = HERE / "records"
BASE = "0da98b4f304488a175dfcc5a2d28453b3403b692"


def sha256(path: Path) -> str:
    h = hashlib.sha256()
    with path.open("rb") as f:
        for chunk in iter(lambda: f.read(1 << 20), b""):
            h.update(chunk)
    return h.hexdigest()


def git(*args: str) -> str:
    return subprocess.check_output(["git", *args], cwd=REPO, text=True).strip()


def check_scope():
    changed = [f for f in git("diff", "--name-only", f"{BASE}..HEAD").splitlines() if f]
    bad = [f for f in changed if not f.startswith("research/v2_4/results/mechanisms/")]
    assert not bad, f"files modified outside mechanisms/: {bad}"
    print(f"[PASS] Scope preserved: {len(changed)} committed files since 0da98b4, all under research/v2_4/results/mechanisms/")


def _first_commit(rel_path: str) -> str:
    out = git("log", "--diff-filter=A", "--format=%H", f"{BASE}..HEAD", "--", rel_path)
    lines = [ln for ln in out.splitlines() if ln]
    assert lines, f"{rel_path} not yet committed"
    return lines[-1]


def _is_strict_ancestor(a: str, b: str) -> bool:
    if a == b:
        return False
    r = subprocess.run(["git", "merge-base", "--is-ancestor", a, b], cwd=REPO)
    return r.returncode == 0


def check_chronology():
    prefix = "research/v2_4/results/mechanisms/records/"
    c_w1_freeze = _first_commit(prefix + "freeze_m1.json")
    c_w1_raw = _first_commit(prefix + "c1.json.gz")
    c_w1_sum = _first_commit(prefix + "m1_summary.json")
    c_w2_freeze = _first_commit(prefix + "freeze_m2.json")
    c_w2_pred = _first_commit(prefix + "c6_predictions.json")
    c_w2_raw = _first_commit(prefix + "c6.json.gz")
    c_w2_scores = _first_commit(prefix + "c6_scores.json")

    assert _is_strict_ancestor(c_w1_freeze, c_w1_raw), "Wave 1 freeze must precede C1-C5 raw capture"
    assert _is_strict_ancestor(c_w1_raw, c_w1_sum), "Wave 1 raw capture must precede m1_summary.json"
    assert c_w2_freeze == c_w2_pred, "freeze_m2.json and c6_predictions.json sealed together"
    assert _is_strict_ancestor(c_w2_pred, c_w2_raw), "Wave 2 prospective predictions must precede C6 raw capture"
    assert _is_strict_ancestor(c_w2_raw, c_w2_scores), "C6 raw capture must precede c6_scores.json"
    # Verify frozen artifacts were never modified after their sealing commits
    for commit, fname in (
        (c_w1_freeze, prefix + "freeze_m1.json"),
        (c_w1_raw, prefix + "c1.json.gz"),
        (c_w2_freeze, prefix + "freeze_m2.json"),
        (c_w2_pred, prefix + "c6_predictions.json"),
        (c_w2_raw, prefix + "c6.json.gz"),
    ):
        assert git("diff", f"{commit}..HEAD", "--", fname) == "", f"{fname} modified after {commit[:7]}"
    print(
        f"[PASS] Git chronology & post-seal immutability verified:\n"
        f"       W1: freeze {c_w1_freeze[:7]} < raw {c_w1_raw[:7]} < summary {c_w1_sum[:7]}\n"
        f"       W2: freeze+pred {c_w2_pred[:7]} < raw {c_w2_raw[:7]} < scores {c_w2_scores[:7]}"
    )


def check_hashes():
    frz1 = json.loads((RECORDS / "freeze_m1.json").read_text())
    cal = json.loads((RECORDS / "m2_calibration.json").read_text())
    frz2 = json.loads((RECORDS / "freeze_m2.json").read_text())
    pred = json.loads((RECORDS / "c6_predictions.json").read_text())
    scores = json.loads((RECORDS / "c6_scores.json").read_text())
    with gzip.open(RECORDS / "c6.json.gz", "rt", encoding="utf-8") as gz:
        c6_raw = json.load(gz)

    assert frz1["base_commit"] == BASE
    assert cal["wave1_freeze_sha256"] == sha256(RECORDS / "freeze_m1.json")
    assert cal["wave1_summary_sha256"] == sha256(RECORDS / "m1_summary.json")
    assert pred["calibration_sha256"] == sha256(RECORDS / "m2_calibration.json")
    assert frz2["calibration_sha256"] == sha256(RECORDS / "m2_calibration.json")
    assert frz2["predictions_sha256"] == sha256(RECORDS / "c6_predictions.json")
    assert c6_raw["freeze_sha256"] == sha256(RECORDS / "freeze_m2.json")
    assert c6_raw["predictions_sha256"] == sha256(RECORDS / "c6_predictions.json")
    assert scores["freeze_sha256"] == sha256(RECORDS / "freeze_m2.json")
    assert scores["predictions_sha256"] == sha256(RECORDS / "c6_predictions.json")
    assert scores["raw_c6_sha256"] == sha256(RECORDS / "c6.json.gz")
    print("[PASS] SHA-256 chain verified end-to-end (freeze_m1 -> m1_summary -> m2_cal -> freeze_m2/c6_pred -> c6.json.gz -> c6_scores)")


def check_non_leakage():
    import ast

    forbidden = ("confirmation.json.gz", "co2-concentration", "ledgerlines")
    for p in sorted(HERE.glob("*.py")):
        if p.name in ("audit.py", "test_m1.py"):
            continue
        tree = ast.parse(p.read_text(), filename=str(p))
        skip_ids = set()
        for node in ast.walk(tree):
            if isinstance(node, (ast.Module, ast.FunctionDef, ast.AsyncFunctionDef, ast.ClassDef)):
                if node.body and isinstance(node.body[0], ast.Expr) and isinstance(node.body[0].value, ast.Constant):
                    skip_ids.add(id(node.body[0].value))
            elif (
                isinstance(node, ast.Assign)
                and len(node.targets) == 1
                and isinstance(node.targets[0], ast.Name)
                and node.targets[0].id == "FORBIDDEN_SOURCES"
            ):
                for sub in ast.walk(node.value):
                    skip_ids.add(id(sub))
        for node in ast.walk(tree):
            if isinstance(node, ast.Constant) and isinstance(node.value, str) and id(node) not in skip_ids:
                for tok in forbidden:
                    assert tok not in node.value, f"forbidden literal {tok!r} in {p.name}"
    for p in sorted(HERE.glob("*.rs")):
        for line in p.read_text().splitlines():
            code = line.split("//", 1)[0]
            for tok in forbidden:
                assert tok not in code, f"forbidden token {tok!r} in {p.name}"
    print("[PASS] Non-leakage verified: zero runtime string literals referencing confirmation/reserve corpora")


def check_c6_replay():
    """Independent replay of C6 Winkler scores & MAE directly from raw c6.json.gz + c6_predictions.json."""
    pred = json.loads((RECORDS / "c6_predictions.json").read_text())
    scores = json.loads((RECORDS / "c6_scores.json").read_text())
    with gzip.open(RECORDS / "c6.json.gz", "rt", encoding="utf-8") as gz:
        raw = json.load(gz)

    k_w = raw["k_warmup"]
    cell_meta = {c["id"]: c for c in pred["cells"] if c["role"] != "solo_canary_audit"}
    in_sup = [cid for cid, m in cell_meta.items() if m["role"] != "out_of_support"]

    def winkler(lo: float, hi: float, y: float) -> float:
        w = hi - lo
        if y < lo:
            return w + 40.0 * (lo - y)
        if y > hi:
            return w + 40.0 * (y - hi)
        return w

    y_by_cid = {}
    for cid in in_sup:
        r = raw["records"][cid]
        if r["regime"] == "warm":
            diffs = []
            for pr in r["procs"]:
                ret = pr["calls"][2 * k_w :]
                ma = statistics.median([c[1] for c in ret if c[0] == 0])
                mb = statistics.median([c[1] for c in ret if c[0] == 1])
                diffs.append(math.log(mb / ma))
            y_by_cid[cid] = 100.0 * (sum(diffs) / len(diffs))
        else:
            ga = [statistics.median([c[1] for c in pr["calls"][2 * k_w :] if c[0] == 0]) for pr in r["procs_a"]]
            gb = [statistics.median([c[1] for c in pr["calls"][2 * k_w :] if c[0] == 0]) for pr in r["procs_b"]]
            y_by_cid[cid] = 100.0 * (sum(math.log(x) for x in gb) / len(gb) - sum(math.log(x) for x in ga) / len(ga))

    for iface in ("I0_naive", "I0_floor", "I2", "I1"):
        ws = [winkler(*pred["predictions"][cid][iface]["ci95_pct"], y_by_cid[cid]) for cid in in_sup]
        aes = [abs(pred["predictions"][cid][iface]["y_hat_pct"] - y_by_cid[cid]) for cid in in_sup]
        mw = sum(ws) / len(ws)
        mae = sum(aes) / len(aes)
        rec = scores["scoreboard_in_support"][iface]
        assert abs(mw - rec["mean_winkler"]) < 1e-9, f"{iface} winkler mismatch: {mw} vs {rec['mean_winkler']}"
        assert abs(mae - rec["mae_pct"]) < 1e-9, f"{iface} mae mismatch: {mae} vs {rec['mae_pct']}"
    print("[PASS] Independent C6 replay matches c6_scores.json to <1e-9 across all four main interfaces")


def main():
    check_scope()
    check_chronology()
    check_hashes()
    check_non_leakage()
    check_c6_replay()
    print("\nALL PROVENANCE, CHRONOLOGY, NON-LEAKAGE & REPLAY AUDITS PASSED.")


if __name__ == "__main__":
    main()
