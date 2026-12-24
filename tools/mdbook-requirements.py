#!/usr/bin/env python3
"""mdBook preprocessor of the user manual (docs/manual/book.toml): adds the
requirements (docs/requirements/*.md) to the book as its last part, with
an anchor per requirement (`#scf-1`, `#oq-dsk-6`), and points the
manual's links into docs/requirements at those pages.

In the repository the manual links to the requirement files themselves
(`../../requirements/configuration-files.md#scf-1`), so the links work on
GitHub and code.netzhansa.com too; in the book they go to the added pages
(`requirements/configuration-files.md#scf-1`). Links of the requirement
pages to other files of the repository go to the file on GitHub.

mdBook calls it with `supports <renderer>` and then with the book as JSON
on stdin, and reads the changed book from stdout.
"""

import json
import re
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
REQ = ROOT / "docs" / "requirements"
BLOB = "https://github.com/hanshuebner/scsi-spork/blob/main/"

sys.path.insert(0, str(Path(__file__).resolve().parent))
from importlib import import_module  # noqa: E402

ids = import_module("check-req-ids")
DEF_ITEM, DEF_HEAD = ids.DEF_ITEM, ids.DEF_HEAD

LINK = re.compile(r"(\]\()([^)\s]+)(\))")
FENCE = re.compile(r"^\s*(```|~~~)")
# The overview first, then the documents in its table's order.
ORDER_LINK = re.compile(r"\]\(([a-z-]+\.md)\)")


def anchor(i):
    return i.lower()


def requirement_page(path):
    """The page of one requirements file: an anchor before each
    requirement, links out of the directory to GitHub."""
    out, fence = [], False
    for line in path.read_text().splitlines():
        if FENCE.match(line):
            fence = not fence
        if not fence:
            m = DEF_ITEM.match(line)
            if m:
                at = line.index("- ") + 2
                line = f'{line[:at]}<a id="{anchor(m.group(1))}"></a>{line[at:]}'
            m = DEF_HEAD.match(line)
            if m:
                out.append(f'<a id="{anchor(m.group(1))}"></a>')
                out.append("")
            line = LINK.sub(lambda m: m.group(1) + outward(m.group(2)) + m.group(3), line)
        out.append(line)
    return "\n".join(out) + "\n"


def outward(target):
    """A link of a requirements page: kept within the directory, else to
    the file on GitHub."""
    if re.match(r"^[a-z]+:|^#", target):
        return target
    file, _, frag = target.partition("#")
    dest = (REQ / file).resolve()
    if dest.parent == REQ.resolve() and dest.suffix == ".md":
        return target
    try:
        rel = dest.relative_to(ROOT)
    except ValueError:
        return target
    return BLOB + str(rel) + (f"#{frag}" if frag else "")


def chapter(name, path, source, content, number):
    return {"Chapter": {"name": name, "content": content, "number": number, "sub_items": [],
                        "path": path, "source_path": source, "parent_names": []}}


def title(text, default):
    m = re.search(r"^# (.+)$", text, re.M)
    return m.group(1).strip() if m else default


def into_book(item):
    """The manual's links into docs/requirements go to the book's pages."""
    if isinstance(item, dict) and "Chapter" in item:
        c = item["Chapter"]
        c["content"] = c["content"].replace("](../../requirements/", "](requirements/")
        for s in c["sub_items"]:
            into_book(s)


def main():
    if len(sys.argv) > 1 and sys.argv[1] == "supports":
        sys.exit(0)
    _context, book = json.load(sys.stdin)
    key = "sections" if "sections" in book else "items"
    for item in book[key]:
        into_book(item)
    overview = (REQ / "README.md").read_text()
    order = ["README.md"] + [f for f in ORDER_LINK.findall(overview) if (REQ / f).exists()]
    order += sorted(p.name for p in REQ.glob("*.md") if p.name not in order)
    # One numbered chapter after the manual's, the overview, with a
    # sub-chapter per document: the table of contents folds it away
    # (output.html.fold in book.toml). Unnumbered chapters would be an
    # appendix, which mdBook does not nest.
    n = 1 + sum(1 for i in book[key] if isinstance(i, dict) and "Chapter" in i and i["Chapter"]["number"])
    top = chapter("Requirements", "requirements/README.md", "../../requirements/README.md",
                  requirement_page(REQ / "README.md"), [n])
    for k, f in enumerate(order[1:], 1):
        content = requirement_page(REQ / f)
        sub = chapter(title(content, f), f"requirements/{f}", f"../../requirements/{f}", content, [n, k])
        sub["Chapter"]["parent_names"] = ["Requirements"]
        top["Chapter"]["sub_items"].append(sub)
    book[key].append(top)
    json.dump(book, sys.stdout)


if __name__ == "__main__":
    main()
