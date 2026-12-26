#!/usr/bin/env python3
"""Fail if a commit, or a pull request's title or body, carries AI attribution.

Run by .github/workflows/no-ai-attribution.yml. Each commit is checked by its author,
its committer and its complete message. What cannot be read is a failure, never a pass.

    check_attribution.py pr   --base SHA --head SHA --metadata pull.json
    check_attribution.py push --before SHA --after SHA

`pr` checks base..head and the title and body in pull.json (the API's answer for the
pull request, read when the check runs). `push` checks everything the push introduced,
before..after, not only its last commit.

Exit status: 0 clean, 1 attribution found, 2 something could not be read.
"""

import argparse
import json
import re
import subprocess
import sys

from strip_ai_footer import PATTERN

# An agent's own identity, whatever its email. Release bots, Dependabot, pre-commit.ci and
# GitHub's merge committer are not agents, nor is a person who shares a first name.
AGENT_IDENTITY = re.compile(
    r"^(Claude|Claude Code|Codex|ChatGPT|Gemini|Gemini CLI|Copilot|GitHub Copilot"
    r"|Cursor|Cursor Agent|(claude|codex|gemini|copilot|cursor)[\w-]*\[bot\]"
    r"|copilot-swe-agent) <",
    re.IGNORECASE,
)


class Unreadable(Exception):
    """Metadata that the check needs and cannot read."""


def git(*args: str) -> str:
    """Return git's output; any failure is Unreadable."""
    run = subprocess.run(["git", *args], capture_output=True, check=False)
    if run.returncode:
        detail = run.stderr.decode(errors="replace").strip()
        raise Unreadable(f"git {' '.join(args)}: {detail}")
    return run.stdout.decode(errors="replace")


def introduced(old: str, new: str) -> list[str]:
    """Return the commits in old..new, both of which must be present."""
    for sha in (old, new):
        if not re.fullmatch(r"[0-9a-f]{40}", sha) or set(sha) == {"0"}:
            raise Unreadable(f"{sha!r} is not a commit: the range is unknown")
        git("cat-file", "-e", f"{sha}^{{commit}}")
    return git("rev-list", f"{old}..{new}").split()


def commit_problems(sha: str) -> list[str]:
    """Return the offending lines of one commit's author, committer and message."""
    text = git("log", "-1", "--format=%an <%ae>%n%cn <%ce>%n%B", sha)
    author, committer, *message = text.split("\n")
    problems = [
        f"{role}: {who}"
        for role, who in (("author", author), ("committer", committer))
        if PATTERN.search(who) or AGENT_IDENTITY.search(who)
    ]
    return problems + [f"message: {line}" for line in message if PATTERN.search(line)]


def metadata_problems(path: str) -> list[str]:
    """Return the offending lines of a pull request's title and body."""
    try:
        with open(path, encoding="utf-8") as file:
            pull = json.load(file)
        title, body = pull["title"], pull["body"]
    except (OSError, ValueError, KeyError, TypeError) as error:
        raise Unreadable(f"pull request metadata: {error!r}") from error
    if not isinstance(title, str) or not isinstance(body, (str, type(None))):
        raise Unreadable("pull request metadata: the title or body is not text")
    return [
        f"{part}: {line}"
        for part, text in (("title", title), ("body", body or ""))
        for line in text.splitlines()
        if PATTERN.search(line)
    ]


def main() -> int:
    """Check what the arguments name and return the exit status."""
    parser = argparse.ArgumentParser()
    events = parser.add_subparsers(dest="event", required=True)
    pr = events.add_parser("pr")
    pr.add_argument("--base", required=True)
    pr.add_argument("--head", required=True)
    pr.add_argument("--metadata", required=True)
    push = events.add_parser("push")
    push.add_argument("--before", required=True)
    push.add_argument("--after", required=True)
    args = parser.parse_args()

    found = 0
    try:
        if args.event == "pr":
            commits = introduced(args.base, args.head)
            if not commits:
                raise Unreadable("the pull request has no commits to check")
            for problem in metadata_problems(args.metadata):
                print(f"::error::pull request {problem}")
                found += 1
        else:
            commits = introduced(args.before, args.after)
        for sha in commits:
            for problem in commit_problems(sha):
                print(f"::error::commit {sha} {problem}")
                found += 1
    except Unreadable as error:
        print(f"::error::cannot check, so failing: {error}")
        return 2
    print(f"{len(commits)} commit(s) checked, {found} problem(s)")
    return 1 if found else 0


if __name__ == "__main__":
    sys.exit(main())
