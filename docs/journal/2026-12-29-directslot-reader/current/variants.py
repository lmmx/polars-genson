"""Verify the new reader experiments with journal commits in their ancestry."""
from hashlib import sha256
import sys

from identity import ARMS, BASE, SCHEMA, SUMMARY, TAPE, TESTS, git, source

NEW = [
    "5f16347c1895e41be5e5cf08bd8bfc09a4f39e3b",
    "f74dbb59971491f47dfc6668eda915b9e574339b",
    "aa8d75c967dd0ce500c0ae4c18599ee011735244",
    "54090508e92dc8b1be0a9a62667a7b7c4a659c4b",
    "0ac6bcad7b7e10ebe8a6ee609152641a8146d8c7",
    "729f7d780ad3dccdf1a36a9517c44751073f783e",
]
JOURNAL = "docs/journal/2026-12-29-directslot-"


def check(rev):
    git("merge-base", "--is-ancestor", BASE, rev)
    files = git("diff", "--name-only", BASE, rev).decode().splitlines()
    assert {p for p in files if not p.startswith(JOURNAL)} == {SCHEMA, SUMMARY, TESTS, TAPE}
    for series in ("qualification", "integration"):
        path = JOURNAL + series
        git("diff", "--exit-code", "a9e69b7", rev, "--", path, path + ".md")
    assert source(rev, SCHEMA) == source(ARMS[0][0], SCHEMA)
    assert source(rev, TESTS) == source(ARMS[0][0], TESTS)
    return git("rev-parse", rev + ":genson-core").decode().strip()


def audit():
    print("revision", "core_tree", "binary_diff_sha256_from_336", "binary_diff_sha256_from_held", sep="\t")
    for rev in NEW:
        tree = check(rev)
        changed = set(git("diff", "--name-only", rev + "^", rev).decode().splitlines())
        if rev.startswith(("54090508", "0ac6bcad")):
            # Both trials start from 12, even with 13 and 14 in the history.
            parent = next(r for r in NEW if r.startswith("f74dbb59"))
            only = SUMMARY if rev.startswith("54090508") else TAPE
            assert changed == {SUMMARY, TAPE}
            assert git("diff", "--name-only", parent, rev, "--", "genson-core").decode().splitlines() == [only]
        else:
            assert changed == {TAPE}
        if not rev.startswith("54090508"):
            assert source(rev, SUMMARY) == source(ARMS[2][0], SUMMARY)
        patches = [git("diff", "--binary", "--full-index", base, rev, "--", "genson-core")
                   for base in (BASE, ARMS[0][0])]
        print(rev, tree, *(sha256(p).hexdigest() for p in patches), sep="\t")


if __name__ == "__main__":
    if not __debug__:
        raise SystemExit("Assertions required")
    if len(sys.argv) == 1:
        audit()
    else:
        selected, head = sys.argv[1:]
        rev = git("rev-parse", "--verify", selected + "^{commit}").decode().strip()
        assert rev in NEW + [r for r, _ in ARMS[1:]]
        git("merge-base", "--is-ancestor", rev, head)
        git("diff", "--exit-code", rev, head, "--", "genson-core", "Cargo.toml", "Cargo.lock")
        tree = check(head)
        print("Selected revision", rev, "unchanged core tree", tree)
