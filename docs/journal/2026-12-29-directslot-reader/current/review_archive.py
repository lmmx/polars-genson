"""Export checked code-only patches and the three DirectSlot journals from a clean checkout."""
from hashlib import sha256
from io import BytesIO
import json
import os
from pathlib import Path
import subprocess
import sys
import tarfile
import tempfile
import time
import zipfile

from identity import ARMS, BASE, HOLD, PARENT, git

CANDIDATE = "f74dbb59971491f47dfc6668eda915b9e574339b"
D = Path("docs/journal/2026-12-29-directslot-reader")
CURRENT = D / "current"
NAME = "DirectSlot-L1-" + CANDIDATE[:8]


def digest(data):
    return sha256(data).hexdigest()


def checked_patch(base, revision):
    content = git("diff", "--binary", "--full-index", base, revision, "--", "genson-core")
    want = git("rev-parse", revision + ":genson-core").decode().strip()
    assert content and b"diff --git a/genson-core/" in content
    with tempfile.TemporaryDirectory() as tmp:
        env = dict(os.environ, GIT_INDEX_FILE=str(Path(tmp) / "index"))
        subprocess.run(["git", "read-tree", base], env=env, check=True)
        subprocess.run(["git", "apply", "--cached", "-"], input=content, env=env, check=True)
        tree = subprocess.check_output(
            ["git", "write-tree", "--prefix=genson-core/"], env=env, text=True).strip()
        assert tree == want
    return tree, content


def files():
    head = git("rev-parse", "HEAD").decode().strip()
    git("diff", "--exit-code", CANDIDATE, head, "--", "genson-core", "Cargo.toml", "Cargo.lock")
    git("diff", "--exit-code", "HEAD", "--", str(D))
    entries = {}
    paths = []
    for topic in ("reader", "integration", "qualification"):
        path = "docs/journal/2026-12-29-directslot-" + topic
        paths.extend([path, path + ".md"])
    with tarfile.open(fileobj=BytesIO(git("archive", head, *paths)), mode="r:") as archive:
        for item in archive:
            if item.isfile():
                entries[item.name] = archive.extractfile(item).read()
    index = ["patch\tbase\tsubject\tcore_tree\tpatch_sha256"]
    for base in (BASE, ARMS[0][0]):
        tree, patch = checked_patch(base, CANDIDATE)
        name = f"{base[:8]}-to-{CANDIDATE[:8]}.patch"
        assert digest(patch).encode() in entries[str(CURRENT / "variants.tsv")]
        entries[name] = patch
        index.append("\t".join([name, base, CANDIDATE, tree, digest(patch)]))
    for series, root, parent, held in [
        ("initial", D, PARENT, HOLD), ("current", CURRENT, BASE, ARMS[0][0]),
    ]:
        for source in sorted(root.glob("[0-9][0-9]-*/cg.jsonl")):
            a, b = map(json.loads, entries[str(source)].splitlines()[:2])
            assert a["arm"] == parent[:8]
            revision = git("rev-parse", "--verify", b["arm"] + "^{commit}").decode().strip()
            if revision == CANDIDATE:
                continue
            base = parent if revision == held else held
            tree, patch = checked_patch(base, revision)
            name = f"comparisons/{series}/{source.parent.name}.patch"
            entries[name] = patch
            index.append("\t".join([name, base, revision, tree, digest(patch)]))
    entries["patches.tsv"] = ("\n".join(index) + "\n").encode()
    entries["README.md"] = f"""# DirectSlot L1 review

**HOLD** at research head `{head}`. No integration or release approval.

* [Decision, deterministic controls and cloud results]({CURRENT}/README.md)
* [Self-review]({CURRENT}/review.md)
* [Physical triage]({D}/physical.md)
* [Previous HOLD]({D.parent}/2026-12-29-directslot-qualification.md)
* [Earlier reader experiments]({D}.md)
* [Patch identities and exact bases](patches.tsv)

The two top-level patches are independent ways to inspect the same candidate,
`{CANDIDATE}`. Choose **one**. The full
patch starts at #336 `{BASE}`. The smaller reader
delta starts at the held port `{ARMS[0][0]}`.
Each was applied in a fresh temporary index and checked against the
measured `genson-core` Git tree `{tree_of_candidate()}`.

Patches in `comparisons/` document other designs, including rejected ones.
They are not a sequence to apply. See `patches.tsv` for each starting point.
The archive contains journals, scripts and raw observations. To run the
offline checks, use a full project checkout and the four Git histories
specified in the [reproduction guide]({CURRENT}/README.md#offline-checks).
Neither the missing shuffled data nor any built executable is in this archive.
""".encode()
    entries["SHA256SUMS"] = "".join(
        f"{digest(data)}  {name}\n" for name, data in sorted(entries.items())).encode()
    return entries


def tree_of_candidate():
    return git("rev-parse", CANDIDATE + ":genson-core").decode().strip()


def export(folder):
    artifacts = files()
    stamp = time.gmtime(int(git("show", "-s", "--format=%ct", "HEAD")))[:6]
    folder.mkdir(parents=True, exist_ok=True)
    out = folder / (NAME + ".zip")
    with zipfile.ZipFile(out, "x", compression=zipfile.ZIP_DEFLATED) as package:
        for name, data in sorted(artifacts.items()):
            item = zipfile.ZipInfo(NAME + "/" + name, stamp)
            item.compress_type = zipfile.ZIP_STORED if name.endswith(".xz") else zipfile.ZIP_DEFLATED
            item.external_attr = (0o100755 if name.endswith(".sh") else 0o100644) << 16
            package.writestr(item, data)
    with zipfile.ZipFile(out) as package:
        assert package.testzip() is None and len(package.namelist()) == len(artifacts)
        for name, data in artifacts.items():
            assert package.read(NAME + "/" + name) == data
    print(len(artifacts), "files", len(artifacts["patches.tsv"].splitlines()) - 1,
          "verified patches", digest(out.read_bytes()), out)


if __name__ == "__main__":
    if not __debug__:
        raise SystemExit("Assertions required")
    export(Path(sys.argv[1]))
