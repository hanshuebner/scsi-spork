#!/bin/bash
# probe-rs.sh ARGS: runs probe-rs (PROBE_RS_REAL) and records when it ran
# in $HIL_STATE/probe-<board>-<user>, one "first last" pair of Unix
# times per call, for hil/usbcheck.sh: every probe-rs call stops the
# chip's cores for a moment, and a USB request of the host that falls in
# that moment goes unanswered, which the host answers with a reset.
# attach and gdb keep running; their first 3 s count.
real=${PROBE_RS_REAL:?}
log=${HIL_STATE:-/var/lib/spork-hil}/probe-${HIL_BOARD:-rp2040}-$(id -un)
t0=$(date +%s)
case "${1:-}" in
    attach | gdb | run)
        echo "$t0 $((t0 + 3))" >> "$log" 2>/dev/null
        exec "$real" "$@"
        ;;
esac
"$real" "$@"
rc=$?
echo "$t0 $(date +%s)" >> "$log" 2>/dev/null
exit $rc
