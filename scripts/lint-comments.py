#!/usr/bin/env python3
"""Fails on Rust comments added since `main`. Comments that start with `why:`, safety notes and
license headers pass, and so does a comment that was only moved."""

import re
import subprocess
import sys
from collections import Counter
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
BASE_REFS = ("main", "origin/main")

MARKER = re.compile(r"(?:[Ww][Hh][Yy]:|SAFETY:|# Safety\b)")
LICENSE = re.compile(r"SPDX-License-Identifier|Copyright|Licensed under")
# why: strings, chars and identifiers are matched only so that a `//` inside them is not a comment.
TOKEN = re.compile(
    r"""//[^\n]*|/\*|(?<!\w)[bc]?r(\#*)"[\s\S]*?"\1|"(?:\\[\s\S]|[^"\\])*"|'(?:\\.[^'\n]*|[^\\'\n])'|[^\W\d]\w*"""
)
BLOCK_DELIMITER = re.compile(r"/\*|\*/")
HUNK = re.compile(r"^@@ -(\d+)(?:,(\d+))? \+(\d+)(?:,(\d+))? @@", re.MULTILINE)


def comment_ranges(source):
    position = 0
    while match := TOKEN.search(source, position):
        position = match.end()
        if match[0] == "/*":
            depth = 1
            while depth and (found := BLOCK_DELIMITER.search(source, position)):
                depth += 1 if found[0] == "/*" else -1
                position = found.end()
            if depth:
                position = len(source)
            yield match.start(), position
        elif match[0].startswith("//"):
            yield match.start(), position


def comment_blocks(source):
    """Groups consecutive line comments, so that one marker covers the lines that continue it."""
    blocks = []
    line, counted = 1, 0
    for start, end in comment_ranges(source):
        line += source.count("\n", counted, start)
        counted = start
        raw = source[start:end]
        prefix_match = re.match(r"//[/!]?", raw)
        prefix = prefix_match[0] if prefix_match else None
        own_line = source[source.rfind("\n", 0, start) + 1 : start].strip() == ""
        lines = []
        for index, part in enumerate(raw.split("\n")):
            opening = r"^(?:/{2,}!?|/\*[*!]?)" if index == 0 else r"^\*(?!/)"
            text = re.sub(opening, "", part.strip())
            if not prefix:
                text = re.sub(r"\*/$", "", text)
            lines.append((line + index, text.strip()))
        previous = blocks[-1] if blocks else None
        if (
            prefix
            and own_line
            and previous
            and previous["prefix"] == prefix
            and previous["lines"][-1][0] == line - 1
        ):
            previous["lines"].extend(lines)
        else:
            blocks.append({"start": start, "prefix": prefix if own_line else None, "lines": lines})
    return blocks


def disallowed_comments(source):
    found = []
    for block in comment_blocks(source):
        at_top_of_file = source[: block["start"]].strip() == ""
        allowed = at_top_of_file and any(LICENSE.search(text) for _, text in block["lines"])
        for line, text in block["lines"]:
            if not text:
                continue
            allowed = allowed or bool(MARKER.match(text))
            if not allowed:
                found.append((line, text))
    return found


def git(*args):
    return subprocess.run(
        ["git", *args], cwd=ROOT, check=True, stdout=subprocess.PIPE, encoding="utf-8"
    ).stdout


def merge_base():
    for ref in BASE_REFS:
        found = subprocess.run(
            ["git", "rev-parse", "--verify", "--quiet", ref], cwd=ROOT, stdout=subprocess.DEVNULL
        )
        if found.returncode == 0:
            return git("merge-base", "HEAD", ref).strip()
    sys.exit(f"Comment lint needs one of {', '.join(BASE_REFS)} to compare against in {ROOT}.")


def changed_rust_files(base):
    """Yields (old path, new path); a path is None when the file does not exist on that side."""
    fields = iter(
        git("diff", "--name-status", "--find-renames", "-z", base, "--", "*.rs").split("\0")
    )
    for status in fields:
        if not status:
            continue
        path = next(fields)
        if status.startswith("R"):
            yield path, next(fields)
        elif status == "A":
            yield None, path
        elif status == "D":
            yield path, None
        else:
            yield path, path
    for path in git("ls-files", "--others", "--exclude-standard", "-z", "--", "*.rs").split("\0"):
        if path:
            yield None, path


def diff_lines(base, old_path, new_path, after):
    if old_path is None:
        return set(), set(range(1, after.count("\n") + 2))
    paths = [old_path] if new_path in (None, old_path) else [old_path, new_path]
    diff = git(
        "diff", "--unified=0", "--find-renames", "--no-color", "--no-ext-diff", "--no-textconv",
        base, "--", *paths,
    )
    removed, added = set(), set()
    for old_start, old_count, new_start, new_count in HUNK.findall(diff):
        removed.update(range(int(old_start), int(old_start) + int(old_count or 1)))
        added.update(range(int(new_start), int(new_start) + int(new_count or 1)))
    return removed, added


def main():
    base = merge_base()
    files = list(changed_rust_files(base))
    removed_texts = Counter()
    candidates = []
    for old_path, new_path in files:
        before = git("show", f"{base}:{old_path}") if old_path else ""
        after = (ROOT / new_path).read_text(encoding="utf-8") if new_path else ""
        removed, added = diff_lines(base, old_path, new_path, after)
        removed_texts.update(
            text for line, text in disallowed_comments(before) if line in removed
        )
        candidates.extend(
            (new_path, line, text) for line, text in disallowed_comments(after) if line in added
        )

    violations = []
    for path, line, text in sorted(candidates):
        if removed_texts[text]:
            removed_texts[text] -= 1
        else:
            violations.append((path, line, text))

    if violations:
        print(f"Comment lint failed with {len(violations)} new comment line(s):\n", file=sys.stderr)
        for path, line, text in violations:
            print(f"  {path}:{line}  [no-new-comments]  {text}", file=sys.stderr)
        print(
            '\nDelete the comment. If it explains a non-obvious reason, start it with "why:".',
            file=sys.stderr,
        )
        sys.exit(1)
    print(f"Comment lint passed ({len(files)} changed files checked, 0 new comments).")


if __name__ == "__main__":
    main()
