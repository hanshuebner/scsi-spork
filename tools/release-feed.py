#!/usr/bin/env python3
"""release-feed.py: the update feed of a release (PLT-119).

  release-feed.py notes VERSION
      Prints the notes of VERSION's section in CHANGELOG.md, one per
      line; fails without the section or without notes.

  release-feed.py feed VERSION DATE OUT [--feed FILE] [--images DIR]
      Writes OUT/releases.json and copies the release's images
      (DIR/scsi-spork-VERSION-CHIP.bin, from release-image.py) into OUT.
      FILE is the feed as published so far (absent or empty for the
      first); its releases stay, an entry of the same version is
      replaced. Fails without the CHANGELOG.md section or without an
      image.

The feed:

  {"releases": [
    {"version": "0.1.5", "date": "2026-12-10", "prerelease": false,
     "notes": ["...", "..."],
     "page": "https://github.com/hanshuebner/scsi-spork/releases/tag/v0.1.5",
     "images": {"rp2040": {"url": "scsi-spork-0.1.5-rp2040.bin",
                           "size": 1654316, "sha256": "<64 hex>",
                           "start": 268435456}}}]}

newest first; `url` is relative to the feed's own URL.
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


def notes(version, changelog):
    """The notes of `version`'s section: `## <version>` with an optional
    ` (<date>)`; its lines starting with `- `, continuation lines joined."""
    out, inside = [], False
    for line in changelog.splitlines():
        m = re.match(r"^## +(\S+)(?: +\(.*\))? *$", line)
        if m:
            inside = m.group(1) == version
            continue
        if not inside:
            continue
        if line.startswith("- "):
            out.append(line[2:].strip())
        elif line.startswith("  ") and out and line.strip():
            out[-1] += " " + line.strip()
    return out


def version_key(v):
    m = re.match(r"^(\d+(?:\.\d+)*)(?:-(.+))?$", v)
    if not m:
        return ((), 0, v)
    nums = tuple(int(x) for x in m.group(1).split("."))
    # A prerelease sorts before its release.
    return (nums, 0 if m.group(2) else 1, m.group(2) or "")


def feed(version, date, out, feed_file, images, changelog):
    n = notes(version, changelog)
    if not n:
        sys.exit(f"CHANGELOG.md has no section '## {version}' with notes")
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
    entry = {"version": version, "date": date, "prerelease": "-" in version,
             "notes": n, "page": PAGE.format(version=version), "images": imgs}
    rels = [r for r in old.get("releases", []) if r.get("version") != version]
    rels.append(entry)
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
    b = sub.add_parser("feed")
    b.add_argument("version")
    b.add_argument("date")
    b.add_argument("out")
    b.add_argument("--feed")
    b.add_argument("--images", default="dist")
    for p in (a, b):
        p.add_argument("--changelog", default=os.path.join(ROOT, "CHANGELOG.md"))
    args = ap.parse_args()
    with open(args.changelog) as f:
        changelog = f.read()
    if args.cmd == "notes":
        n = notes(args.version, changelog)
        if not n:
            sys.exit(f"CHANGELOG.md has no section '## {args.version}' with notes")
        print("\n".join(n))
    else:
        feed(args.version, args.date, args.out, args.feed, args.images, changelog)


if __name__ == "__main__":
    main()
