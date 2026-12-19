# Common settings and helpers of the HIL scripts; sourced, not run.
#
# Exit codes of all HIL scripts: 0 pass, 1 test failure (firmware),
# 2 rig failure (lock, probe, adapter, missing tools).

HIL_DIR=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)

# The rig's boards (docs/testing/hil-runner.md), chosen by HIL_BOARD:
# rp2040, the BlueSCSI v2 with a Pico W on the SCSI bus (the default), or
# rp2350, the same board with a Pico 2 W. Each has its own SCSI adapter,
# debug probe, USB console and lock. SCSI_PCI is the PCI address of the
# board's AHA-2940, PROBE probe-rs's probe selector, BOARD_SERIAL the USB
# serial number of the board's firmware and of its BOOTSEL device,
# BOARD_IP its address on the lab access point.
HIL_BOARD=${HIL_BOARD:-rp2040}
case $HIL_BOARD in
    rp2040)
        SCSI_PCI=0000:04:06.0
        PROBE=2e8a:000c:E6613852831C9E32
        BOARD_SERIAL=E6614103E77F932F
        BOARD_IP=10.99.0.2
        BOARD_CHIP=RP2040
        lock=/run/lock/spork-board.lock ;;
    rp2350)
        SCSI_PCI=0000:04:07.0
        PROBE=2e8a:000c:357C72CD2FE72DAA
        BOARD_SERIAL=30CED2E63C03B048
        BOARD_IP=10.99.0.4
        BOARD_CHIP=RP235x
        lock=/run/lock/spork-board-rp2350.lock ;;
    *) echo "HIL_BOARD is rp2040 or rp2350, not $HIL_BOARD" >&2; exit 2 ;;
esac
# The board's USB console, for hil/wifi.py and the suites built on it.
TTY=${TTY:-/dev/serial/by-id/usb-scsi-spork_scsi-spork_$BOARD_SERIAL-*}
export HIL_BOARD SCSI_PCI PROBE BOARD_SERIAL BOARD_IP TTY

# Exclusive use of the board, its debug probe and RTT, its SCSI adapter's
# rescan and the emulated disk. Everyone working on a board
# takes its lock, by hand with
# `flock -o /run/lock/spork-board.lock <command>` (-o keeps background
# children of the command from inheriting the lock). The file is root-owned
# and world-writable (tmpfiles.d), so every user can open and lock it; the
# rp2350 board's lock is created on first use.
HIL_LOCK=${HIL_LOCK:-$lock}
HIL_LOCK_WAIT=${HIL_LOCK_WAIT:-3600}

PROBE_RS_REAL=${PROBE_RS_REAL:-${PROBE_RS:-$(command -v probe-rs || echo /usr/local/bin/probe-rs)}}
# Every call goes through probe-rs.sh, which records when the probe
# stopped the cores (hil/usbcheck.sh).
PROBE_RS=$HIL_DIR/probe-rs.sh
export PROBE_RS_REAL
# The probe-rs chip name of the board; detect_chip checks it against the
# chip that answers.
CHIP=${CHIP:-$BOARD_CHIP}
export NO_COLOR=1
PRIV="sudo -n /usr/local/libexec/spork-hil-priv --pci $SCSI_PCI"

# adapter_paths: sets HOST to the SCSI host number of the board's adapter
# (SCSI_PCI; the number follows the order in which the adapters come up and
# changes when one is reset) and the sysfs paths of ID 3 on it. Empty HOST
# when the adapter is missing.
adapter_paths() {
    local h
    HOST=
    for h in /sys/bus/pci/devices/$SCSI_PCI/host*; do
        [ -e "$h" ] && HOST=${h##*/host}
    done
    SCSI_ADDR=$HOST:0:3:0
    SDEV=/sys/bus/scsi/devices/$SCSI_ADDR
    SPI=/sys/class/spi_transport/target$HOST:0:3
}
adapter_paths
EXPECT_VENDOR=QUANTUM
EXPECT_SECTORS=${EXPECT_SECTORS:-256}

# detect_chip: checks the board's chip (BOARD_CHIP) against the SYSINFO
# CHIP_ID register of the controller that answers on its probe, and sets
# EXPECT_SECTORS (the RAM disk at ID 3); exports CHIP and EXPECT_SECTORS
# for the scripts smoke.sh runs. A chip that does not answer keeps
# BOARD_CHIP. Needs the board lock and a free probe.
detect_chip() {
    local id found
    id=$(timeout 10 "$PROBE_RS" read --probe "$PROBE" --chip RP2040 b32 0x40000000 1 2>/dev/null | awk '{print $2}')
    case "$id" in
        ?0002927) found=RP2040 ;;
        "") found=$BOARD_CHIP ;;
        *) found=RP235x ;;
    esac
    [ "$found" = "$BOARD_CHIP" ] || rig_fail "board $HIL_BOARD answers as $found on probe $PROBE"
    CHIP=$BOARD_CHIP
    case $CHIP in RP2040) EXPECT_SECTORS=128 ;; *) EXPECT_SECTORS=256 ;; esac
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

# ap_lock shared|exclusive: the lab access point (/run/lock/spork-lab-ap.lock,
# tmpfiles.d). The WiFi suite changes its network for both boards and takes
# it exclusive; the suites that reach their board over it share it. Taken
# after the board lock, in every script, so two runs cannot wait for each
# other.
ap_lock() {
    local f=/run/lock/spork-lab-ap.lock mode=-s
    [ "$1" = exclusive ] && mode=-x
    exec 8<>"$f" || rig_fail "cannot open $f"
    if ! flock -n $mode 8; then
        log "waiting for the lab access point ($1, up to ${HIL_LOCK_WAIT}s)"
        flock -w "$HIL_LOCK_WAIT" $mode 8 || rig_fail "lab access point lock not free after ${HIL_LOCK_WAIT}s"
    fi
}

# bench_lock / bench_unlock: one board measures throughput at a time
# (TST-14). Both adapters sit in the lab PC, and two measurements at
# once compete for its CPU and PCI bus: 512-byte writes on the RP2350
# measured 1.40 to 1.70 MB/s in CI with the same firmware, 1.70 alone.
# Opened read-only, so whichever user made the file, every user can
# lock it.
bench_lock() {
    local f=/run/lock/spork-bench.lock
    [ -e "$f" ] || : > "$f" 2>/dev/null
    exec 7<"$f" || rig_fail "cannot open $f"
    if ! flock -n -x 7; then
        log "waiting for the other board's throughput measurement"
        flock -w 600 -x 7 || rig_fail "throughput lock not free after 600 s"
    fi
}

bench_unlock() {
    flock -u 7 2>/dev/null
    exec 7<&-
}

# The probe is a single-user USB device: any probe-rs still attached to it
# keeps flashing and RTT from working. Every probe-rs of the scripts names
# its probe; one that names another board's probe is not in the way.
probe_free() {
    local p
    pids=
    for p in $(pgrep -x probe-rs || true); do
        # `probe-rs list` opens no probe (the next run's smoke suite asks
        # it before taking its lock; CI run 629's WiFi job stopped on it).
        tr '\0' ' ' < "/proc/$p/cmdline" 2>/dev/null | grep -qE '^[^ ]*probe-rs list( |$)' && continue
        if tr '\0' ' ' < "/proc/$p/cmdline" 2>/dev/null | grep -q -- "--probe" &&
            ! tr '\0' ' ' < "/proc/$p/cmdline" | grep -q -- "$PROBE"; then
            continue
        fi
        pids="$pids $p"
    done
    pids=$(echo $pids | tr ' ' '\n')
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
#
# A copy waits in $HIL_STATE/board-<board>.bin until the restore has
# written it back. A run that finds a copy there follows a run that was
# stopped before its restore (a killed shell runs no EXIT trap): the
# board holds that run's test configuration, so the copy, not the board,
# is what this run restores.
HIL_STATE=${HIL_STATE:-/var/lib/spork-hil}
PENDING_BOARD=$HIL_STATE/board-$HIL_BOARD.bin

# INT, TERM and HUP end the script through its EXIT trap, which restores.
trap 'exit 129' HUP
trap 'exit 130' INT
trap 'exit 143' TERM

board_region() {
    case $CHIP in
        RP2040) echo 0x101FE000 ;;
        *) echo 0x103FE000 ;;
    esac
}

save_board() {
    local words
    if [ -s "$PENDING_BOARD" ]; then
        cp "$PENDING_BOARD" "$work/board-before.bin" || return 1
        log "board configuration of a stopped run's start taken from $PENDING_BOARD for the end of the run"
        return 0
    fi
    words=$(timeout 30 "$PROBE_RS" read --probe "$PROBE" --chip "$CHIP" b32 "$(board_region)" 2048 2>/dev/null) || return 1
    python3 -c '
import struct, sys
w = [int(x, 16) for line in sys.stdin for x in line.split(":", 1)[1].split()]
assert len(w) == 2048
sys.stdout.buffer.write(struct.pack("<2048I", *w))
' <<< "$words" > "$work/board-before.bin" || return 1
    if [ -w "$HIL_STATE" ]; then
        cp "$work/board-before.bin" "$PENDING_BOARD.tmp" && chmod 664 "$PENDING_BOARD.tmp" \
            && mv "$PENDING_BOARD.tmp" "$PENDING_BOARD"
    fi
    log "board configuration saved for the end of the run"
}

restore_board() {
    [ -s "$work/board-before.bin" ] && [ -z "${HIL_KEEP_BOARD:-}" ] || return 0
    log "restoring the board configuration the board came with"
    local attempt before
    for attempt in 1 2 3; do
        before=$(usb_devnum)
        timeout 60 "$PROBE_RS" download --probe "$PROBE" --chip "$CHIP" --binary-format bin --base-address "$(board_region)" \
            "$work/board-before.bin" 2>&1 | tail -3 >&2
        if [ "${PIPESTATUS[0]}" = 0 ]; then
            if firmware_reset "$before"; then
                rm -f "$PENDING_BOARD"
                return 0
            fi
            # The write runs again, as the loader may have stopped part
            # way.
            log "the firmware did not come back on USB after the restore (attempt $attempt)"
            continue
        fi
        sleep 1
    done
    log "restoring the board configuration failed"
    firmware_reset || log "the firmware did not come back on USB after the failed restore"
}

# probe_reset: resets the chip through the probe. After a flash write the
# probe's reset at times leaves core 0 where the probe's flash loader
# stopped (CI runs 589, 593, 597: the RP2350's core 0 in lockup at
# 0xeffffffe with the loader's stack, core 1 in the boot ROM; on the rig
# in 1 of 4 rounds of download and reset while the other board's probe
# worked too). DHCSR then shows lockup (bit 19) or halt (bit 17), and a
# system reset request written to AIRCR starts the chip again. (The
# watchdog's trigger does not: the loader leaves the power-on state
# machine's watchdog selection at 0, so it resets nothing.)
# board_dump: both cores' state over the probe (gdb halts them while it
# reads, then detaches) into $out/board-dump.txt, for a board that stopped
# answering: where it hangs, before a restore or flash resets it. The ELF
# comes from $HIL_FW (the CI job's firmware directory, default fw).
board_dump() {
    local elf port=3337 srv dump=$out/board-dump.txt
    case $CHIP in
        RP2040) elf=${HIL_FW:-fw}/thumbv6m-none-eabi/release/spork ;;
        *) elf=${HIL_FW:-fw}/thumbv8m.main-none-eabihf/release/spork ;;
    esac
    [ -r "$elf" ] && command -v gdb-multiarch > /dev/null || { log "no ELF or gdb for the board dump"; return 0; }
    log "the board stopped answering: its cores' state goes to $dump"
    {
        echo "---- $(date +%T) $HIL_BOARD, USB devnum $(usb_devnum)"
        setsid "$PROBE_RS" gdb --probe "$PROBE" --chip "$CHIP" --gdb-connection-string 127.0.0.1:$port < /dev/null > /dev/null 2>&1 9>&- &
        srv=$!
        sleep 3
        timeout 60 gdb-multiarch -q -batch -nx "$elf" -ex "target extended-remote 127.0.0.1:$port" \
            -ex 'info threads' -ex 'thread apply all bt 25' -ex 'thread apply all info registers' -ex 'detach' 2>&1 9>&- \
            | grep -v '^warning'
        kill -INT $srv 2>/dev/null; sleep 1; kill -KILL $srv 2>/dev/null
        sleep 1
        local r=(timeout 10 "$PROBE_RS" read --probe "$PROBE" --chip "$CHIP")
        echo "USB SIE_STATUS, -, BUFF_STATUS; INTR, INTE, -, INTS:"
        "${r[@]}" b32 0x50110050 3 2>/dev/null; "${r[@]}" b32 0x5011008c 4 2>/dev/null
        echo "EP0 SETUP packet; IN and OUT buffer control:"
        "${r[@]}" b32 0x50100000 2 2>/dev/null; "${r[@]}" b32 0x50100080 2 2>/dev/null
        echo "NVIC ISER, ISPR and ICSR of core 0 and core 1:"
        "${r[@]}" --core 0 b32 0xe000e100 1 2>/dev/null; "${r[@]}" --core 0 b32 0xe000e200 1 2>/dev/null; "${r[@]}" --core 0 b32 0xe000ed04 1 2>/dev/null
        "${r[@]}" --core 1 b32 0xe000e100 1 2>/dev/null; "${r[@]}" --core 1 b32 0xe000e200 1 2>/dev/null; "${r[@]}" --core 1 b32 0xe000ed04 1 2>/dev/null
    } >> "$dump" 2>&1
}

# usb_devnum: the host's device number of the board's controller on USB
# while the firmware is enumerated (product a711), else empty.
usb_devnum() {
    local port
    port=$(usb_port) || return 0
    [ "$(cat "/sys/bus/usb/devices/$port/idProduct" 2>/dev/null)" = a711 ] || return 0
    cat "/sys/bus/usb/devices/$port/devnum" 2>/dev/null
}

# usb_new_enum OLD SECS: the firmware enumerates on USB with a device
# number other than OLD within SECS seconds.
usb_new_enum() {
    local n end=$(( $(date +%s) + $2 ))
    while [ "$(date +%s)" -le "$end" ]; do
        n=$(usb_devnum)
        [ -n "$n" ] && [ "$n" != "$1" ] && return 0
        sleep 0.5
    done
    return 1
}

# firmware_reset [DEVNUM]: resets the chip after a flash write; DEVNUM is
# the firmware's USB device number from before the write. Take it before:
# probe-rs leaves the chip halted after a write, the host soon resets the
# silent device, and reading its sysfs attributes then waits for those
# resets (82 s on the rig), during which the halted chip also stalls the
# other board on the shared host controller.
#
# firmware_reset: resets the chip through the probe after a flash write
# and waits for the firmware to enumerate anew on USB. CI run 627: the
# probe's reset left the RP2040's core 0 in a fault inside the probe's
# flash loader (code at 0x20000000, core 1 in the boot ROM), which DHCSR
# shows as running, while the host still listed the old enumeration, so
# neither probe_reset nor the serial number on the bus told. A system
# reset (AIRCR SYSRESETREQ) brings the firmware back.
# chip_restart: the restart the firmware itself makes (bcf::restart): the
# power-on state machine selects everything but the oscillators for the
# watchdog's reset (WDSEL, which the probe's flash loader leaves at 0),
# then the watchdog triggers. Unlike AIRCR SYSRESETREQ it resets the USB
# controller too: after AIRCR the Pico 2 enumerated with timeouts, which
# stalled the other board's USB on the shared host controller.
chip_restart() {
    local psm wd
    case $CHIP in
        RP2040) psm=0x40010008 wd=0x40058000 ;;
        *) psm=0x40018008 wd=0x400d8000 ;;
    esac
    timeout 10 "$PROBE_RS" write --probe "$PROBE" --chip "$CHIP" b32 $psm 0x0001fffc > /dev/null 2>&1
    timeout 10 "$PROBE_RS" write --probe "$PROBE" --chip "$CHIP" b32 $wd 0x80000000 > /dev/null 2>&1
}

firmware_reset() {
    local before=${1-$(usb_devnum)} attempt
    for attempt in 1 2 3; do
        chip_restart
        usb_new_enum "$before" 10 && return 0
        log "no new USB enumeration of the firmware after the chip's restart (attempt $attempt); resetting through the probe"
        probe_reset
        usb_new_enum "$before" 10 && return 0
    done
    return 1
}

probe_reset() {
    local attempt
    for attempt in 1 2 3; do
        timeout 10 "$PROBE_RS" reset --probe "$PROBE" --chip "$CHIP" > /dev/null 2>&1
        # Core 0 read as running 0.5 s after a reset and was in lockup
        # later (rig, 2026-12-18); 2 s tell.
        sleep 2
        core0_stopped || return 0
        log "core 0 stopped after the probe's reset (DHCSR $DHCSR, attempt $attempt); requesting a system reset"
        # VECTKEY and SYSRESETREQ; probe-rs warns that the core runs.
        timeout 10 "$PROBE_RS" write --probe "$PROBE" --chip "$CHIP" b32 0xE000ED0C 0x05FA0004 > /dev/null 2>&1
        sleep 2
        core0_stopped || return 0
    done
    log "core 0 stays stopped after resets (DHCSR $DHCSR)"
    return 1
}

# Core 0 in lockup or halted; sets DHCSR. A probe that does not answer
# counts as not stopped: the callers' checks that follow find that.
core0_stopped() {
    DHCSR=$(timeout 10 "$PROBE_RS" read --probe "$PROBE" --chip "$CHIP" b32 0xE000EDF0 1 2>/dev/null | awk '{print $2}')
    [ -n "$DHCSR" ] && (( 0x$DHCSR & (1 << 17 | 1 << 19) ))
}

# The board's USB device is back within 20 s after a reset (its serial
# number in sysfs; the device leaves the bus at the reset, so the first
# second does not count).
# usb_port: the USB port (sysfs name, such as 9-1) of the board's
# controller, empty while it is not on the bus.
usb_port() {
    local d
    for d in /sys/bus/usb/devices/*; do
        [ "$(cat "$d/serial" 2>/dev/null)" = "$BOARD_SERIAL" ] && { basename "$d"; return 0; }
    done
    return 1
}

