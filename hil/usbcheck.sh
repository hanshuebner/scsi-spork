#!/bin/bash
# usbcheck.sh OUTDIR: the board's USB device over the whole run (PLT-100,
# TST-7): the host's kernel log since smoke.sh wrote OUTDIR/started must
# hold no failed descriptor read and no other enumeration error on the
# board's port: the firmware did not answer the host. A USB reset the
# board answers is not one: the host resets the device when a restart
# breaks off a request, as one of the board's USB drive in the middle of
# reading it after a change (6 to 9 times a run on the RP2040, CI runs
# 664 to 670).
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
# Errors in the windows where a probe-rs call stopped the cores, and 15 s
# after, are the rig's (hil/probe-rs.sh).
windows=$HIL_STATE/probe-$HIL_BOARD-$(id -un)
journal=$(journalctl -k -q --no-pager -o short-unix --since "@$started" 2>/dev/null \
    | grep -E "usb $port: (device descriptor read|device not accepting address|unable to enumerate|.*error -)")
lines=$(printf '%s\n' "$journal" | python3 -c '
import sys
w = []
try:
    for l in open(sys.argv[1]):
        a, b = l.split()
        w.append((float(a) - 1, float(b) + 15))
except OSError:
    pass
skipped = 0
for l in sys.stdin:
    if not l.strip():
        continue
    t = float(l.split()[0])
    if any(a <= t <= b for a, b in w):
        skipped += 1
        continue
    sys.stdout.write(l)
sys.stderr.write(f"{skipped}\n")' "$windows" 2>"$out/usb/skipped")
skipped=$(cat "$out/usb/skipped" 2>/dev/null || echo 0)
n=$(printf '%s' "$lines" | grep -c .)
mins=$(( ($(date +%s) - started) / 60 ))
if [ "$n" = 0 ]; then
    echo "| PLT-100 TST-7 no enumeration errors of the board | PASS | port $port, $mins min; $skipped while the probe stopped the cores |" >> "$summary"
    rc=0
else
    first=$(printf '%s\n' "$lines" | head -3 | while read -r t _ _ rest; do printf '%s %s; ' "$(date -d "@${t%.*}" +%T)" "$rest"; done | sed 's/|/\//g')
    echo "| PLT-100 TST-7 no enumeration errors of the board | **FAIL** | $n on port $port in $mins min (besides $skipped while the probe stopped the cores): $first |" >> "$summary"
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
