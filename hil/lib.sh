# Common settings and helpers of the HIL scripts; sourced, not run.
#
# Exit codes of all HIL scripts: 0 pass, 1 test failure (firmware),
# 2 rig failure (lock, probe, adapter, missing tools).

HIL_DIR=$(cd "$(dirname "$0")" && pwd)

# Exclusive use of the board, the debug probe, RTT, the SCSI rescan and the
# emulated disk. Everyone working on the rig takes this lock, by hand with
# `flock -o /run/lock/spork-board.lock <command>` (-o keeps background
# children of the command from inheriting the lock). The file is root-owned
# and world-writable (tmpfiles.d), so every user can open and lock it.
HIL_LOCK=${HIL_LOCK:-/run/lock/spork-board.lock}
HIL_LOCK_WAIT=${HIL_LOCK_WAIT:-3600}

PROBE_RS=${PROBE_RS:-$(command -v probe-rs || echo /usr/local/bin/probe-rs)}
CHIP=${CHIP:-RP235x}
export NO_COLOR=1
PRIV="sudo -n /usr/local/libexec/spork-hil-priv"

# adapter_paths: sets HOST to the SCSI host number of the AHA-2940UW (driver
# aic7xxx; the number follows the order in which drivers come up at boot and
# changes when the driver is reloaded) and the sysfs paths of ID 3 on it.
# Empty HOST when the adapter is missing.
adapter_paths() {
    local h
    HOST=
    for h in /sys/class/scsi_host/host*; do
        [ "$(cat "$h/proc_name" 2>/dev/null)" = aic7xxx ] && HOST=${h##*host} && break
    done
    SCSI_ADDR=$HOST:0:3:0
    SDEV=/sys/bus/scsi/devices/$SCSI_ADDR
    SPI=/sys/class/spi_transport/target$HOST:0:3
}
adapter_paths
EXPECT_VENDOR=QUANTUM
EXPECT_SECTORS=${EXPECT_SECTORS:-256}

# detect_chip: sets CHIP (probe-rs chip name) and EXPECT_SECTORS (the RAM
# disk at ID 3) from the SYSINFO CHIP_ID register of the board's
# controller, and exports both for the scripts smoke.sh runs. Needs the
# board lock and a free probe.
detect_chip() {
    local id
    id=$(timeout 10 "$PROBE_RS" read --chip RP2040 b32 0x40000000 1 2>/dev/null | awk '{print $2}')
    case "$id" in
        ?0002927) CHIP=RP2040; EXPECT_SECTORS=128 ;;
        *) CHIP=RP235x; EXPECT_SECTORS=256 ;;
    esac
    export CHIP EXPECT_SECTORS
}

log() { printf '%s %s\n' "$(date +%H:%M:%S)" "$*" >&2; }
rig_fail() { log "RIG FAILURE: $*"; exit 2; }
test_fail() { log "TEST FAILURE: $*"; exit 1; }

# Takes the board lock on fd 9 unless the calling script already holds it.
# Background processes started afterwards must close fd 9 (`9>&-`), or they
# keep the lock after the script ends.
hil_lock() {
    if [ -n "${HIL_LOCK_HELD:-}" ]; then return 0; fi
    exec 9<>"$HIL_LOCK" || rig_fail "cannot open $HIL_LOCK"
    if ! flock -n 9; then
        log "waiting for $HIL_LOCK (up to ${HIL_LOCK_WAIT}s)"
        flock -w "$HIL_LOCK_WAIT" 9 || rig_fail "board lock $HIL_LOCK not free after ${HIL_LOCK_WAIT}s"
    fi
    export HIL_LOCK_HELD=1
}

# The probe is a single-user USB device: any probe-rs still attached keeps
# flashing and RTT from working.
probe_free() {
    pids=$(pgrep -x probe-rs || true)
    if [ -n "$pids" ]; then
        ps -o pid,user,args -p "$(echo "$pids" | tr '\n' ',' | sed 's/,$//')" >&2
        rig_fail "debug probe in use by the processes above"
    fi
}

# Block device name (sdX) of the emulated disk, empty when absent.
disk_dev() {
    ls "$SDEV/block" 2>/dev/null || true
}

# The board configuration region (BCF-1), read before a run into
# $work/board-before.bin and written back after it, so the board leaves
# the rig with the configuration it came with (its WiFi network among
# it). Callers set work to a private directory. HIL_KEEP_BOARD=1 leaves
# the run's configuration on the board.
board_region() {
    case $CHIP in
        RP2040) echo 0x101FE000 ;;
        *) echo 0x103FE000 ;;
    esac
}

save_board() {
    local words
    words=$(timeout 30 "$PROBE_RS" read --chip "$CHIP" b32 "$(board_region)" 2048 2>/dev/null) || return 1
    python3 -c '
import struct, sys
w = [int(x, 16) for line in sys.stdin for x in line.split(":", 1)[1].split()]
assert len(w) == 2048
sys.stdout.buffer.write(struct.pack("<2048I", *w))
' <<< "$words" > "$work/board-before.bin" && log "board configuration saved for the end of the run"
}

restore_board() {
    [ -s "$work/board-before.bin" ] && [ -z "${HIL_KEEP_BOARD:-}" ] || return 0
    log "restoring the board configuration the board came with"
    local attempt
    for attempt in 1 2 3; do
        timeout 60 "$PROBE_RS" download --chip "$CHIP" --binary-format bin --base-address "$(board_region)" \
            "$work/board-before.bin" 2>&1 | tail -3 >&2
        if [ "${PIPESTATUS[0]}" = 0 ]; then
            # The reset request takes effect while probe-rs still talks to
            # the chip, which it may report as an error.
            timeout 10 "$PROBE_RS" reset --chip "$CHIP" > /dev/null 2>&1
            return 0
        fi
        sleep 1
    done
    log "restoring the board configuration failed"
}
