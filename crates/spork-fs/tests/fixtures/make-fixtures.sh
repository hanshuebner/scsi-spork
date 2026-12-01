#!/bin/bash
# Builds the test card images in this directory with the macOS file system
# drivers (hdiutil, newfs_msdos, newfs_exfat). Run on macOS; the tests read
# the gzipped results, so they run anywhere.
#
# Every image holds the same tree; file contents follow `pattern` (also in
# tests/common/mod.rs), so the tests check every byte.
set -euo pipefail

here=$(cd "$(dirname "$0")" && pwd)
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT

# pattern SIZE SEED [START] [END] — bytes START..END of a SIZE-byte file.
pattern() {
    python3 -c '
import sys
size, seed = int(sys.argv[1]), int(sys.argv[2])
start = int(sys.argv[3]) if len(sys.argv) > 3 else 0
end = int(sys.argv[4]) if len(sys.argv) > 4 else size
sys.stdout.buffer.write(bytes((((i >> 9) * 31 + (i & 511) * 7 + seed) & 0xFF) for i in range(start, end)))
' "$@"
}

populate() {
    local v=$1
    touch "$v/.metadata_never_index"
    pattern 70000 1 > "$v/HD10_512.hda"
    pattern 1234 2 > "$v/A long file name for an image file.img"
    pattern 600 3 > "$v/hidden.img"
    chflags hidden "$v/hidden.img"
    pattern 1024 4 > "$v/readonly.img"
    chflags uchg "$v/readonly.img"
    mkdir "$v/Sub Dir"
    pattern 5000 5 > "$v/Sub Dir/CD3-a.iso"
    mkdir "$v/Sub Dir/Nested"
    pattern 513 6 > "$v/Sub Dir/Nested/deep.bin"
    # frag.img grows after other files took the clusters behind it.
    pattern 141072 7 0 65536 > "$v/frag.img"
    pattern 1 8 > "$v/spacer1.bin"
    pattern 141072 7 65536 131072 >> "$v/frag.img"
    pattern 1 9 > "$v/spacer2.bin"
    pattern 141072 7 131072 141072 >> "$v/frag.img"
    : > "$v/empty.img"
    for i in $(seq -w 0 19); do
        pattern 100 "$((10#$i + 20))" > "$v/file$i.txt"
    done
    pattern 300 40 > "$v/Übergrößenträger.img"
    pattern 200 41 > "$v/$(printf 'n%.0s' $(seq 1 130)).img"
    rm -rf "$v/.fseventsd" "$v/.Spotlight-V100"
}

# build NAME SIZE LAYOUT FS
build() {
    local name=$1 size=$2 layout=$3 fs=$4
    hdiutil create -quiet -size "$size" -layout "$layout" -fs "$fs" \
        -volname TESTVOL -o "$work/$name" >/dev/null 2>&1
    local mnt
    mnt=$(hdiutil attach "$work/$name.dmg" 2>/dev/null | awk -F'\t' '/\/Volumes\// {print $NF}')
    populate "$mnt"
    hdiutil detach -quiet "$mnt" 2>/dev/null
    gzip -9 -n -c "$work/$name.dmg" > "$here/$name.img.gz"
}

build fat12-raw 1440k NONE "MS-DOS FAT12"
build fat16-mbr 16m MBRSPUD "MS-DOS FAT16"
build fat32-mbr 40m MBRSPUD "MS-DOS FAT32"
build exfat-mbr 16m MBRSPUD ExFAT
build exfat-gpt 16m GPTSPUD ExFAT
ls -l "$here"/*.img.gz
