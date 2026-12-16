#!/usr/bin/env python3
"""Check requirement IDs across the repository.

Definitions are list items in docs/requirements/*.md that start with an ID
(`- TGT-1:`, `- **CFG-001**`, `- TAP-50 READ(6)`, `- OQ-WEB-8 (...)`) and
open-question headings (`### OQ-DSK-1: ...`). References are IDs anywhere
in the tracked files of the repository, and test-name forms such as
`tgt_77_...` or `tap_80_tap_85_...` in source code.

Checks:
  1. every ID is defined in exactly one place;
  2. every referenced ID is defined;
  3. with --baseline REV, every ID defined at REV is still defined, is
     listed in docs/requirements/traceability.md, or has a prefix listed
     there under "Removed prefixes" (which covers its OQ- IDs too).

Exit status 1 when a check fails.
"""

import argparse
import re
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
REQ_DIR = "docs/requirements"
TRACE = f"{REQ_DIR}/traceability.md"

PREFIXES = (
    "TGT DSK CDR TAP PRN NET TBX CFG PLT PNL INI BRD MIX TRC DIA TST SCF "
    "WEB SAS ACS BCF USB QRK EXR MEC SND DRV BAK"
).split()
OQ_PREFIXES = PREFIXES + ["ACSI"]

PFX = "|".join(PREFIXES)
OQ_PFX = "|".join(OQ_PREFIXES)
ID = rf"(?:OQ-(?:{OQ_PFX})|{PFX})-\d+[a-z]?"

DEF_ITEM = re.compile(rf"^\s*- (?:\*\*)?({ID})(?:\*\*)?(?=[ :(]|$)")
DEF_HEAD = re.compile(rf"^#{{2,4}} ({ID})[: ]")
REF = re.compile(rf"(?<![A-Za-z0-9_-])({ID})(?![A-Za-z0-9])")
TEST_TOKEN = re.compile(
    rf"(?<![a-z0-9])(oq_(?:{OQ_PFX.lower()})|{PFX.lower()})_(\d+)([a-z]?)(?=_)"
)

# Product names that look like requirement IDs, per file.
NOT_IDS = {
    ("docs/research/device-support-survey.md", "CDR-74"),  # NEC CD-ROM drive
}
SKIP_DIRS = ("manuals/",)  # device catalogue: model names, no requirement IDs
SKIP_FILES = ("tools/check-req-ids.py", TRACE)

SOURCE_SUFFIXES = {".rs", ".py", ".sh", ".toml", ".md", ".yml", ".yaml", ".txt", ".ld", ".x"}


def tracked_files():
    out = subprocess.run(
        ["git", "ls-files", "--cached", "--others", "--exclude-standard"], cwd=ROOT, capture_output=True, text=True, check=True
    ).stdout
    for name in out.splitlines():
        p = ROOT / name
        if (
            p.suffix in SOURCE_SUFFIXES
            and p.is_file()
            and not name.startswith(SKIP_DIRS)
            and name not in SKIP_FILES
        ):
            yield name


def definitions(files):
    """files: iterable of (name, text). Returns {id: [(file, line)]}."""
    defs = {}
    for name, text in files:
        if name == TRACE:
            continue
        for n, line in enumerate(text.splitlines(), 1):
            m = DEF_ITEM.match(line) or DEF_HEAD.match(line)
            if m:
                defs.setdefault(m.group(1), []).append((name, n))
    return defs


REMOVED_ROW = re.compile(r"^\| ([A-Z]+)- \|")


def removed_prefixes(trace):
    """Prefixes in the "Removed prefixes" table of the traceability file."""
    found, inside = set(), False
    for line in trace.splitlines():
        if line.startswith("## "):
            inside = line.strip() == "## Removed prefixes"
        elif inside and (m := REMOVED_ROW.match(line)):
            found.add(m.group(1))
    return found


def is_removed(i, removed):
    parts = i.split("-")
    pfx = parts[1] if parts[0] == "OQ" else parts[0]
    return pfx in removed


def req_files_now():
    for p in sorted((ROOT / REQ_DIR).glob("*.md")):
        yield f"{REQ_DIR}/{p.name}", p.read_text(encoding="utf-8")


def req_files_at(rev):
    out = subprocess.run(
        ["git", "ls-tree", "--name-only", rev, f"{REQ_DIR}/"],
        cwd=ROOT, capture_output=True, text=True, check=True,
    ).stdout
    for name in out.splitlines():
        if name.endswith(".md"):
            text = subprocess.run(
                ["git", "show", f"{rev}:{name}"],
                cwd=ROOT, capture_output=True, text=True, check=True,
            ).stdout
            yield name, text


def references():
    refs = {}
    for name in tracked_files():
        text = (ROOT / name).read_text(encoding="utf-8", errors="replace")
        for n, line in enumerate(text.splitlines(), 1):
            for m in REF.finditer(line):
                if (name, m.group(1)) in NOT_IDS:
                    continue
                refs.setdefault(m.group(1), []).append((name, n))
            if name.endswith((".rs", ".py", ".sh")):
                for m in TEST_TOKEN.finditer(line):
                    pfx = m.group(1).upper().replace("_", "-")
                    num = m.group(2) + m.group(3)
                    refs.setdefault(f"{pfx}-{num}", []).append((name, n))
    return refs


def main():
    ap = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    ap.add_argument("--baseline", help="git revision whose definitions must survive")
    args = ap.parse_args()

    ok = True
    defs = definitions(req_files_now())

    dups = {i: locs for i, locs in defs.items() if len(locs) > 1}
    for i, locs in sorted(dups.items()):
        ok = False
        where = ", ".join(f"{f}:{n}" for f, n in locs)
        print(f"duplicate definition {i}: {where}")

    refs = references()
    for i, locs in sorted(refs.items()):
        if i not in defs:
            ok = False
            where = ", ".join(f"{f}:{n}" for f, n in locs[:5])
            more = f" (+{len(locs) - 5})" if len(locs) > 5 else ""
            print(f"undefined {i}: {where}{more}")

    if args.baseline:
        trace = (ROOT / TRACE).read_text(encoding="utf-8") if (ROOT / TRACE).exists() else ""
        traced = set(REF.findall(trace))
        removed = removed_prefixes(trace)
        old = definitions(req_files_at(args.baseline))
        for i in sorted(old):
            if i not in defs and i not in traced and not is_removed(i, removed):
                ok = False
                print(f"{i} defined at {args.baseline} is gone and not in {TRACE}")
        print(f"baseline {args.baseline}: {len(old)} IDs")

    print(f"{len(defs)} IDs defined, {len(refs)} distinct IDs referenced")
    print("OK" if ok else "FAILED")
    return 0 if ok else 1


if __name__ == "__main__":
    sys.exit(main())
