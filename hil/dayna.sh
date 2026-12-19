#!/bin/bash
# dayna.sh OUTDIR: the network device suite (NET-, TST-9) with the
# firmware the board runs: a DaynaPORT at SCSI ID 6, driven by the Linux
# host with raw commands against the lab network (hil/dayna.py). On the
# RP2350 (NET-54); the RP2040 skips.
#
# Holds the board lock, saves the board configuration, runs hil/cdrom.py,
# then writes the configuration back. Skips (exit 0) when the board is not
# on the lab network or its USB console is missing. Writes summary.md into
# OUTDIR.
#
# Exit code: 0 all checks pass or skipped, 1 a check failed, 2 rig failure.
set -u
. "$(dirname "$0")/lib.sh"
out=${1:?usage: dayna.sh OUTDIR}
mkdir -p "$out"
summary=$(cd "$out" && pwd)/summary.md
work=$(mktemp -d)
{
    echo "## Network device suite"
    echo
    echo "| Check | Result | Detail |"
    echo "|---|---|---|"
} > "$summary"

skip() {
    echo "| network device suite | SKIPPED | $* |" >> "$summary"
    cat "$summary"
    rm -rf "$work"
    exit 0
}

# The rig's boards are wireless and belong on the lab network: one that
# does not answer there is broken (a panic on core 1 takes WiFi and USB
# down), not a board without WiFi.
unreachable() {
    board_dump
    echo "| network device suite | **FAIL** | $* |" >> "$summary"
    echo
    echo "**Result: FAIL**" >> "$summary"
    cat "$summary"
    rm -rf "$work"
    exit 1
}

[ "$BOARD_CHIP" = RP2040 ] && skip "network devices need a Pico 2 W (NET-54)"
hil_lock
ap_lock shared
probe_free
detect_chip
up=
for _ in $(seq 1 60); do
    if ping -c 1 -W 1 $BOARD_IP > /dev/null 2>&1; then up=1; break; fi
done
[ -n "$up" ] || unreachable "the board does not answer at $BOARD_IP on the lab network"
ls $TTY > /dev/null 2>&1 || skip "no USB console of the board"

save_board || rig_fail "board configuration not saved; not changing it"
finish() {
    restore_board
    rm -rf "$work"
}
trap finish EXIT

python3 "$HIL_DIR/dayna.py" | tee -a "$summary"
rc=${PIPESTATUS[0]}
# A board that stopped answering: where it hangs, before the restore.
[ "$rc" = 1 ] && grep -q 'BOARD FAILURE' "$summary" && board_dump
case $rc in
    0) verdict=PASS ;;
    2) verdict="RIG FAILURE" ;;
    *) verdict=FAIL ;;
esac
{ echo; echo "**Result: $verdict**"; } >> "$summary"
exit "$rc"
