#!/usr/bin/env python3
"""Checks the links of the user manual (docs/manual/src): every link to
another page names a file that exists, every #anchor a heading of that
page (as mdBook makes its ids) or, in docs/requirements, a requirement
defined there (`#scf-1`, the anchors tools/mdbook-requirements.py adds),
and every image a file. The table of contents (SUMMARY.md) must list
every page.

    python3 tools/check-manual-links.py
"""
import re
import sys
from pathlib import Path

SRC = Path(__file__).resolve().parent.parent / "docs" / "manual" / "src"
REQ = SRC.parent.parent / "requirements"

sys.path.insert(0, str(Path(__file__).resolve().parent))
REQ_IDS = __import__("check-req-ids")


def requirement_ids(path):
    """The anchors of a requirements file: its requirements' IDs."""
    ids = set()
    for line in path.read_text().splitlines():
        m = REQ_IDS.DEF_ITEM.match(line) or REQ_IDS.DEF_HEAD.match(line)
        if m:
            ids.add(m.group(1).lower())
    return ids
LINK = re.compile(r"!?\[[^\]]*\]\(([^)\s]+)\)|<img[^>]*\ssrc=\"([^\"]+)\"")
FENCE = re.compile(r"^(```|~~~)")


def anchor(heading):
    """The id mdBook gives a heading."""
    h = re.sub(r"<[^>]+>", "", heading).strip().lower()
    h = h.replace("`", "")
    return "".join(c for c in h.replace(" ", "-") if c.isalnum() or c in "-_")


def headings(path):
    ids, seen, fence = set(), {}, False
    for line in path.read_text().splitlines():
        if FENCE.match(line):
            fence = not fence
        if fence:
            continue
        m = re.match(r"^#{1,6}\s+(.*)$", line)
        if m:
            a = anchor(m.group(1))
            n = seen.get(a, 0)
            seen[a] = n + 1
            ids.add(a if n == 0 else f"{a}-{n}")
    return ids


def links(path):
    fence = False
    for no, line in enumerate(path.read_text().splitlines(), 1):
        if FENCE.match(line):
            fence = not fence
        if fence:
            continue
        line = re.sub(r"`[^`]*`", "", line)
        for m in LINK.finditer(line):
            yield no, m.group(1) or m.group(2)


def main():
    problems = []
    pages = sorted(SRC.glob("*.md"))
    ids = {p.name: headings(p) for p in pages}
    for p in pages:
        for no, target in links(p):
            if re.match(r"^[a-z]+:", target):
                continue
            file, _, frag = target.partition("#")
            dest = (p.parent / file).resolve() if file else p
            where = f"{p.relative_to(SRC.parent.parent.parent)}:{no}"
            if not dest.exists():
                problems.append(f"{where}: {target}: no such file")
                continue
            if frag and dest.parent == REQ.resolve():
                if frag not in requirement_ids(dest) | headings(dest):
                    problems.append(f"{where}: {target}: no requirement #{frag}")
            elif frag and dest.suffix == ".md" and frag not in ids.get(dest.name, set()):
                problems.append(f"{where}: {target}: no heading #{frag}")
    listed = set(re.findall(r"\(([^)]+\.md)\)", (SRC / "SUMMARY.md").read_text()))
    for p in pages:
        if p.name != "SUMMARY.md" and p.name not in listed:
            problems.append(f"docs/manual/src/{p.name}: not in SUMMARY.md")
    for x in problems:
        print(x)
    print(f"{len(pages)} pages, {len(problems)} problems")
    return 1 if problems else 0


if __name__ == "__main__":
    sys.exit(main())
