#!/bin/bash
# smoke.sh ELF|FWDIR OUTDIR: the smoke suite against the emulated disk on ID 3.
#
# Holds the board lock for the whole run: writes the board configuration
# (hil/board.toml, the RAM disk at ID 3; TST-7) and flashes ELF, captures RTT, rescans
# ID 3, then checks INQUIRY and READ CAPACITY, data integrity at min_period
# 50, 100 and 200 ns, an ext2 round trip, throughput, the SD card image
# and board configuration saves, then core 0's longest stretch away from
# selection, and scans the kernel log for SCSI errors. Writes summary.md,
# rtt.log, kernel.log, bench.txt and state.txt into OUTDIR.
#
# Exit code: 0 all checks pass, 1 a check failed, 2 rig failure.
set -u
. "$(dirname "$0")/lib.sh"

fw=${1:?usage: smoke.sh ELF|FWDIR OUTDIR}
out=${2:?usage: smoke.sh ELF|FWDIR OUTDIR}
mkdir -p "$out"
out=$(cd "$out" && pwd)
summary=$out/summary.md
work=$(mktemp -d)
rttpid=$work/rtt.pid
failures=0
# The kernel log is read from the moment the lock is held, so the messages
# of a run queued before this one stay out of it.
start=$(date +%s)

check() {
    # check NAME COMMAND...: runs one check and records its verdict.
    local name=$1; shift
    log "check: $name"
    if "$@" > "$work/check.out" 2>&1; then
        echo "| $name | PASS | $(tail -1 "$work/check.out") |" >> "$summary"
    else
        failures=$((failures + 1))
        echo "| $name | **FAIL** | $(tail -1 "$work/check.out") |" >> "$summary"
    fi
    sed 's/^/    /' "$work/check.out" >&2
}

# The kernel log since the start, the lines of this board's adapter only:
# the other board may run its suites meanwhile (hil/kernlog.py).
kernel_log() {
    if id -nG | grep -qwE 'adm|systemd-journal'; then
        journalctl -k -q --no-pager -o short-monotonic --since "@$start"
    else
        sudo -n journalctl -k -q --no-pager -o short-monotonic --since "@$start"
    fi | python3 "$HIL_DIR/kernlog.py" "$HOST"
}

# The board configuration the board had before the run is saved into the
# private work directory and written back after the suite (save_board,
# restore_board in lib.sh); the copy never reaches OUTDIR.
finish() {
    local rc=$?
    $PRIV umount 2>/dev/null
    "$HIL_DIR/rtt.sh" stop "$rttpid"
    restore_board
    # The results are uploaded: WiFi network names stay out of them.
    sed -E '/[Ww]i-?[Ff]i|ssid|network/ s/"[^"]*"/"…"/g' "$work/rtt.log" > "$out/rtt.log" 2>/dev/null
    kernel_log > "$out/kernel.log" 2>&1
    {
        echo "commit: ${GITHUB_SHA:-$(git -C "$HIL_DIR" rev-parse HEAD 2>/dev/null || echo unknown)}"
        echo "firmware sha256: $(sha256sum < "$elf" | cut -d' ' -f1)"
        echo "kernel: $(uname -r)"
        echo "probe-rs: $("$PROBE_RS" --version 2>/dev/null | head -1)"
        for a in period offset min_period; do echo "spi $a: $(cat "$SPI/$a" 2>/dev/null)"; done
    } > "$out/state.txt"
    rm -rf "$work"
    if [ "$rc" = 0 ] && [ "$failures" != 0 ]; then rc=1; fi
    case $rc in
        0) verdict="PASS" ;;
        1) verdict="FAIL ($failures checks failed)" ;;
        *) verdict="RIG FAILURE (exit $rc)" ;;
    esac
    { echo; echo "**Result: $verdict**"; } >> "$summary"
    cat "$summary"
    exit "$rc"
}

{
    echo "# HIL smoke: $(date -u +%Y-%m-%dT%H:%MZ) on $(hostname)"
    echo
    echo "| Check | Result | Detail |"
    echo "|---|---|---|"
} > "$summary"
trap finish EXIT

# Rig health before the board is touched.
export PATH=$PATH:/sbin:/usr/sbin
for t in sg_inq sg_readcap mkfs.ext2 e2fsck python3 flock lsusb; do
    command -v "$t" > /dev/null || rig_fail "missing tool $t"
done
[ -x "$PROBE_RS" ] || rig_fail "probe-rs not found"
"$PROBE_RS" list 2>/dev/null | grep -q "${PROBE##*:}" || rig_fail "debug probe $PROBE not on USB"
[ -n "$HOST" ] || rig_fail "no SCSI adapter at $SCSI_PCI"
sudo -n -l /usr/local/libexec/spork-hil-priv > /dev/null 2>&1 || rig_fail "no sudo for spork-hil-priv"

hil_lock
# The start of the board's run under its lock, for hil/usbcheck.sh at its end, and a
# fresh record of the probe's calls (hil/probe-rs.sh).
date +%s > "$out/started"
: > "$HIL_STATE/probe-$HIL_BOARD-$(id -un)" 2>/dev/null
start=$(date +%s)
log "board lock held"

# FWDIR holds the builds of both chips (thumbv6m-none-eabi/…/spork for the
# RP2040, thumbv8m.main-none-eabihf/…/spork for the RP2350); the one for
# the controller on the board is flashed. An ELF is flashed as given.
probe_free
detect_chip
if [ -d "$fw" ]; then
    case $CHIP in
        RP2040) triple=thumbv6m-none-eabi ;;
        *) triple=thumbv8m.main-none-eabihf ;;
    esac
    # The release ELF itself first: a cargo target directory also holds
    # build-script copies and other builds' ELFs under the same triple.
    elf=$fw/$triple/release/spork
    [ -f "$elf" ] || elf=$(find "$fw" -path "*$triple*" -name spork -type f | head -1)
else
    elf=$fw
fi
[ -n "$elf" ] && [ -r "$elf" ] || rig_fail "no $CHIP firmware in $fw"
log "board controller: $CHIP, RAM disk $EXPECT_SECTORS sectors"

# The board configuration image: board-config.bin from FWDIR (the build
# job makes it from hil/board.toml), $BOARD_CONFIG_BIN, or made here with
# spork-board when cargo is at hand.
board=${BOARD_CONFIG_BIN:-}
if [ -z "$board" ] && [ -d "$fw" ]; then
    board=$(find "$fw" -name board-config.bin -type f | head -1)
fi
if [ -z "$board" ] && command -v cargo > /dev/null; then
    board=$work/board-config.bin
    (cd "$HIL_DIR/.." && cargo run -q --locked -p spork-cli --bin spork-board -- image hil/board.toml "$board") \
        || rig_fail "spork-board failed"
fi
[ -n "$board" ] && [ -r "$board" ] || rig_fail "no board configuration image (board-config.bin)"

if save_board; then
    # The card wiped and its 64 MB image at ID 4 (hil/cardprep.py), through
    # the web interface while the board still has its own configuration
    # with WiFi; the run's configuration has none. sd_image reports a card
    # without it.
    timeout 1200 python3 "$HIL_DIR/cardprep.py" 2>&1 | while IFS= read -r line; do log "card: $line"; done
else
    log "board configuration not saved; the rig's stays on the board, the card is not prepared"
fi
"$HIL_DIR/flash.sh" "$elf" "$board" || exit 2
# The board's USB port, for hil/usbcheck.sh at the end of the run; the
# firmware enumerates a moment after the flash.
for _ in $(seq 1 40); do
    usb_port > "$out/usbport" && break
    sleep 0.5
done
"$HIL_DIR/rtt.sh" start "$elf" "$work/rtt.log" "$rttpid" || exit 2
sleep 2

dev=$("$HIL_DIR/rescan.sh")
rc=$?
if [ "$rc" != 0 ]; then
    failures=1
    echo "| attach ID 3 | **FAIL** | see job log |" >> "$summary"
    exit "$rc"
fi
echo "| attach ID 3 | PASS | /dev/$dev, $EXPECT_VENDOR, $EXPECT_SECTORS sectors |" >> "$summary"
bdev=/dev/$dev

inquiry() {
    local r
    r=$(timeout 60 sg_inq "$bdev") || return 1
    echo "$r" >&2
    echo "$r" | grep -q "Vendor identification: $EXPECT_VENDOR" || return 1
    echo "vendor $EXPECT_VENDOR, $(echo "$r" | grep -o 'version=0x[0-9a-f]*')"
}

readcap() {
    local r
    r=$(timeout 60 sg_readcap "$bdev") || return 1
    echo "$r" >&2
    echo "$r" | grep -q "Last LBA=$((EXPECT_SECTORS - 1)) " || return 1
    echo "$r" | grep -q "Logical block length=512 bytes" || return 1
    echo "last LBA $((EXPECT_SECTORS - 1)), 512-byte blocks"
}

set_rate() {
    $PRIV min-period "$1" && $PRIV revalidate && sleep 1
}

integrity() {
    # integrity MIN_PERIOD: 5 rounds of 256 KiB random write and read back.
    local mp=$1 f=0 i
    set_rate "$mp" || return 1
    for i in 1 2 3 4 5; do
        head -c $((EXPECT_SECTORS * 512)) /dev/urandom > "$work/p.bin"
        timeout 60 dd if="$work/p.bin" of="$bdev" bs=65536 oflag=direct status=none || { f=$((f + 1)); continue; }
        timeout 60 dd if="$bdev" of="$work/b.bin" bs=65536 iflag=direct status=none || { f=$((f + 1)); continue; }
        cmp -s "$work/p.bin" "$work/b.bin" || f=$((f + 1))
    done
    echo "period $(cat $SPI/period) ns, offset $(cat $SPI/offset): $f of 5 rounds of $((EXPECT_SECTORS / 2)) KiB failed"
    [ "$f" = 0 ]
}

fs_roundtrip() {
    local mnt=/run/spork-hil/mnt-$SCSI_PCI
    set_rate 50 || return 1
    # Few, small inodes, so the 64 KiB RAM disk of the RP2040 takes ext2.
    timeout 120 mkfs.ext2 -q -F -b 1024 -N 16 -I 128 -m 0 -E root_owner="$(id -u):$(id -g)" "$bdev" 2>/dev/null || return 1
    $PRIV mount || return 1
    head -c $((EXPECT_SECTORS * 512 / 4)) /dev/urandom > "$mnt/data.bin" && mkdir "$mnt/dir" && echo spork > "$mnt/dir/name" \
        && sha256sum "$mnt/data.bin" | cut -d' ' -f1 > "$work/data.sum" || { $PRIV umount; return 1; }
    $PRIV umount || return 1
    $PRIV flush || return 1
    timeout 120 e2fsck -f -n "$bdev" || return 1
    $PRIV mount || return 1
    local sum name
    sum=$(sha256sum "$mnt/data.bin" | cut -d' ' -f1)
    name=$(cat "$mnt/dir/name")
    $PRIV umount || return 1
    [ "$sum" = "$(cat "$work/data.sum")" ] && [ "$name" = spork ] || { echo "file contents differ after remount"; return 1; }
    echo "mkfs, write, e2fsck clean, remount, contents verified"
}

throughput() {
    set_rate 50 || return 1
    $PRIV flush
    bench_lock
    { timeout 120 python3 "$HIL_DIR/bench.py" "$bdev" && timeout 120 python3 "$HIL_DIR/bench.py" "$bdev" -w; } \
        | tee "$out/bench.txt"
    local rc=$?
    bench_unlock
    [ $rc = 0 ] || return 1
    # The measurements of the performance gate (TST-14), MB/s.
    sed -nE 's/^(read|write) +bs= *([0-9]+): *([0-9.]+) MB\/s$/ramdisk-\1-\2 \3/p' "$out/bench.txt" >> "$work/perf"
    local r w
    r=$(grep 'read  bs=' "$out/bench.txt" | tail -1)
    w=$(grep 'write bs=' "$out/bench.txt" | tail -1)
    echo "$(echo "$r" | sed 's/.*: *//') read, $(echo "$w" | sed 's/.*: *//') write at $(( $(echo "$r" | sed 's/.*bs= *\([0-9]*\).*/\1/') / 1024 )) KiB"
}

# The SD card holds HD40_512.hda, 64 MB, served as ID 4 (docs/testing).
SD_SECTORS=131072
SD_SDEV=/sys/bus/scsi/devices/$HOST:0:4:0
SD_SPI=/sys/class/spi_transport/target$HOST:0:4

sd_image() {
    local dev s e i
    $PRIV --id 4 delete && sleep 1 && timeout 120 $PRIV --id 4 scan || return 1
    for i in $(seq 1 20); do
        dev=$(ls "$SD_SDEV/block" 2>/dev/null) && [ -n "$dev" ] && [ -w "/dev/$dev" ] && break
        sleep 0.5
    done
    [ -n "$dev" ] || { echo "ID 4 does not answer: no image on the card"; return 1; }
    [ "$(cat "/sys/block/$dev/size")" = "$SD_SECTORS" ] || { echo "ID 4 has $(cat "/sys/block/$dev/size") sectors, expected $SD_SECTORS"; return 1; }
    $PRIV --id 4 min-period 50 && $PRIV --id 4 revalidate && sleep 1
    head -c 16777216 /dev/urandom > "$work/sd.bin"
    timeout 120 dd if="$work/sd.bin" of="/dev/$dev" bs=262144 oflag=direct status=none || return 1
    timeout 120 dd if="/dev/$dev" bs=262144 count=64 iflag=direct status=none | cmp -s - "$work/sd.bin" \
        || { echo "16 MB written to the card image read back different"; return 1; }
    head -c 67108864 /dev/urandom > "$work/sd.bin"
    bench_lock
    s=$(date +%s%N); timeout 300 dd if="$work/sd.bin" of="/dev/$dev" bs=262144 oflag=direct status=none || { bench_unlock; return 1; }
    e=$(date +%s%N); local w=$((67108864 * 1000 / ((e - s) / 1000)))
    s=$(date +%s%N); timeout 300 dd if="/dev/$dev" bs=262144 iflag=direct status=none | cmp -s - "$work/sd.bin" || { bench_unlock; echo "64 MB read back different"; return 1; }
    e=$(date +%s%N); local r=$((67108864 * 1000 / ((e - s) / 1000)))
    # The access time: single requests at random positions (TST-14).
    timeout 120 python3 "$HIL_DIR/cardbench.py" "/dev/$dev" -w --access-only --json "$work/access.json" \
        > "$out/access.txt" || { bench_unlock; echo "access time not measured"; return 1; }
    bench_unlock
    # Closing the device after writes makes udev probe it: removing it
    # before the probe is done turns its reads into errors in the log.
    sleep 1; udevadm settle -t 10 2> /dev/null || true
    python3 -c 'import json,sys; [print(k, v) for k, v in json.load(open(sys.argv[1])).items()]' \
        "$work/access.json" >> "$work/perf"
    local period
    period=$(cat "$SD_SPI/period" 2>/dev/null || echo ?)
    $PRIV --id 4 delete
    echo "sd-read-262144 $((r / 1000)).$((r % 1000 / 10))" >> "$work/perf"
    echo "sd-write-262144 $((w / 1000)).$((w % 1000 / 10))" >> "$work/perf"
    echo "period $period ns; round trips equal; $((r / 1000)).$((r % 1000 / 10)) MB/s read, $((w / 1000)).$((w % 1000 / 10)) MB/s write at 256 KiB; access $(sed -n 's/^read  access bs=   512: *\([0-9.]*\) ms.*/\1/p' "$out/access.txt") ms read, $(sed -n 's/^write access bs=   512: *\([0-9.]*\) ms.*/\1/p' "$out/access.txt") ms write at 512 B"
}

host_errors() {
    local e w
    # Selection timeouts of ID 3 while the probe stopped the cores for the
    # console line under load (board_save) are the rig's, not the board's;
    # the host retries a read failed there up to 2.5 s after (run 521),
    # and the kernel may note how many of those lines it left out (run 629).
    w=$(cat "$work/probe-window" 2>/dev/null)
    e=$(kernel_log | python3 -c '
import re, sys
w = sys.argv[1].split()
a, b = (float(w[0]), float(w[1]) + 3.0) if len(w) == 2 else (0, -1)
for l in sys.stdin:
    m = re.match(r"\[\s*([0-9.]+)\]", l)
    if m and a <= float(m.group(1)) <= b and re.search(r"DID_NO_CONNECT|CDB: |I/O error|callbacks suppressed", l):
        continue
    sys.stdout.write(l)' "$w" | grep -iE 'parity|busfree|offline|dropping|timed out|timeout|error' | grep -v usb)
    if [ -n "$e" ]; then echo "$e"; echo "$(echo "$e" | wc -l) SCSI error lines in the kernel log"; return 1; fi
    echo "none"
}

board_save() {
    # Two saves of the board configuration over the probe's console line
    # (BCF-4, BCF-81), of a key that takes effect after a restart: a key
    # that applies at once restarts the board (PLT-057b), which ends the
    # counters and the host's reads. The first into the sector the provisioning left
    # erased, the second erases the provisioned copy's sector. The first
    # line command arrives while the host keeps the bus busy with reads
    # of ID 3 and must be answered within 1 s. Then the RAM disk must
    # still answer and hold data. Stops the RTT capture, which holds the
    # probe.
    "$HIL_DIR/rtt.sh" stop "$rttpid"
    local stats s load
    stats=$(nm "$elf" | awk '/ SPORK_BCF_STATS$/ {print $1}')
    [ -n "$stats" ] || { echo "no SPORK_BCF_STATS in the firmware"; return 1; }
    ( end=$(( $(date +%s) + 8 )); while [ "$(date +%s)" -lt "$end" ]; do
        dd if="$bdev" of=/dev/null bs=65536 iflag=direct status=none 2>/dev/null; done ) &
    load=$!
    sleep 1
    # Every probe-rs call stops the cores for about 0.3 s (measured on the
    # RP2040 with every firmware version): a selection of ID 3 then may
    # time out. host_errors leaves out what falls in this window.
    local w0 w1
    w0=$(cut -d' ' -f1 /proc/uptime)
    "$HIL_DIR/console.sh" "$elf" "set time.timezone \"CET-1\"" || { kill $load; return 1; }
    w1=$(cut -d' ' -f1 /proc/uptime)
    echo "$w0 $w1" > "$work/probe-window"
    wait $load
    # saves, failed saves, erase us, program us, save number, line us
    read -r -a s <<< "$("$PROBE_RS" read --probe "$PROBE" --chip "$CHIP" b32 "0x$stats" 6 2>/dev/null | cut -d: -f2)"
    local busy_us=$((16#${s[5]:-ffffffff}))
    sleep 6
    "$HIL_DIR/console.sh" "$elf" "unset time.timezone" || return 1
    sleep 3
    read -r -a s <<< "$("$PROBE_RS" read --probe "$PROBE" --chip "$CHIP" b32 "0x$stats" 6 2>/dev/null | cut -d: -f2)"
    echo "stats: ${s[*]}"
    [ "$busy_us" -lt 1000000 ] || { echo "line command under bus load answered after $busy_us us"; return 1; }
    [ "$((16#${s[0]:-0}))" = 2 ] && [ "$((16#${s[1]:-1}))" = 0 ] || { echo "expected 2 saves, 0 failed"; return 1; }
    timeout 60 sg_inq "$bdev" > /dev/null || { echo "ID 3 does not answer after the saves"; return 1; }
    head -c 65536 /dev/urandom > "$work/s.bin"
    timeout 60 dd if="$work/s.bin" of="$bdev" bs=65536 oflag=direct status=none || return 1
    timeout 60 dd if="$bdev" of="$work/t.bin" bs=65536 count=1 iflag=direct status=none || return 1
    cmp -s "$work/s.bin" "$work/t.bin" || { echo "RAM disk data differs after the saves"; return 1; }
    echo "line command under bus load answered in $((busy_us / 1000)) ms; save $((16#${s[4]})): erase $((16#${s[2]})) us, program $((16#${s[3]})) us; ID 3 answers and holds data"
}

check "INQUIRY" inquiry
check "READ CAPACITY" readcap
for mp in 50 100 200; do check "data integrity, min_period $mp" integrity "$mp"; done
check "ext2 round trip" fs_roundtrip
check "throughput" throughput
selection_gap() {
    # Core 0's longest stretch away from waiting for a selection since
    # the first connection (firmware/src/latency.rs) must stay under
    # 100 ms, well inside the host's 250 ms selection timeout; a step
    # with the early answer armed counts as waiting (PLT-161b). Needs the
    # free probe.
    local gap steps g
    gap=$(nm "$elf" | awk '/ SPORK_SELECTION_GAP$/ {print $1}')
    steps=$(nm "$elf" | awk '/ SPORK_STEP_MAX$/ {print $1}')
    [ -n "$gap" ] && [ -n "$steps" ] || { echo "no SPORK_SELECTION_GAP in the firmware"; return 1; }
    read -r -a g <<< "$("$PROBE_RS" read --probe "$PROBE" --chip "$CHIP" b32 "0x$gap" 3 2>/dev/null | cut -d: -f2)"
    local w line=""
    local n=10
    [ "$CHIP" = RP2040 ] || n=11
    for w in $("$PROBE_RS" read --probe "$PROBE" --chip "$CHIP" b32 "0x$steps" $n 2>/dev/null | cut -d: -f2); do
        line="$line $((16#$w))"
    done
    echo "longest run of each step in us (latency.rs Step 0 to 9, 10 on the RP2350):$line"
    local us=$((16#${g[0]:-ffffffff})) step=$((16#${g[1]:-0})) long=$((16#${g[2]:-0}))
    local early
    early=$(nm "$elf" | awk '/ SPORK_EARLY_ANSWERS$/ {print $1}')
    [ -z "$early" ] || echo "selections answered during a step (PLT-161b): $((16#$("$PROBE_RS" read --probe "$PROBE" --chip "$CHIP" b32 "0x$early" 1 2>/dev/null | cut -d: -f2 | tr -d ' ')))"
    echo "longest ${us} us away from selection (slowest step $step), $long stretches over 100 ms"
    [ "$us" -lt 100000 ] && [ "$long" = 0 ]
}

check "SD card image (ID 4)" sd_image
set_rate 50
# The measurements against the board's floors (TST-14, PLT-160).
performance() {
    python3 -c 'import json,sys; print(json.dumps({k: float(v) for k, v in (l.split() for l in open(sys.argv[1]) if l.strip())}, indent=2))' \
        "$work/perf" > "$out/perf.json" || return 1
    python3 "$HIL_DIR/perf.py" "$out/perf.json"
}
check "PLT-160 TST-14 performance" performance

check "board configuration save" board_save
check "selection gap" selection_gap
check "host errors" host_errors
sleep 1
