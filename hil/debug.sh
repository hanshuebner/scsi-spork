#!/bin/bash
# debug.sh OUTDIR: the debug pass (TST-11): the board with debug logging on,
# the CD-ROM suite, small commands at ID 4 and a log line for each
# (hil/debug.py).
#
# Holds the board lock, saves the board configuration, runs hil/debug.py,
# then writes the configuration back. Skips (exit 0) when the board is not
# on the lab network or its USB console is missing. Writes summary.md into
# OUTDIR.
#
# Exit code: 0 all checks pass or skipped, 1 a check failed, 2 rig failure.
set -u
. "$(dirname "$0")/lib.sh"
out=${1:?usage: debug.sh OUTDIR}
mkdir -p "$out"
summary=$(cd "$out" && pwd)/summary.md
work=$(mktemp -d)
{
    echo "## Debug pass"
    echo
    echo "| Check | Result | Detail |"
    echo "|---|---|---|"
} > "$summary"

skip() {
    echo "| debug pass | SKIPPED | $* |" >> "$summary"
    cat "$summary"
    rm -rf "$work"
    exit 0
}

# The rig's boards are wireless and belong on the lab network: one that
# does not answer there is broken (a panic on core 1 takes WiFi and USB
# down), not a board without WiFi.
unreachable() {
    board_dump
    echo "| debug pass | **FAIL** | $* |" >> "$summary"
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

python3 "$HIL_DIR/debug.py" | tee -a "$summary"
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
