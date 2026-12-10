#!/bin/bash
# wifi.sh OUTDIR [auth|dhcp|all [CASE...]]: the WiFi suite (TST-9) against
# test networks on the lab access point, with the firmware the board runs.
#
# Holds the board lock, saves the board configuration, runs hil/wifi.py,
# then writes the configuration back, so the board returns to the lab
# network. Skips (exit 0) when the lab access point is not set up or the
# board is not on it. Writes summary.md into OUTDIR.
#
# Exit code: 0 all checks pass or skipped, 1 a check failed, 2 rig failure.
set -u
. "$(dirname "$0")/lib.sh"
out=${1:?usage: wifi.sh OUTDIR [auth|dhcp|all [CASE...]]}
shift
mkdir -p "$out"
summary=$(cd "$out" && pwd)/summary.md
work=$(mktemp -d)
{
    echo "## WiFi suite"
    echo
    echo "| Check | Result | Detail |"
    echo "|---|---|---|"
} > "$summary"

skip() {
    echo "| WiFi suite | SKIPPED | $* |" >> "$summary"
    cat "$summary"
    rm -rf "$work"
    exit 0
}

systemctl is-active -q spork-lab-ap || skip "the lab access point (spork-lab-ap.service) is not running"
hil_lock
ap_lock exclusive
probe_free
detect_chip
# Right after the smoke suite the board is still starting.
up=
for _ in $(seq 1 60); do
    if ping -c 1 -W 1 $BOARD_IP > /dev/null 2>&1; then up=1; break; fi
done
[ -n "$up" ] || skip "the board does not answer at $BOARD_IP on the lab network"

save_board || rig_fail "board configuration not saved; not changing it"
finish() {
    restore_board
    rm -rf "$work"
}
trap finish EXIT

python3 "$HIL_DIR/wifi.py" "${@:-all}" | tee -a "$summary"
rc=${PIPESTATUS[0]}
case $rc in
    0) verdict=PASS ;;
    2) verdict="RIG FAILURE" ;;
    *) verdict=FAIL ;;
esac
{ echo; echo "**Result: $verdict**"; } >> "$summary"
exit "$rc"
