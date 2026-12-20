#!/bin/bash
# probe-rs.sh ARGS: runs probe-rs (PROBE_RS_REAL) and records when it ran
# in $HIL_STATE/probe-<board>-<user>, one "first last" pair of Unix
# times per call, for hil/usbcheck.sh: every probe-rs call stops the
# chip's cores for a moment, and a USB request of the host that falls in
# that moment goes unanswered, which the host answers with a reset.
# attach and gdb keep running; their first 3 s count.
#
# Every call shares the SWD lock (SWD_LOCK, hil/lib.sh write_lock) while
# it starts: probe-rs lists the USB devices first, which waits as long as
# the other board's firmware is written. attach, gdb and run hold it for
# their first 3 s (they keep running), the rest for the whole call. A write_lock holder's own
# calls (HIL_SWD_LOCK_HELD) take nothing.
real=${PROBE_RS_REAL:?}
log=${HIL_STATE:-/var/lib/spork-hil}/probe-${HIL_BOARD:-rp2040}-$(id -un)
lock=${SWD_LOCK:-/run/lock/spork-swd.lock}
if [ -z "${HIL_SWD_LOCK_HELD:-}" ]; then
    [ -e "$lock" ] || : > "$lock" 2>/dev/null
    exec 6<"$lock" || { echo "probe-rs.sh: cannot open $lock" >&2; exit 2; }
    flock -w "${SWD_LOCK_WAIT:-75}" -s 6 || { echo "probe-rs.sh: SWD lock not free after ${SWD_LOCK_WAIT:-75} s" >&2; exit 2; }
fi
t0=$(date +%s)
case "${1:-}" in
    attach | gdb | run)
        echo "$t0 $((t0 + 3))" >> "$log" 2>/dev/null
        # The lock belongs to the open file, which this background shell
        # shares: its unlock frees it for probe-rs too.
        [ -n "${HIL_SWD_LOCK_HELD:-}" ] || (sleep 3; flock -u 6) < /dev/null > /dev/null 2>&1 9>&- &
        exec "$real" "$@" 6<&-
        ;;
esac
"$real" "$@" 6<&-
rc=$?
echo "$t0 $(date +%s)" >> "$log" 2>/dev/null
exit $rc
