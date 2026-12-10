#!/bin/bash
# sim-pull.sh [FAIL_ADDR STATS_ADDR]: simulated SD card removal and
# insertion (PLT-058) on the rig. Sets the firmware's SPORK_SD_FAIL over
# the debug probe while the host reads ID 4, clears it after 38 s, and
# prints the slot counters (SPORK_SLOT_STATS), the reads and the kernel's
# SCSI messages. Addresses come from ~/spork/spork.elf, or the arguments.
# Run under the board lock, after flashing; it stops the RTT capture.
P=$HOME/.local/bin/probe-rs; E=$HOME/spork/spork.elf
FAIL=$(nm $E 2>/dev/null | awk "/ SPORK_SD_FAIL\$/ {print \$1}"); STATS=$(nm $E | awk "/ SPORK_SLOT_STATS\$/ {print \$1}")
[ -n "$FAIL" ] || FAIL=$1; [ -n "$STATS" ] || STATS=$2
stats() { echo "$(date +%T) checks/ok/fail/removed/reinit/status: $($P read --chip ${CHIP:-RP235x} b32 0x$STATS 6 2>&1 | tr -s " " | tail -1)"; }
~/spork/rtt.sh stop; sleep 1
# The rp2040 board's adapter and probe unless SCSI_PCI and PROBE_RS_PROBE
# name the other board's (docs/testing/hil-runner.md, "Boards").
export PROBE_RS_PROBE=${PROBE_RS_PROBE:-2e8a:000c:E6613852831C9E32}
H=$(ls -d /sys/bus/pci/devices/${SCSI_PCI:-0000:04:07.0}/host* | head -1 | sed 's|.*/host||')
echo "0 4 0" | sudo -n tee /sys/class/scsi_host/host$H/scan >/dev/null; sleep 3
dev=$(ls /sys/bus/scsi/devices/$H:0:4:0/block); echo "ID 4 is /dev/$dev"
sudo -n dmesg -C
( end=$(( $(date +%s) + 75 )); while [ $(date +%s) -lt $end ]; do s=$(date +%s%N); if sudo -n dd if=/dev/$dev of=/dev/null bs=4096 count=1 skip=$((RANDOM % 1000)) iflag=direct status=none 2>/dev/null; then r=ok; else r=FAIL; fi; e=$(date +%s%N); echo "$(date +%T) read $r $(( (e - s) / 1000000 )) ms"; sleep 0.5; done ) > /tmp/reads.log 2>&1 &
sleep 5; stats
$P write --chip ${CHIP:-RP235x} b32 0x$FAIL 1 2>&1 | tail -1; echo "$(date +%T) card pulled (simulated)"
for i in $(seq 1 15); do sleep 2; stats; done
$P write --chip ${CHIP:-RP235x} b32 0x$FAIL 0 2>&1 | tail -1; echo "$(date +%T) card back (simulated)"
for i in $(seq 1 8); do sleep 2; stats; done
wait
echo "--- reads (state changes and slow ones):"; awk "{ if (\$3 != last || \$4 > 300) print; last = \$3 }" /tmp/reads.log
echo "0 4 0" | sudo -n tee /sys/class/scsi_host/host$H/scan >/dev/null; sleep 2; echo "ID 4 now: $(ls /sys/bus/scsi/devices/$H:0:4:0/block 2>/dev/null)"
echo "--- kernel:"; sudo -n dmesg | grep -E "sd $H:0|scsi$H:0|abort|reset|offline" | head -12
