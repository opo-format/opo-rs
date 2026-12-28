#!/usr/bin/env python3
"""Changelog fragments (changelog.d/*.md) for CHANGELOG.md.

  python3 ci/changelog.py check            every fragment is a paragraph or bullets
  python3 ci/changelog.py gather X.Y.Z     write a `## X.Y.Z` section at the top, delete the fragments
  python3 ci/changelog.py notes X.Y.Z      print the section of that version (the release notes)

A fragment starts with `**` or `- `. Fragments that start `**Breaking for applications.**`
come first in a section; the others follow, sorted by file name.
"""
import pathlib
import re
import sys

ROOT = pathlib.Path(__file__).resolve().parent.parent
FRAG = ROOT / "changelog.d"
LOG = ROOT / "CHANGELOG.md"
VERSION = re.compile(r"\d+\.\d+\.\d+")


def fragments():
    return sorted(p for p in FRAG.glob("*.md") if p.name != "README.md")


def body(path):
    text = path.read_text(encoding="utf-8").strip("\n")
    if not text.strip():
        raise ValueError("the file is empty")
    if not (text.startswith("**") or text.startswith("- ")):
        raise ValueError("the entry must start with `**` or `- `")
    return text


def check():
    bad = 0
    for p in fragments():
        try:
            body(p)
        except ValueError as e:
            print(f"{p.relative_to(ROOT)}: {e}")
            bad += 1
    print(f"changelog fragments: {len(fragments())} checked, {bad} wrong")
    return 1 if bad else 0


def gather(version):
    if not VERSION.fullmatch(version):
        print("give the version as X.Y.Z")
        return 2
    files = fragments()
    if not files:
        print("changelog: no fragments")
        return 0
    entries = []
    for p in files:
        try:
            entries.append((p, body(p)))
        except ValueError as e:
            print(f"{p.relative_to(ROOT)}: {e}")
            return 1
    entries.sort(key=lambda pb: (not pb[1].startswith("**Breaking for applications."), pb[0].name))
    section = f"## {version}\n\n" + "\n\n".join(b for _, b in entries) + "\n\n"
    text = LOG.read_text(encoding="utf-8")
    if re.search(rf"^## {re.escape(version)}$", text, re.M):
        print(f"CHANGELOG.md already has a section {version}")
        return 1
    first = re.search(r"^## ", text, re.M)
    at = first.start() if first else len(text)
    LOG.write_text(text[:at] + section + text[at:], encoding="utf-8")
    for p, _ in entries:
        p.unlink()
    print(f"changelog: {len(entries)} fragments into {version}")
    return 0


def notes(version):
    text = LOG.read_text(encoding="utf-8")
    m = re.search(rf"^## {re.escape(version)}\n(.*?)(?=^## |\Z)", text, re.M | re.S)
    if not m or not m[1].strip():
        return 1
    print(m[1].strip())
    return 0


if __name__ == "__main__":
    a = sys.argv[1:]
    if a[:1] == ["check"]:
        sys.exit(check())
    if a[:1] == ["gather"] and len(a) == 2:
        sys.exit(gather(a[1]))
    if a[:1] == ["notes"] and len(a) == 2:
        sys.exit(notes(a[1]))
    print(__doc__)
    sys.exit(2)
