#!/bin/bash
# flash.sh IMAGE [BOARD_BIN]: writes IMAGE to the board's flash over SWD
# and starts it. This is the one way the rig loads firmware.
#
# With BOARD_BIN, first writes that image of the board configuration
# region (`spork-board image`, BCF-1) to the last 8 KiB of the flash:
# 0x101FE000 on the RP2040, 0x103FE000 on the RP2350.
#
# IMAGE is an ELF, or a UF2 file of another firmware (hil/refbench.sh), of
# which the blocks of this board's chip family are written: 0xe48bff56
# for the RP2040, 0xe48bff59 (RP2350 Arm) for the RP2350.
#
# One probe-rs session writes everything as one image at SWD_KHZ and
# restarts the chip (`download --reset`); an ELF's firmware then
# enumerates on USB. Each step runs once, with a timeout of its normal
# time and about half again; a step that fails or overruns is a rig
# failure (exit 2), not something to retry. (A second probe-rs session
# after a write found core 0 in lockup in the flash loader: every call
# then waited for its halt, an 8 KiB write took 34 s, the firmware's 115 s,
# and reads failed.)
set -u
. "$(dirname "$0")/lib.sh"

image=${1:?usage: flash.sh IMAGE [BOARD_BIN]}
board=${2:-}
[ -r "$image" ] || rig_fail "no firmware at $image"
[ -z "$board" ] || [ -r "$board" ] || rig_fail "no board configuration image at $board"

hil_lock
probe_free
case $CHIP in
    RP2040) addr=0x101FE000 family=0xe48bff56 ;;
    *) addr=0x103FE000 family=0xe48bff59 ;;
esac
log "flashing $image ($(sha256sum < "$image" | cut -c1-16))"

t0=$(date +%s)
hex=$(mktemp --suffix=.hex)
trap 'rm -f "$hex"' EXIT
args=("$hex" "$image")
[ "${image%.uf2}" = "$image" ] || args+=("$family")
[ -z "$board" ] || { args+=("$board" "$addr"); log "board configuration $board at $addr"; }
python3 "$HIL_DIR/flash-image.py" "${args[@]}" || rig_fail "no image to write from $image"
# The device number from before the write: reading sysfs while the host
# resets the halted device waits for those resets (82 s on the rig).
write_lock
before=$(usb_devnum)
timeout "$IMAGE_WRITE_SECS" "$PROBE_RS" download --reset --speed "$SWD_KHZ" --probe "$PROBE" --chip "$CHIP" \
    --binary-format hex "$hex" 2>&1 | tail -3 >&2
[ "${PIPESTATUS[0]}" = 0 ] || rig_fail "writing $image over SWD failed or took longer than $IMAGE_WRITE_SECS s"
if [ "${image%.uf2}" = "$image" ]; then
    if ! usb_new_enum "$before" "$ENUM_SECS"; then
        # Where the chip is, into the job log: the RP2040 came up after
        # 12 s instead of 1.3 s in 2 of about 25 flashes (2026-12-20).
        out=$(mktemp -d)
        board_dump "$image"
        cat "$out/board-dump.txt" >&2 2>/dev/null
        rm -rf "$out"
        rig_fail "the firmware did not enumerate on USB within $ENUM_SECS s of the restart"
    fi
fi
write_unlock
log "flashed over SWD in $(( $(date +%s) - t0 )) s and started"
