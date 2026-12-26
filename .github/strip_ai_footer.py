#!/usr/bin/env python3
"""Strip what an integration generates from a pull request body, and nothing else.

Cloud agent sessions can only write PR bodies through a path that adds a "Generated
with/by" footer, a session link, a "Requested by" line and a hidden HTML comment (the
attribution marker). The `no-ai-attribution` check calls this before it reads the body, so
none of them has to be removed by hand. A line goes only if all of it is generated, and
the marker only as far as its own comment. With them go the blank lines and `---` rule
they leave dangling at that end of the body. Everything else is kept byte for byte: prose
that carries attribution stays, and the check then fails it, as it does the title.

Usage: strip_ai_footer.py < body > stripped   (exit 0 always)
"""

import re
import sys

MARKER_NAME = "claude-projects-attribution"

# What the check refuses. The one copy: check_attribution.py imports it.
PATTERN = re.compile(
    r"Claude-Session:|claude\.ai/code|noreply@anthropic\.com"
    r"|Co-authored-by:.*(Claude|Anthropic|GPT|Gemini|Copilot|Codex)"
    r"|Generated (with|by) \[?(Claude|ChatGPT|Gemini)|🤖|" + MARKER_NAME,
    re.IGNORECASE,
)

MARKER = re.compile(
    rf"<!--\s*{MARKER_NAME}\b(?:(?!-->).)*-->", re.IGNORECASE | re.DOTALL
)

# Lines that are generated from end to end.
GENERATED = re.compile(
    r"[\W_]*Generated (with|by) (\[(Claude|ChatGPT|Gemini)[^\]]*\]\([^)]*\)"
    r"|(Claude|ChatGPT|Gemini)( Code| CLI)?)[\W_]*"
    r"|<?https://claude\.ai/code\S*"
    r"|Claude-Session:\s*\S+"
    r"|Co-authored-by:\s*[^<]*<[^>]*>"
    r"|_?Requested by .*\[project thread\]\(https://claude\.ai/code[^)]*\)_?",
    re.IGNORECASE,
)

GONE = "\0"


def is_generated(line: str) -> bool:
    """Say whether the line is attribution from end to end (a human co-author is not)."""
    text = line.strip()
    return bool(PATTERN.search(text) and GENERATED.fullmatch(text))


def strip(body: str) -> str:
    """Return body without its generated lines and marker."""
    lines = MARKER.sub(GONE, body.replace(GONE, "")).split("\n")
    # None for a line that was all generated; a marker beside prose leaves the prose
    kept = [
        None
        if is_generated(line) or (GONE in line and not line.replace(GONE, "").strip())
        else line.replace(GONE, "")
        for line in lines
    ]
    if None not in kept and GONE not in "".join(lines):
        return body

    def trim(end: int, dangling: tuple[str, ...]) -> None:
        """Drop generated lines, with what they leave dangling, from one end."""
        written = [line for line in kept if line is None or line.strip()]
        if written and written[end] is None:
            while kept and (kept[end] is None or kept[end].strip() in dangling):
                kept.pop(end)

    trimmed_end = [line for line in kept if line is None or line.strip()][-1:] == [None]
    trim(-1, ("", "---"))
    trim(0, ("",))
    result = "\n".join(line for line in kept if line is not None)
    return result + "\n" if trimmed_end and result else result


if __name__ == "__main__":
    text = sys.stdin.buffer.read().decode("utf-8", "surrogateescape")
    sys.stdout.buffer.write(strip(text).encode("utf-8", "surrogateescape"))
