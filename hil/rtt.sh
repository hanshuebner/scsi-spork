#!/bin/bash
# rtt.sh start ELF LOG PIDFILE | stop PIDFILE
#
# Captures the board's defmt log over RTT (`probe-rs attach`) into LOG in the
# background. The capture runs under the board lock of the caller; start it
# from a script that holds the lock.
set -u
. "$(dirname "$0")/lib.sh"

case "${1:-}" in
start)
    elf=${2:?ELF} out=${3:?LOG} pidfile=${4:?PIDFILE}
    hil_lock
    probe_free
    # fd 9 (the lock) stays with this script; the capture must not inherit it.
    setsid "$PROBE_RS" attach --chip "$CHIP" "$elf" > "$out" 2>&1 < /dev/null 9>&- &
    echo $! > "$pidfile"
    sleep 2
    kill -0 "$(cat "$pidfile")" 2>/dev/null || { tail -5 "$out" >&2; rig_fail "RTT capture did not start"; }
    log "RTT capture running (pid $(cat "$pidfile"))"
    ;;
stop)
    pidfile=${2:?PIDFILE}
    [ -f "$pidfile" ] || exit 0
    pid=$(cat "$pidfile")
    if kill -0 "$pid" 2>/dev/null; then
        kill -INT "$pid"
        for _ in 1 2 3 4 5 6 7 8 9 10; do kill -0 "$pid" 2>/dev/null || break; sleep 0.5; done
        kill -0 "$pid" 2>/dev/null && kill -KILL "$pid"
    fi
    rm -f "$pidfile"
    ;;
*)
    echo "usage: rtt.sh start ELF LOG PIDFILE | stop PIDFILE" >&2; exit 64 ;;
esac
