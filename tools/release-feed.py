#!/usr/bin/env python3
"""release-feed.py: the update feed of a release (PLT-119).

  release-feed.py notes VERSION
      Prints the notes of VERSION's section in CHANGELOG.md, one per
      line; fails without the section or without its summary.

  release-feed.py markdown VERSION COMMIT [--prev TAG] [--signed]
      Prints the release page's text for VERSION: its summary and notes
      by group, how to install it, where to get help and the link to
      all changes since TAG. --signed: the release has signed images,
      which the web interface installs.

  release-feed.py check
      Checks every section of CHANGELOG.md against
      docs/release-notes.md's format; prints the faults and fails.

  release-feed.py feed VERSION OUT [--feed FILE] [--images DIR]
      Writes OUT/releases.json and copies the release's images
      (DIR/scsi-spork-VERSION-CHIP.bin, from release-image.py) into OUT.
      FILE is the feed as published so far (absent or empty for the
      first); its releases stay, an entry of the same version is
      replaced. Fails without the CHANGELOG.md section or without an
      image. The summary and notes of every release in the feed are
      taken afresh from CHANGELOG.md.

The feed:

  {"releases": [
    {"version": "0.1.5", "date": "2026-12-10", "prerelease": false,
     "summary": "...",
     "sections": [{"title": "Fixed", "notes": ["...", "..."]}],
     "notes": ["...", "..."],
     "page": "https://github.com/hanshuebner/scsi-spork/releases/tag/v0.1.5",
     "images": {"rp2040": {"url": "scsi-spork-0.1.5-rp2040.bin",
                           "size": 1654316, "sha256": "<64 hex>",
                           "start": 268435456}}}]}

newest first; `url` is relative to the feed's own URL. `notes` holds
the notes of all sections in order, for pages that show no sections.
"""

import argparse
import hashlib
import json
import os
import re
import shutil
import sys

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
CHIPS = ("rp2040", "rp2350")
START = 0x10000000
# The release's page with its UF2 files, for boards that install over USB.
PAGE = "https://github.com/hanshuebner/scsi-spork/releases/tag/v{version}"


# The groups of a release's notes, in this order (docs/release-notes.md).
GROUPS = ("Action needed", "New", "Changed", "Fixed")
REPO = "https://github.com/hanshuebner/scsi-spork"
MANUAL = "https://scsi-spork.netzhansa.com/"


def sections(changelog):
    """Every `## ` section of the changelog, in order: a dict with
    `version`, `heading` (the line), `summary` (the paragraph before the
    first group), `sections` ([{"title", "notes"}]), `loose` (notes
    outside a group) and `lines` (the raw lines, numbered)."""
    out, cur, group = [], None, None
    for no, line in enumerate(changelog.splitlines(), 1):
        m = re.match(r"^## +(\S+)(?: +\(.*\))? *$", line)
        if m:
            cur = {"version": m.group(1), "heading": line, "summary": "",
                   "sections": [], "loose": [], "lines": []}
            out.append(cur)
            group = None
            continue
        if cur is None:
            continue
        cur["lines"].append((no, line))
        g = re.match(r"^### +(.+?) *$", line)
        if g:
            group = {"title": g.group(1), "notes": []}
            cur["sections"].append(group)
        elif line.startswith("- "):
            (group["notes"] if group else cur["loose"]).append(line[2:].strip())
        elif line.startswith("  ") and line.strip():
            target = group["notes"] if group else cur["loose"]
            if target:
                target[-1] += " " + line.strip()
        elif line.strip() and group is None and not cur["loose"]:
            cur["summary"] = (cur["summary"] + " " + line.strip()).strip()
    return out


def release(version, changelog):
    """The section of `version`, or None."""
    return next((r for r in sections(changelog) if r["version"] == version), None)


def notes(version, changelog):
    """The notes of `version`'s section, all groups in order."""
    r = release(version, changelog)
    if not r:
        return []
    return r["loose"] + [n for g in r["sections"] for n in g["notes"]]


def check(changelog):
    """The faults of the changelog's sections, as text lines."""
    faults = []
    for r in sections(changelog):
        v, released = r["version"], r["version"] != "Unreleased"
        first = r["lines"][0][0] - 1 if r["lines"] else 0
        if released and not re.match(r"^## +\S+ \(\d{4}-\d\d-\d\d\)$", r["heading"]):
            faults.append(f"{first}: {v}: the heading is not '## <version> (<YYYY-MM-DD>)'")
        if released and not r["summary"]:
            faults.append(f"{first}: {v}: no summary paragraph before the groups")
        if r["loose"]:
            faults.append(f"{first}: {v}: notes outside a '### <group>' heading")
        titles = [g["title"] for g in r["sections"]]
        for t in titles:
            if t not in GROUPS:
                faults.append(f"{first}: {v}: group '{t}' is not one of {', '.join(GROUPS)}")
        known = [t for t in titles if t in GROUPS]
        if known != sorted(set(known), key=GROUPS.index):
            faults.append(f"{first}: {v}: groups out of order or repeated; the order is {', '.join(GROUPS)}")
        for g in r["sections"]:
            if not g["notes"]:
                faults.append(f"{first}: {v}: group '{g['title']}' is empty")
        for no, line in r["lines"]:
            text = re.sub(r"`[^`]*`", "", line)
            if text.count("`"):
                faults.append(f"{no}: unbalanced backtick")
            if re.search(r"[<>*]|\[[^\]]*\]\(|^#(?!## )", text):
                faults.append(f"{no}: Markdown or '<', '>' outside a code span: {line.strip()}")
        for t in [r["summary"]] + [n for g in r["sections"] for n in g["notes"]]:
            if t and not re.search(r"[.!?]$", t.rstrip("`)")):
                faults.append(f"{first}: {v}: not a full sentence: {t[:70]}")
    return faults


def markdown(version, commit, prev, signed, changelog):
    """The release page's text."""
    r = release(version, changelog)
    if not r or not r["summary"]:
        sys.exit(f"CHANGELOG.md has no section '## {version}' with a summary")
    out = [r["summary"], ""]
    for g in r["sections"]:
        out += [f"### {g['title']}", ""] + [f"- {n}" for n in g["notes"]] + [""]
    out += ["### Installing", ""]
    install = ("Hold BOOTSEL while plugging the Pico in, then copy the `.uf2` file for its "
               "chip onto the drive that appears (RPI-RP2 or RP2350).")
    if signed and "-" in version:
        install = ("This is a prerelease for testing; the web interface does not offer it by "
                   "itself. Install the `.bin` file for the chip there with Board → Firmware → "
                   "Install from a file. "
                   "To install it over USB instead: " + install[0].lower() + install[1:])
    elif signed:
        install = ("The web interface installs this release from Board → Firmware. "
                   "To install it over USB instead: " + install[0].lower() + install[1:])
    out += [install, "",
            "| Board | File |", "|---|---|",
            f"| Pico, Pico W | `scsi-spork-{version}-rp2040.uf2` |",
            f"| Pico 2, Pico 2 W | `scsi-spork-{version}-rp2350.uf2` |", ""]
    files = "The `.elf` files are for a debug probe"
    if signed:
        files += ", the `.bin` files are the signed images the web interface installs"
    out += [files + ", and `SHA256SUMS` holds the checksums.", ""]
    out += ["### Help", "",
            f"The [user manual]({MANUAL}) describes the board and its settings. Report problems "
            f"and ask questions in the [issue tracker]({REPO}/issues); the README's "
            "\"Reporting problems\" section says what a report needs and how to turn on "
            "debug logging.", ""]
    tail = f"Built from {commit}."
    if prev:
        tail += f" All changes since {prev}: [{prev}...v{version}]({REPO}/compare/{prev}...v{version})."
    out.append(tail)
    return "\n".join(out) + "\n"


def version_key(v):
    m = re.match(r"^(\d+(?:\.\d+)*)(?:-(.+))?$", v)
    if not m:
        return ((), 0, v)
    nums = tuple(int(x) for x in m.group(1).split("."))
    # A prerelease sorts before its release.
    return (nums, 0 if m.group(2) else 1, m.group(2) or "")


def release_date(r):
    """The date in the heading of section `r`, or None."""
    m = re.search(r"\((\d{4}-\d\d-\d\d)\)$", r["heading"].rstrip())
    return m and m.group(1)


def feed(version, out, feed_file, images, changelog):
    r = release(version, changelog)
    if not r or not r["summary"]:
        sys.exit(f"CHANGELOG.md has no section '## {version}' with a summary")
    if not release_date(r):
        sys.exit(f"CHANGELOG.md has no date in the heading of '## {version}'")
    n = notes(version, changelog)
    old = {"releases": []}
    if feed_file and os.path.exists(feed_file) and os.path.getsize(feed_file):
        with open(feed_file) as f:
            old = json.load(f)
    os.makedirs(out, exist_ok=True)
    imgs = {}
    for chip in CHIPS:
        name = f"scsi-spork-{version}-{chip}.bin"
        src = os.path.join(images, name)
        if not os.path.exists(src):
            continue
        with open(src, "rb") as f:
            data = f.read()
        shutil.copyfile(src, os.path.join(out, name))
        imgs[chip] = {"url": name, "size": len(data),
                      "sha256": hashlib.sha256(data).hexdigest(), "start": START}
    if not imgs:
        sys.exit(f"no image scsi-spork-{version}-<chip>.bin in {images}")
    entry = {"version": version, "date": release_date(r), "prerelease": "-" in version,
             "page": PAGE.format(version=version), "images": imgs}
    rels = [x for x in old.get("releases", []) if x.get("version") != version]
    rels.append(entry)
    # Every release's date and notes as the changelog has them now.
    for x in rels:
        sec = release(x.get("version", ""), changelog)
        if sec and release_date(sec):
            x["date"] = release_date(sec)
        if sec and sec["summary"]:
            x["summary"] = sec["summary"]
            x["sections"] = sec["sections"]
            x["notes"] = notes(x["version"], changelog)
    rels.sort(key=lambda r: version_key(r.get("version", "")), reverse=True)
    with open(os.path.join(out, "releases.json"), "w") as f:
        json.dump({"releases": rels}, f, indent=1)
        f.write("\n")
    print(f"releases.json: {len(rels)} releases, {version} with {len(n)} notes, "
          f"images for {', '.join(imgs)}")


def main():
    ap = argparse.ArgumentParser(description=__doc__.split("\n")[0])
    sub = ap.add_subparsers(dest="cmd", required=True)
    a = sub.add_parser("notes")
    a.add_argument("version")
    m = sub.add_parser("markdown")
    m.add_argument("version")
    m.add_argument("commit")
    m.add_argument("--prev")
    m.add_argument("--signed", action="store_true")
    c = sub.add_parser("check")
    b = sub.add_parser("feed")
    b.add_argument("version")
    b.add_argument("out")
    b.add_argument("--feed")
    b.add_argument("--images", default="dist")
    for p in (a, b, m, c):
        p.add_argument("--changelog", default=os.path.join(ROOT, "CHANGELOG.md"))
    args = ap.parse_args()
    with open(args.changelog) as f:
        changelog = f.read()
    if args.cmd == "notes":
        r = release(args.version, changelog)
        if not r or not r["summary"]:
            sys.exit(f"CHANGELOG.md has no section '## {args.version}' with a summary")
        print("\n".join(notes(args.version, changelog)))
    elif args.cmd == "markdown":
        sys.stdout.write(markdown(args.version, args.commit, args.prev, args.signed, changelog))
    elif args.cmd == "check":
        faults = check(changelog)
        for f in faults:
            print(f"CHANGELOG.md:{f}")
        if faults:
            sys.exit(1)
    else:
        feed(args.version, args.out, args.feed, args.images, changelog)


if __name__ == "__main__":
    main()
