#!/bin/bash
# flash.sh ELF [BOARD_BIN]: writes ELF to the board's flash over SWD and
# resets the board. With BOARD_BIN, first writes that image of the board
# configuration region (`spork-board image`, BCF-1) to the last 8 KiB of
# the flash: 0x101FE000 on the RP2040, 0x103FE000 on the RP2350.
set -u
. "$(dirname "$0")/lib.sh"

elf=${1:?usage: flash.sh ELF [BOARD_BIN]}
board=${2:-}
[ -r "$elf" ] || rig_fail "no firmware at $elf"

hil_lock
probe_free
if [ -n "$board" ]; then
    [ -r "$board" ] || rig_fail "no board configuration image at $board"
    case $CHIP in
        RP2040) addr=0x101FE000 ;;
        *) addr=0x103FE000 ;;
    esac
    log "board configuration $board at $addr"
    timeout 120 "$PROBE_RS" download --chip "$CHIP" --binary-format bin --base-address "$addr" "$board" 2>&1 | tail -3 >&2
    [ "${PIPESTATUS[0]}" = 0 ] || rig_fail "probe-rs download of the board configuration failed"
fi
log "flashing $elf ($(sha256sum < "$elf" | cut -c1-16))"
timeout 180 "$PROBE_RS" download --chip "$CHIP" "$elf" 2>&1 | tail -3 >&2
[ "${PIPESTATUS[0]}" = 0 ] || rig_fail "probe-rs download failed"
timeout 60 "$PROBE_RS" reset --chip "$CHIP" 2>&1 | tail -3 >&2
[ "${PIPESTATUS[0]}" = 0 ] || rig_fail "probe-rs reset failed"
log "flashed and reset"
