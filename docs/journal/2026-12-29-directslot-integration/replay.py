"""Generate the recovered parity cases in a scratch directory. No benchmark or ablation."""

import csv
import json
import random
import runpy
import sys
from pathlib import Path

from audit import CLOSURE, S1, git


def source(rev, path):
    return git("show", f"{rev}:{path}").decode()


def prepare(out):
    inputs = out / "pr336_corpora"
    inputs.mkdir(parents=True)
    for script, function, options in [
        ("run_l1_closure_verify", "generate_new_blind_corpora", {"NEW_BLIND": inputs}),
        ("run_pr336_qualify", "ensure_small_block_churn", {"DATA": out}),
    ]:
        path = out / f"{script}.py"
        path.write_text(source(CLOSURE, f"research/exact_ir/scripts/{path.name}"))
        generator = runpy.run_path(str(path))[function]
        generator.__globals__.update(options)
        generator()
    gen = out / "gen_corpora.py"
    gen.write_text(source(S1, "docs/journal/2026-12-27-in-place-inference/scripts/gen_corpora.py"))
    own = runpy.run_path(str(gen))["OWN"]
    for name in ("mixed", "php_empties", "nested", "skew", "churn_giant", "churn_leaves",
                 "churn_records", "text_few", "late_churn"):
        row, n = own[name]
        rng = random.Random(name)
        with (inputs / f"{name}.ndjson").open("w") as f:
            for i in range(n):
                print(json.dumps(row(rng, i), separators=(",", ":")), file=f)

    seen = {}
    for suite in ("l1_new_blind", "l1_closure_panel", "pr336_blind"):
        table = source(CLOSURE, f"research/exact_ir/data/{suite}.tsv")
        for row in csv.DictReader(table.splitlines(), delimiter="\t"):
            name = row["workload"].removeprefix("blind_").removeprefix("pr336_")
            path = inputs / f"{name}.ndjson"
            if row["arm"] != "DirectSlot_L1_only" or not path.exists():
                continue
            assert path.stat().st_size == int(row["bytes"]) + int(row["rows"])
            key = (str(path), row["threads"])
            hashes = tuple(row[k] for k in ("json_hash", "avro_hash", "arrow_hash", "fell_back"))
            assert seen.setdefault(key, hashes) == hashes
    assert len(seen) == 43
    with (out / "inputs.tsv").open("w") as f:
        for key, hashes in seen.items():
            print(*key, *hashes, sep="\t", file=f)

    for name in ("lean_vectors.json", "lean_layer2_vectors.json"):
        (out / name).write_text(source(CLOSURE, f"research/data/{name}"))
    tests = source(CLOSURE, "genson-core/tests/exact_ir_parity.rs")
    vectors = tests[tests.index("fn vec_cfg_to_config"):tests.index("fn load_ndjson")]
    vectors = vectors.replace('env!("CARGO_MANIFEST_DIR")', 'env!("L1_CASES")').replace("../research/data/", "")
    fuzz = tests[tests.index("fn gen_tricky_val"):tests.index("let base = infer_exact_ir_only(&rows")]
    driver = Path(__file__).with_name("driver.rs").read_text()
    (out / "replay.rs").write_text(
        driver + vectors + fuzz + 'check(&format!("fuzz2000 {case}"), &rows, &cfg, threads);\n}}\n'
    )


if __name__ == "__main__":
    if not __debug__:
        raise SystemExit("Run with assertions enabled")
    prepare(Path(sys.argv[1]).resolve())
