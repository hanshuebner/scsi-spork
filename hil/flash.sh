#!/bin/bash
# flash.sh ELF [BOARD_BIN]: writes ELF to the board's flash and starts it.
# With BOARD_BIN, first writes that image of the board configuration
# region (`spork-board image`, BCF-1) to the last 8 KiB of the flash:
# 0x101FE000 on the RP2040, 0x103FE000 on the RP2350.
#
# The fast path loads over USB with picotool: the debug probe overwrites
# the first flash sector with zeros and resets the chip, which then finds
# no boot code and starts the ROM's USB bootloader (BOOTSEL); picotool
# writes the board configuration and the firmware and restarts the chip.
# This needs the controller's USB port on the PC and takes about 20 s for
# the RP2040 image. Without picotool, or when no BOOTSEL device appears,
# the probe writes everything over SWD, which takes minutes on the RP2040.
#
# A UF2 file in place of ELF (another firmware, hil/refbench.sh) loads over
# USB only, with the blocks of this board's chip family: 0xe48bff56 for
# the RP2040, 0xe48bff59 (RP2350 Arm) for the RP2350.
set -u
. "$(dirname "$0")/lib.sh"

elf=${1:?usage: flash.sh ELF [BOARD_BIN]}
board=${2:-}
[ -r "$elf" ] || rig_fail "no firmware at $elf"
[ -z "$board" ] || [ -r "$board" ] || rig_fail "no board configuration image at $board"
PICOTOOL=${PICOTOOL:-$(command -v picotool || true)}

hil_lock
probe_free
case $CHIP in
    RP2040) addr=0x101FE000 ;;
    *) addr=0x103FE000 ;;
esac
log "flashing $elf ($(sha256sum < "$elf" | cut -c1-16))"

# This board in BOOTSEL (RP2040 2e8a:0003, RP2350 2e8a:000f), by its
# serial number: the other board of the rig may be in BOOTSEL too.
bootsel_present() { "$PICOTOOL" info --ser "$BOARD_SERIAL" > /dev/null 2>&1; }

enter_bootsel() {
    local zero
    bootsel_present && return 0
    zero=$(mktemp)
    head -c 256 /dev/zero > "$zero"
    # The probe misses a chip that has just restarted: a few tries.
    local rc try
    for try in 1 2 3; do
        timeout 20 "$PROBE_RS" download --probe "$PROBE" --chip "$CHIP" --binary-format bin --base-address 0x10000000 "$zero" 2>&1 | tail -3 >&2
        rc=${PIPESTATUS[0]}
        [ "$rc" = 0 ] && break
        sleep 2
    done
    rm -f "$zero"
    [ "$rc" = 0 ] || return 1
    # The firmware's own restart (chip_restart in lib.sh), the probe's
    # reset as the fallback: after the probe's reset the chip stayed in the
    # flash loader at times, no BOOTSEL device came, and the flash over SWD
    # held the chip halted for minutes, which stalled the other board on
    # the shared host controller (CI run 645).
    local attempt
    for attempt in 1 2; do
        if [ "$attempt" = 1 ]; then chip_restart; else probe_reset || return 1; fi
        for _ in $(seq 1 20); do
            bootsel_present && return 0
            sleep 0.5
        done
        log "no BOOTSEL device after the $([ "$attempt" = 1 ] && echo "chip's restart" || echo "probe's reset")"
    done
    return 1
}

flash_usb() {
    [ -n "$PICOTOOL" ] || return 1
    enter_bootsel || { log "no BOOTSEL device on USB"; return 1; }
    if [ -n "$board" ]; then
        log "board configuration $board at $addr (picotool)"
        timeout 30 "$PICOTOOL" load --ser "$BOARD_SERIAL" -t bin "$board" -o "$addr" 2>&1 | tail -c 200 >&2
        [ "${PIPESTATUS[0]}" = 0 ] || return 1
    fi
    if [ "${elf%.uf2}" != "$elf" ]; then
        local family uf2 rc
        case $CHIP in RP2040) family=0xe48bff56 ;; *) family=0xe48bff59 ;; esac
        uf2=$(mktemp --suffix=.uf2)
        python3 - "$elf" "$family" "$uf2" <<'PY' || { rm -f "$uf2"; return 1; }
import struct, sys
src, family, dst = open(sys.argv[1], 'rb').read(), int(sys.argv[2], 16), sys.argv[3]
blocks = [src[i:i + 512] for i in range(0, len(src), 512)
          if struct.unpack_from('<I', src, i + 8)[0] & 0x2000 and struct.unpack_from('<I', src, i + 28)[0] == family]
assert blocks, f'no blocks of family {family:#x}'
open(dst, 'wb').write(b''.join(blocks))
PY
        timeout 120 "$PICOTOOL" load --ser "$BOARD_SERIAL" -t uf2 "$uf2" 2>&1 | tail -c 200 >&2
        rc=${PIPESTATUS[0]}
        rm -f "$uf2"
        [ "$rc" = 0 ] || return 1
    else
        timeout 90 "$PICOTOOL" load --ser "$BOARD_SERIAL" -t elf "$elf" 2>&1 | tail -c 200 >&2
        [ "${PIPESTATUS[0]}" = 0 ] || return 1
    fi
    echo >&2
    timeout 20 "$PICOTOOL" reboot --ser "$BOARD_SERIAL" 2>&1 | tail -1 >&2
    [ "${PIPESTATUS[0]}" = 0 ] || return 1
}

flash_swd() {
    # The device number before the writes, which leave the chip halted
    # (firmware_reset in lib.sh).
    local before
    before=$(usb_devnum)
    if [ -n "$board" ]; then
        log "board configuration $board at $addr (SWD)"
        timeout 60 "$PROBE_RS" download --probe "$PROBE" --chip "$CHIP" --binary-format bin --base-address "$addr" "$board" 2>&1 | tail -3 >&2
        [ "${PIPESTATUS[0]}" = 0 ] || rig_fail "probe-rs download of the board configuration failed"
    fi
    timeout 400 "$PROBE_RS" download --probe "$PROBE" --chip "$CHIP" "$elf" 2>&1 | tail -3 >&2
    [ "${PIPESTATUS[0]}" = 0 ] || rig_fail "probe-rs download failed"
    firmware_reset "$before" || rig_fail "the firmware does not come up on USB after the probe's resets"
}

t0=$(date +%s)
if flash_usb; then
    log "flashed over USB in $(( $(date +%s) - t0 )) s and restarted"
else
    [ "${elf%.uf2}" = "$elf" ] || rig_fail "the UF2 file did not load over USB"
    log "USB path unavailable; flashing over SWD"
    flash_swd
    log "flashed over SWD in $(( $(date +%s) - t0 )) s and reset"
fi
