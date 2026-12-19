#!/bin/bash
# usbcheck.sh OUTDIR: the board's USB device over the whole run (PLT-100,
# TST-7): the host's kernel log since smoke.sh wrote OUTDIR/started must
# hold no USB reset of the board, no failed descriptor read and no other
# enumeration error on the board's port. Flashing and restarts only
# disconnect and connect the device; a reset means the host gave up on a
# request the board did not answer, which also stalls its console.
# Writes OUTDIR/usb/summary.md.
#
# Exit code: 0 no trouble, 1 trouble on the board's port, 2 rig failure.
set -u
. "$(dirname "$0")/lib.sh"
out=${1:?usage: usbcheck.sh OUTDIR}
mkdir -p "$out/usb"
summary=$out/usb/summary.md
{
    echo "## USB device"
    echo
    echo "| Check | Result | Detail |"
    echo "|---|---|---|"
} > "$summary"
started=$(cat "$out/started" 2>/dev/null) || rig_fail "no $out/started: the smoke suite did not run"
port=$(cat "$out/usbport" 2>/dev/null)
[ -n "$port" ] || port=$(usb_port) || rig_fail "the board was not on the USB bus at the start or the end of the run"
lines=$(journalctl -k -q --no-pager -o short-iso --since "@$started" 2>/dev/null \
    | grep -E "usb $port: (reset |device descriptor read|device not accepting address|unable to enumerate|.*error -)" )
n=$(printf '%s' "$lines" | grep -c .)
mins=$(( ($(date +%s) - started) / 60 ))
if [ "$n" = 0 ]; then
    echo "| PLT-100 TST-7 no USB resets or enumeration errors of the board | PASS | port $port, $mins min |" >> "$summary"
    rc=0
else
    first=$(printf '%s\n' "$lines" | head -3 | sed -E 's/^([^ ]+) [^ ]+ kernel: /\1 /' | tr '\n' ';' | sed 's/|/\//g')
    echo "| PLT-100 TST-7 no USB resets or enumeration errors of the board | **FAIL** | $n on port $port in $mins min: $first |" >> "$summary"
    rc=1
fi
if usb_port > /dev/null; then
    echo "| PLT-100 TST-7 the board is on the USB bus at the end of the run | PASS | port $port |" >> "$summary"
else
    echo "| PLT-100 TST-7 the board is on the USB bus at the end of the run | **FAIL** | gone from port $port; last: $(journalctl -k -q --no-pager -o short-iso --since "@$started" | grep "usb $port: USB disconnect" | tail -1 | cut -d' ' -f1) |" >> "$summary"
    rc=1
fi
{ echo; echo "**Result: $([ $rc = 0 ] && echo PASS || echo FAIL)**"; } >> "$summary"
cat "$summary"
exit $rc
