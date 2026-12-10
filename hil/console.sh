#!/bin/bash
# console.sh ELF LINE: runs LINE as a console line command of the board
# configuration (BCF-80 to BCF-83, the text after `:`) over the debug
# probe, for the rig, which does not connect the controller's USB port.
# Writes the text into the firmware's SPORK_CONSOLE_IN (words 1 to 24),
# then its length into word 0; the firmware runs it when the bus is free
# and clears word 0. Needs the board lock and a free probe.
set -u
. "$(dirname "$0")/lib.sh"

elf=${1:?usage: console.sh ELF LINE}
line=${2:?usage: console.sh ELF LINE}
[ ${#line} -le 96 ] || test_fail "line longer than 96 bytes"
hil_lock
probe_free
addr=$(nm "$elf" | awk '/ SPORK_CONSOLE_IN$/ {print $1}')
[ -n "$addr" ] || rig_fail "no SPORK_CONSOLE_IN in $elf"
words=$(python3 -c 'import sys
b = sys.argv[1].encode()
b += bytes(-len(b) % 4)
print(" ".join("0x%08x" % int.from_bytes(b[i:i + 4], "little") for i in range(0, len(b), 4)))' "$line")
# shellcheck disable=SC2086
"$PROBE_RS" write --probe "$PROBE" --chip "$CHIP" b32 "$(printf '0x%x' $((0x$addr + 4)))" $words > /dev/null 2>&1 \
    || rig_fail "probe-rs write failed"
"$PROBE_RS" write --probe "$PROBE" --chip "$CHIP" b32 "0x$addr" "${#line}" > /dev/null 2>&1 || rig_fail "probe-rs write failed"
for _ in $(seq 1 50); do
    n=$("$PROBE_RS" read --probe "$PROBE" --chip "$CHIP" b32 "0x$addr" 1 2>/dev/null | awk '{print $NF}')
    [ "$((16#${n:-1}))" = 0 ] && exit 0
    sleep 0.2
done
test_fail "the firmware did not take the line command"
