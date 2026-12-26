#!/usr/bin/env python3
"""Strip an integration's AI-attribution footer from a pull request body.

Cloud agent sessions can only write PR bodies through a path that appends a
"Generated with/by" footer and a session link. The `no AI attribution` check
calls this before it reads the body, so the footer never has to be removed by
hand. Only lines matching the check's own pattern are removed, together with
a `---` rule or blank lines left dangling at the end; the rest of the body is
kept byte for byte. The title is never edited: a title that carries
attribution was written that way, and the check still fails it.

Usage: strip_ai_footer.py < body > stripped   (exit 0 always)
"""

import re
import sys

# The one copy of the pattern: check_attribution.py imports it.
PATTERN = re.compile(
    r"Claude-Session:|claude\.ai/code|noreply@anthropic\.com"
    r"|Co-authored-by:.*(Claude|Anthropic|GPT|Gemini|Copilot|Codex)"
    r"|Generated (with|by) \[?(Claude|ChatGPT|Gemini)|🤖",
    re.IGNORECASE,
)


def strip(body: str) -> str:
    """Return body without footer lines and the rule or blanks they leave dangling."""
    lines = body.splitlines()
    kept = [line for line in lines if not PATTERN.search(line)]
    if len(kept) == len(lines):
        return body
    # Drop what the footer leaves dangling at the end: blank lines and a rule.
    while kept and (not kept[-1].strip() or kept[-1].strip() == "---"):
        kept.pop()
    return "\n".join(kept) + ("\n" if kept else "")


if __name__ == "__main__":
    sys.stdout.write(strip(sys.stdin.read()))
