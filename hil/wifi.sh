#!/bin/bash
# wifi.sh OUTDIR [auth|dhcp|scan|all [CASE...]]: the WiFi suite (TST-9) against
# test networks on the lab access point, with the firmware the boards run.
#
# The boards are WIFI_BOARDS (`rp2040 rp2350`), or HIL_BOARD alone. Every
# case runs on all of them at once, on one test network, so the access
# point is taken once for both boards. Holds the boards' locks (in the
# order of WIFI_BOARDS's names sorted, then the access point, as every
# script takes them), saves each board's configuration, runs hil/wifi.py,
# then writes the configurations back, so the boards return to the lab
# network. A board that does not answer on the lab network fails the
# suite (the rig's boards are wireless; one that is not there is broken);
# the suite skips (exit 0) when the lab access point is not set up.
# Writes summary.md into OUTDIR.
#
# Exit code: 0 all checks pass or skipped, 1 a check failed, 2 rig failure.
set -u
. "$(dirname "$0")/lib.sh"
out=${1:?usage: wifi.sh OUTDIR [auth|dhcp|scan|all [CASE...]]}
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

# board_var BOARD NAME: a variable of lib.sh's board table for BOARD.
board_var() {
    (HIL_BOARD=$1; unset HIL_LOCK TTY CHIP; . "$HIL_DIR/lib.sh" && eval "echo \"\$$2\"")
}

# on_board BOARD COMMAND...: a lib.sh function with BOARD's variables and
# its own work directory.
on_board() {
    local b=$1
    shift
    (HIL_BOARD=$b; unset HIL_LOCK TTY CHIP; . "$HIL_DIR/lib.sh"; HIL_LOCK_HELD=1; work=$work/$b; mkdir -p "$work"; "$@")
}

systemctl is-active -q spork-lab-ap || skip "the lab access point (spork-lab-ap.service) is not running"

boards=$(echo ${WIFI_BOARDS:-$HIL_BOARD} | tr ' ' '\n' | sort -u)
for b in $boards; do
    lock=$(board_var "$b" HIL_LOCK) || rig_fail "unknown board $b"
    exec {fd}<>"$lock" || rig_fail "cannot open $lock"
    if ! flock -n "$fd"; then
        log "waiting for $lock (up to ${HIL_LOCK_WAIT}s)"
        flock -w "$HIL_LOCK_WAIT" "$fd" || rig_fail "board lock $lock not free after ${HIL_LOCK_WAIT}s"
    fi
done
export HIL_LOCK_HELD=1
ap_lock exclusive

on=()
spec=
saved=()
finish() {
    local b
    for b in "${saved[@]}"; do on_board "$b" restore_board; done
    rm -rf "$work"
}
trap finish EXIT

for b in $boards; do
    on_board "$b" probe_free || exit 2
    on_board "$b" detect_chip || exit 2
    ip=$(board_var "$b" BOARD_IP)
    # Right after the smoke suite a board is still starting.
    up=
    for _ in $(seq 1 60); do
        if ping -c 1 -W 1 "$ip" > /dev/null 2>&1; then up=1; break; fi
    done
    if [ -z "$up" ]; then
        # A rig board belongs on the lab network; one that does not answer
        # there is broken, not a board without WiFi.
        echo "| WiFi suite ($b) | **FAIL** | the board does not answer at $ip on the lab network |" >> "$summary"
        unreachable=1
        continue
    fi
    on_board "$b" save_board || rig_fail "$b: board configuration not saved; not changing it"
    saved+=("$b")
    on+=("$b")
    spec="$spec$b,$(board_var "$b" TTY),$ip;"
done
if [ ${#on[@]} -eq 0 ]; then
    { echo; echo "**Result: FAIL**"; } >> "$summary"
    cat "$summary"
    exit 1
fi
log "WiFi suite on ${on[*]}"

WIFI_BOARDS=$spec python3 "$HIL_DIR/wifi.py" "${@:-all}" | tee -a "$summary"
rc=${PIPESTATUS[0]}
[ "$rc" = 0 ] && [ -n "${unreachable:-}" ] && rc=1
case $rc in
    0) verdict=PASS ;;
    2) verdict="RIG FAILURE" ;;
    *) verdict=FAIL ;;
esac
{ echo; echo "**Result: $verdict**"; } >> "$summary"
exit "$rc"
