#!/usr/bin/env python3
"""Tests for check_attribution.py; run with python3 .github/test_check_attribution.py.

Each test runs the script as the workflow does, on a scratch repository holding
deliberately noncompliant commits beside normal ones.
"""

import json
import os
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

SCRIPT = Path(__file__).resolve().with_name("check_attribution.py")
OWNER = ("Louis Maddox", "louismmx@gmail.com")
GITHUB = ("GitHub", "noreply@github.com")
RELEASE = (
    "github-actions[bot]",
    "41898282+github-actions[bot]@users.noreply.github.com",
)
PRE_COMMIT = (
    "pre-commit-ci[bot]",
    "66853113+pre-commit-ci[bot]@users.noreply.github.com",
)
DEPENDABOT = ("dependabot[bot]", "49699333+dependabot[bot]@users.noreply.github.com")
AGENT = ("Claude", "noreply@anthropic.com")
SESSION = "https://claude.ai/code/session_0123456789abcdef"

BAD_MESSAGES = {
    "co-author": "fix: a\n\nCo-Authored-By: Claude Opus <noreply@anthropic.com>",
    "co-author, other email": "fix: a\n\nCo-authored-by: Codex <a@example.com>",
    "session trailer": f"fix: a\n\nClaude-Session: {SESSION}",
    "session link": f"fix: a\n\nSee {SESSION}\n\nand more",
    "footer": "fix: a\n\nGenerated with [Claude Code](https://example.com)",
    "robot": "fix: a 🤖",
    "hidden marker": "fix: a\n\n<!-- claude-projects-attribution: {} -->",
}


class CheckAttribution(unittest.TestCase):
    """The script's exit status: 0 clean, 1 attribution, 2 unreadable."""

    def setUp(self):
        """Start a repository with one normal commit."""
        scratch = tempfile.TemporaryDirectory()
        self.addCleanup(scratch.cleanup)
        self.dir = Path(scratch.name)
        self.git("init", "-q")
        self.base = self.commit("chore: start")

    def git(self, *args, **env):
        """Run git in the scratch repository, ignoring the user's own configuration."""
        env = {
            **os.environ,
            "GIT_CONFIG_GLOBAL": os.devnull,
            "GIT_CONFIG_NOSYSTEM": "1",
            **env,
        }
        run = subprocess.run(
            ["git", *args], cwd=self.dir, env=env, check=True, capture_output=True
        )
        return run.stdout.decode().strip()

    def commit(self, message, author=OWNER, committer=OWNER):
        """Make an empty commit and return its SHA."""
        self.git(
            "commit",
            "-q",
            "--allow-empty",
            "-m",
            message,
            GIT_AUTHOR_NAME=author[0],
            GIT_AUTHOR_EMAIL=author[1],
            GIT_COMMITTER_NAME=committer[0],
            GIT_COMMITTER_EMAIL=committer[1],
        )
        return self.git("rev-parse", "HEAD")

    def run_script(self, *args):
        """Run the script in the scratch repository; return its status and output."""
        run = subprocess.run(
            [sys.executable, str(SCRIPT), *args],
            check=False,
            cwd=self.dir,
            capture_output=True,
            encoding="utf-8",
        )
        self.assertNotIn("Traceback", run.stderr)
        return run.returncode, run.stdout

    def push(self, before=None, after=None):
        """Check a push of everything since the first commit."""
        after = after or self.git("rev-parse", "HEAD")
        return self.run_script(
            "push", "--before", before or self.base, "--after", after
        )

    def pull(self, title="fix: a", body="What it does.", metadata=None):
        """Check a pull request of everything since the first commit."""
        path = self.dir / "pull.json"
        if metadata is None:
            metadata = json.dumps({"title": title, "body": body})
        path.write_text(metadata, encoding="utf-8")
        head = self.git("rev-parse", "HEAD")
        return self.run_script(
            "pr", "--base", self.base, "--head", head, "--metadata", str(path)
        )

    def test_normal_commits_pass(self):
        """The owner, GitHub's merges and each bot this repository has."""
        self.commit("fix: a")
        self.commit("fix: a (#1)", committer=GITHUB)
        self.commit("chore(release): bump 🐍 -> v1.0.0", RELEASE, RELEASE)
        self.commit(
            f"chore(pre-commit): autoupdate hooks (#2)\n\nCo-authored-by: "
            f"{PRE_COMMIT[0]} <{PRE_COMMIT[1]}>",
            PRE_COMMIT,
            GITHUB,
        )
        self.commit("build(deps): bump a (#3)", DEPENDABOT, GITHUB)
        self.commit("docs: Claude and Gemini named in prose")
        self.commit("fix: b", ("Claude Dupont", "cd@example.com"))
        self.assertEqual(self.push(), (0, "7 commit(s) checked, 0 problem(s)\n"))
        self.assertEqual(self.pull()[0], 0)
        self.assertEqual(self.pull(body=None)[0], 0)

    def test_noncompliant_messages_fail(self):
        """Each kind of trailer or footer, on a push and on a pull request."""
        for name, message in BAD_MESSAGES.items():
            with self.subTest(name):
                self.git("reset", "-q", "--hard", self.base)
                sha = self.commit(message)
                for status, output in (self.push(), self.pull()):
                    self.assertEqual(status, 1)
                    self.assertIn(sha, output)

    def test_agent_identities_fail(self):
        """As author alone and as committer alone, by email or by name."""
        for who in (AGENT, ("Claude", "a@example.com"), ("copilot[bot]", "b@c.d")):
            for role in ("author", "committer"):
                with self.subTest(who=who, role=role):
                    self.git("reset", "-q", "--hard", self.base)
                    self.commit("fix: a", **{role: who})
                    status, output = self.push()
                    self.assertEqual(status, 1)
                    self.assertIn(f"{role}: {who[0]}", output)

    def test_every_commit_of_a_push_is_checked(self):
        """A bad commit is found below the tip, and on a merged side branch."""
        bad = self.commit(BAD_MESSAGES["co-author"])
        self.commit("fix: b")
        self.commit("fix: c")
        status, output = self.push()
        self.assertEqual(status, 1)
        self.assertIn(bad, output)
        self.git("checkout", "-q", "-b", "trunk", self.base)
        self.commit("fix: d")
        tree = self.git("rev-parse", "HEAD^{tree}")
        merge = self.git(
            *("commit-tree", tree, "-p", "HEAD", "-p", bad, "-m", "Merge a"),
            GIT_AUTHOR_NAME=OWNER[0],
            GIT_AUTHOR_EMAIL=OWNER[1],
            GIT_COMMITTER_NAME=GITHUB[0],
            GIT_COMMITTER_EMAIL=GITHUB[1],
        )
        status, output = self.push(after=merge)
        self.assertEqual(status, 1)
        self.assertIn(bad, output)

    def test_history_before_the_range_is_left_alone(self):
        """A violation already published does not fail later work."""
        bad = self.commit(BAD_MESSAGES["co-author"])
        self.commit("fix: b")
        self.assertEqual(self.push(before=bad)[0], 0)

    def test_title_and_body_fail(self):
        """A clean commit does not excuse the pull request's own text."""
        self.commit("fix: a")
        self.assertEqual(self.pull(title="fix: a 🤖")[0], 1)
        self.assertEqual(self.pull(body=f"What it does.\n\n{SESSION}")[0], 1)

    def test_unreadable_metadata_fails(self):
        """An unknown range or an unusable API answer is never a pass."""
        self.assertEqual(self.pull()[0], 2)  # no commits
        self.commit("fix: a")
        for before in ("0" * 40, "1" * 40, "", "HEAD"):
            with self.subTest(before=before):
                # A bare "" would fall back to the default in push()
                head = self.git("rev-parse", "HEAD")
                args = ("push", f"--before={before}", "--after", head)
                self.assertEqual(self.run_script(*args)[0], 2)
        for metadata in ("", "{", "[]", "{}", '{"title": "a"}', '{"title": null}'):
            with self.subTest(metadata=metadata):
                self.assertEqual(self.pull(metadata=metadata)[0], 2)
        head = self.git("rev-parse", "HEAD")
        missing = str(self.dir / "missing.json")
        args = ("pr", "--base", self.base, "--head", head, "--metadata", missing)
        self.assertEqual(self.run_script(*args)[0], 2)


if __name__ == "__main__":
    unittest.main()
