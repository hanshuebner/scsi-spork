#!/bin/bash
# install.sh FW OUTDIR: the web installation suite (TST-13): the build in FW
# (the ELF of the board's chip) made into a UF2 file as CI publishes it,
# converted into the image by the web page's own code (WEB-172e,
# tools/page-uf2-image.cjs) and installed through the web interface
# (hil/install.py).
#
# Holds the board lock, writes the lab board configuration (lab_board in
# hil/lib.sh) and runs hil/install.py; a board that does not join the lab
# network fails. Writes summary.md into OUTDIR.
#
# Exit code: 0 all checks pass or skipped, 1 a check failed, 2 rig failure.
set -u
. "$(dirname "$0")/lib.sh"
fw=${1:?usage: install.sh FW OUTDIR}
out=${2:?usage: install.sh FW OUTDIR}
mkdir -p "$out"
summary=$(cd "$out" && pwd)/summary.md
work=$(mktemp -d)
{
    echo "## Web installation suite"
    echo
    echo "| Check | Result | Detail |"
    echo "|---|---|---|"
} > "$summary"

skip() {
    echo "| web installation suite | SKIPPED | $* |" >> "$summary"
    cat "$summary"
    rm -rf "$work"
    exit 0
}

# The rig's boards are wireless and belong on the lab network: one that
# does not answer there is broken (a panic on core 1 takes WiFi and USB
# down), not a board without WiFi.
unreachable() {
    board_dump
    echo "| web installation suite | **FAIL** | $* |" >> "$summary"
    echo
    echo "**Result: FAIL**" >> "$summary"
    cat "$summary"
    rm -rf "$work"
    exit 1
}

hil_lock
ap_lock shared
probe_free
detect_chip
lab_board || unreachable "the board does not answer at $BOARD_IP within $LAB_JOIN_SECS s of the lab configuration"

finish() {
    # An installation that may still write the flash (PLT-115) ends
    # before the next suite's probe touches the chip: a reset during it
    # leaves the first sector erased and the board in its USB bootloader.
    local i
    for i in $(seq 1 90); do
        ping -c 1 -W 1 $BOARD_IP > /dev/null 2>&1 && break
        sleep 1
    done
    rm -rf "$work"
}
trap finish EXIT

# The image of the board's chip, unsigned (allow-unsigned-firmware is
# set over the console for the run).
case $CHIP in RP2040) elf=$fw/thumbv6m-none-eabi/release/spork; chip=rp2040 ;; *) elf=$fw/thumbv8m.main-none-eabihf/release/spork; chip=rp2350 ;; esac
python3 "$HIL_DIR/../tools/release-image.py" "$chip" "$elf" "$work/spork" >&2 || rig_fail "no image of $elf"
if node "$HIL_DIR/../tools/page-uf2-image.cjs" "$chip" "$work/spork.uf2" "$work/page.bin" "$work/spork.bin" >&2; then
    echo "| page converts the UF2 file | PASS | the image the release tool makes |" >> "$summary"
else
    echo "| page converts the UF2 file | FAIL | see the job log |" >> "$summary"
    cat "$summary"
    exit 1
fi
python3 "$HIL_DIR/install.py" "$work/page.bin" | tee -a "$summary"
rc=${PIPESTATUS[0]}
# A board that stopped answering: where it hangs.
[ "$rc" = 1 ] && grep -q 'BOARD FAILURE' "$summary" && board_dump
case $rc in
    0) verdict=PASS ;;
    2) verdict="RIG FAILURE" ;;
    *) verdict=FAIL ;;
esac
{ echo; echo "**Result: $verdict**"; } >> "$summary"
exit "$rc"
