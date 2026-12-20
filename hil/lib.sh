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
# Loading firmware (hil/flash.sh, board_write): one probe-rs session
# writes at SWD_KHZ and restarts the chip (probe-rs's default of 1 MHz
# wrote the RP2350's firmware in 256 s, 10 MHz in 41 s). The timeouts are
# the normal times and about half again; a step that overruns them is a
# rig failure, not retried.
SWD_KHZ=${HIL_SWD_KHZ:-10000}
# Normal times on the rig: the firmware 37 s on the RP2040, 43 s on the
# RP2350; the board configuration 2 s; USB enumeration 0 to 2 s.
IMAGE_WRITE_SECS=60
BOARD_WRITE_SECS=10
ENUM_SECS=5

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

# write_lock / write_unlock: no probe-rs starts on either board while a
# firmware or board configuration is written (/run/lock/spork-swd.lock).
# probe-rs halts the RP2350 for a write only after its firmware ran for
# about 0.5 s and switched on USB; the host then tries for the whole write
# to enumerate a device that does not answer and holds that bus's hub
# locked, so every read of its attributes waits (36 s measured): every
# probe-rs start, which lists the USB devices, and usb_port. The writer
# holds the lock from the write to the firmware's enumeration; every other
# probe-rs call (hil/probe-rs.sh) shares it while it starts.
SWD_LOCK=/run/lock/spork-swd.lock
SWD_LOCK_WAIT=$(( IMAGE_WRITE_SECS + ENUM_SECS + 10 ))
export SWD_LOCK SWD_LOCK_WAIT
write_lock() {
    [ -e "$SWD_LOCK" ] || : > "$SWD_LOCK" 2>/dev/null
    exec 6<"$SWD_LOCK" || rig_fail "cannot open $SWD_LOCK"
    if ! flock -n -x 6; then
        log "waiting for the other board's probe"
        flock -w "$SWD_LOCK_WAIT" -x 6 || rig_fail "SWD lock not free after $SWD_LOCK_WAIT s"
    fi
    export HIL_SWD_LOCK_HELD=1
}

write_unlock() {
    flock -u 6 2>/dev/null
    exec 6<&-
    unset HIL_SWD_LOCK_HELD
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

# The board configuration (BCF-1): every suite starts with a complete one
# and keeps nothing of what the board held before. The smoke suite writes
# hil/board.toml's image with the firmware (hil/flash.sh); the suites on
# the lab network write hil/board-lab.toml with the rig's part, LAB_BOARD:
# the lab access point and a web password (lab_board).
# The rig's state: the probe's call records (hil/probe-rs.sh,
# hil/usbcheck.sh) and the lab configuration's rig part.
HIL_STATE=${HIL_STATE:-/var/lib/spork-hil}
LAB_BOARD=${LAB_BOARD:-$HIL_STATE/lab-board.toml}
# A board joins the lab network within this long of its restart (7 s on
# the rig, 17 s when its first attempt fails and the next follows 10 s on).
LAB_JOIN_SECS=30

# INT, TERM and HUP end the script through its EXIT trap.
trap 'exit 129' HUP
trap 'exit 130' INT
trap 'exit 143' TERM

board_region() {
    case $CHIP in
        RP2040) echo 0x101FE000 ;;
        *) echo 0x103FE000 ;;
    esac
}

# board_image TOML OUT: the region image of TOML, made with spork-board
# from $HIL_FW (the build job's artifact) or, outside CI, with cargo.
board_image() {
    local tool=${HIL_FW:-fw}/spork-board
    if [ -f "$tool" ]; then
        # The artifact keeps no file modes.
        install -m 755 "$tool" "$work/spork-board" && "$work/spork-board" image "$1" "$2"
    else
        (cd "$HIL_DIR/.." && cargo run -q --locked -p spork-cli --bin spork-board -- image "$1" "$2")
    fi
}

# board_write BIN: writes the region image BIN over SWD and restarts the
# chip in the same probe-rs session (hil/flash.sh); the firmware
# enumerates anew on USB.
board_write() {
    local before
    write_lock
    before=$(usb_devnum)
    timeout "$BOARD_WRITE_SECS" "$PROBE_RS" download --reset --speed "$SWD_KHZ" --probe "$PROBE" --chip "$CHIP" --binary-format bin \
        --base-address "$(board_region)" "$1" 2>&1 | tail -3 >&2
    [ "${PIPESTATUS[0]}" = 0 ] || rig_fail "writing the board configuration over SWD failed or took longer than $BOARD_WRITE_SECS s"
    usb_new_enum "$before" "$ENUM_SECS" || rig_fail "the firmware did not enumerate on USB within $ENUM_SECS s of writing the board configuration"
    write_unlock
}

# lab_board: the lab configuration written, the board on the lab network.
# Callers set work to a private directory. Fails (1) when the board does
# not answer at BOARD_IP within LAB_JOIN_SECS.
lab_board() {
    local end
    systemctl is-active -q spork-lab-ap || rig_fail "the lab access point (spork-lab-ap.service) is not running"
    cat "$HIL_DIR/board-lab.toml" "$LAB_BOARD" > "$work/board-lab.toml" || rig_fail "no lab board configuration ($LAB_BOARD)"
    board_image "$work/board-lab.toml" "$work/board-lab.bin" > /dev/null || rig_fail "spork-board failed"
    log "lab board configuration written"
    board_write "$work/board-lab.bin"
    end=$(( $(date +%s) + LAB_JOIN_SECS ))
    until ping -c 1 -W 1 "$BOARD_IP" > /dev/null 2>&1; do
        [ "$(date +%s)" -lt "$end" ] || return 1
    done
    log "on the lab network"
}

# board_dump: both cores' state over the probe (gdb halts them while it
# reads, then detaches) into $out/board-dump.txt, for a board that stopped
# answering: where it hangs, before a flash resets it. The ELF
# is the argument, else from $HIL_FW (the CI job's firmware directory,
# default fw).
board_dump() {
    local elf=${1:-} port=3337 srv dump=$out/board-dump.txt
    [ -n "$elf" ] || case $CHIP in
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

# usb_new_enum OLD SECS: the firmware enumerates on USB within SECS
# seconds of a write's end: with a device number other than OLD, or with
# OLD after the host reset the port. A host that had a request open when
# the chip restarted resets the device, which the new firmware answers;
# the device keeps its number then (CI run 674, the RP2040's lab
# configuration).
usb_new_enum() {
    local n port end=$(( $(date +%s) + $2 )) since
    since=$(date +%s.%N)
    while [ "$(date +%s)" -le "$end" ]; do
        n=$(usb_devnum)
        [ -n "$n" ] && [ "$n" != "$1" ] && return 0
        if [ -n "$n" ] && port=$(usb_port) &&
            journalctl -k -q --no-pager --since "@${since%.*}" 2>/dev/null | grep -q "usb $port: reset full-speed"; then
            return 0
        fi
        sleep 0.5
    done
    return 1
}

# chip_restart: the restart the firmware itself makes (bcf::restart): the
# power-on state machine selects everything but the oscillators for the
# watchdog's reset (WDSEL, which the probe's flash loader leaves at 0),
# then the watchdog triggers (hil/refbench.sh, between measurements).
# Fails when the selection does not read back, as the trigger then
# resets nothing.
chip_restart() {
    local psm wd sel got
    case $CHIP in
        # Every domain but ROSC and XOSC (bits 0 and 1 of the RP2040's PSM,
        # 2 and 3 of the RP2350's, whose cores are bits 23 and 24: the
        # RP2040's mask left them out).
        RP2040) psm=0x40010008 wd=0x40058000 sel=0x0001fffc ;;
        *) psm=0x40018008 wd=0x400d8000 sel=0x01fffff3 ;;
    esac
    timeout 10 "$PROBE_RS" write --probe "$PROBE" --chip "$CHIP" b32 $psm $sel > /dev/null 2>&1
    got=$(timeout 10 "$PROBE_RS" read --probe "$PROBE" --chip "$CHIP" b32 $psm 1 2>/dev/null | awk '{print $2}')
    [ -n "$got" ] && [ $((0x$got)) = $((sel)) ] || { log "the watchdog selection reads '${got}', not $sel"; return 1; }
    timeout 10 "$PROBE_RS" write --probe "$PROBE" --chip "$CHIP" b32 $wd 0x80000000 > /dev/null 2>&1
}

# The board's USB device is back within 20 s after a reset (its serial
# number in sysfs; the device leaves the bus at the reset, so the first
# second does not count).
# usb_port: the USB port (sysfs name, such as 9-1) of the board's
# controller, empty while it is not on the bus. Reads the serial number
# only of devices with the firmware's or the boot ROM's vendor: reading it
# locks the device, and a hub stays locked while the host enumerates a
# device on it (write_lock); the vendor does not lock.
usb_port() {
    local d
    for d in /sys/bus/usb/devices/*; do
        case $(cat "$d/idVendor" 2>/dev/null) in 1209 | 2e8a) ;; *) continue ;; esac
        [ "$(cat "$d/serial" 2>/dev/null)" = "$BOARD_SERIAL" ] && { basename "$d"; return 0; }
    done
    return 1
}

