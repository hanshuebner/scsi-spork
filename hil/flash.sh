#!/bin/bash
# flash.sh ELF: writes ELF to the board's flash over SWD and resets the board.
set -u
. "$(dirname "$0")/lib.sh"

elf=${1:?usage: flash.sh ELF}
[ -r "$elf" ] || rig_fail "no firmware at $elf"

hil_lock
probe_free
log "flashing $elf ($(sha256sum < "$elf" | cut -c1-16))"
timeout 180 "$PROBE_RS" download --chip "$CHIP" "$elf" 2>&1 | tail -3 >&2
[ "${PIPESTATUS[0]}" = 0 ] || rig_fail "probe-rs download failed"
timeout 60 "$PROBE_RS" reset --chip "$CHIP" 2>&1 | tail -3 >&2
[ "${PIPESTATUS[0]}" = 0 ] || rig_fail "probe-rs reset failed"
log "flashed and reset"
