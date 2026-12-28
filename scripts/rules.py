#!/usr/bin/env python3
"""Checks the pages of rules, docs/rules/**/*.md, against the repository. The length of what every session reads is
scripts/check.sh's own step.

A page opens with its title, then says which files it concerns:

    # When the engine draws

    Concerns: `crates/app/src/windowed.rs`, `crates/gpu`

Its rules are the items `- **Name.** ...`; those under `## Not built yet` name what does not exist yet.
Refused: a page of another form or too long, and a rule in force that cites a path or a name that no
file of the repository holds any more. It cannot tell that a rule is true: the review does.

    scripts/rules.py             check every page
    scripts/rules.py <path>...   list the pages that concern these files
"""

import os
import re
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
MOST_WORDS = 1000
CODE = re.compile(r"`([^`\n]+)`")
# A name that only code gives: `Surface::has_room`, `MAX_WAITS`, `has_room()`, `DrawList`.
NAME = re.compile(r"^(?:\w+(?:::|\.))*(\w+)(?:\(\))?$")
CODE_LIKE = re.compile(r"_|::|\(\)|[a-z][A-Z]")
PATH_LIKE = re.compile(r"^(?![~$/])[\w.@-]+(?:/[\w.@*-]+)+/?$")


def tracked(root):
    listed = subprocess.run(
        ["git", "ls-files", "-z", "--cached", "--others", "--exclude-standard"],
        cwd=root, capture_output=True, check=True, text=True,
    ).stdout
    return [name for name in listed.split("\0") if name and (root / name).is_file()]


def words_of(root, files):
    """Every word of the repository's files, Markdown left out: a name that documents alone hold is gone."""
    words = set()
    for name in files:
        if not name.endswith(".md"):
            words.update(re.findall(r"\w+", (root / name).read_text(encoding="utf-8", errors="ignore")))
            words.update(re.findall(r"\w+", name))
    return words


def exists(path, files):
    path = path.rstrip("/")
    if "*" in path:
        pattern = re.compile(re.escape(path).replace(r"\*", "[^/]*") + r"(/|$)")
        return any(pattern.match(name) for name in files)
    return any(name == path or name.startswith(path + "/") for name in files)


def concerned(text):
    line = re.search(r"^Concerns: (.+(?:\n(?!\n).+)*)", text, re.MULTILINE)
    return CODE.findall(line.group(1)) if line else []


def problems_of(text, files, words):
    problems = []
    if not re.match(r"# .+\n", text):
        problems.append("its first line is not a title")
    paths = concerned(text)
    if not paths:
        problems.append("no line `Concerns:` with the files it is about, between backticks")
    problems += [f"it concerns `{path}`, which does not exist" for path in paths if not exists(path, files)]
    in_force = re.split(r"^## Not built yet$", text, flags=re.MULTILINE)[0]
    if "\n- **" not in text:
        problems.append("it holds no rule, `- **Name.** ...`")
    for cited in dict.fromkeys(CODE.findall(in_force)):
        name = NAME.match(cited)
        if PATH_LIKE.match(cited):
            if cited not in paths and not exists(cited, files):
                problems.append(f"`{cited}` does not exist: correct the rule, or move it under `## Not built yet`")
        elif name and CODE_LIKE.search(cited) and name.group(1) not in words:
            problems.append(f"nothing is named `{cited}` any more: correct the rule, or move it under `## Not built yet`")
    count = len(re.sub(r"\]\([^)]*\)", "]", text).split())
    if count > MOST_WORDS:
        problems.append(f"{count} words, more than {MOST_WORDS}: cut it by question")
    return problems


def pages(root):
    return sorted((root / "docs" / "rules").rglob("*.md"))


def from_root(root, path):
    """`path` as a page writes it, from the repository's root, wherever and however it was given: from here or from the
    root, whichever is there, or lacks the fewest folders for a file still to be made, or gone."""
    root = root.resolve()

    def missing(whole):
        return sum(not one.exists() for one in (whole, *whole.parents))

    readings = [whole for whole in (Path(path).resolve(), (root / path).resolve()) if whole.is_relative_to(root)]
    return os.path.relpath(min(readings, key=missing, default=root / path), root)


def concerning(root, asked):
    """The pages that name one of these paths, a folder above it or a file below it."""
    asked = [from_root(root, path) for path in asked]
    found = []
    for page in pages(root):
        for path in concerned(page.read_text(encoding="utf-8")):
            path = path.rstrip("/")
            if any(f"{one}/".startswith(f"{path}/") or f"{path}/".startswith(f"{one}/") or one == "." for one in asked):
                found.append(page.relative_to(root).as_posix())
                break
    return found


def main():
    if sys.argv[1:]:
        print("\n".join(concerning(ROOT, sys.argv[1:])) or "no page concerns them")
        return
    files = tracked(ROOT)
    words = words_of(ROOT, files)
    failed = False
    for page in pages(ROOT):
        for problem in problems_of(page.read_text(encoding="utf-8"), files, words):
            print(f"{page.relative_to(ROOT)}: {problem}", file=sys.stderr)
            failed = True
    sys.exit(1 if failed else 0)


if __name__ == "__main__":
    main()
