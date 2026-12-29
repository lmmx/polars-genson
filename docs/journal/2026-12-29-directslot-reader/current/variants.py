"""Verify the new reader experiments with journal commits in their ancestry."""
from hashlib import sha256
import sys

from identity import ARMS, BASE, SCHEMA, SUMMARY, TAPE, TESTS, git, source

NEW = [
    "5f16347c1895e41be5e5cf08bd8bfc09a4f39e3b",
    "f74dbb59971491f47dfc6668eda915b9e574339b",
    "aa8d75c967dd0ce500c0ae4c18599ee011735244",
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
        assert git("diff", "--name-only", rev + "^", rev).decode().splitlines() == [TAPE]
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
