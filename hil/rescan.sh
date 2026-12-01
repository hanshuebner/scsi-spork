#!/bin/bash
# rescan.sh: removes SCSI ID 3 from Linux, scans it again and prints the
# block device (sdX) when ID 3 is the emulated disk (vendor QUANTUM,
# the RAM disk size in EXPECT_SECTORS).
set -u
. "$(dirname "$0")/lib.sh"

[ "$(cat /sys/class/scsi_host/host0/proc_name 2>/dev/null)" = aic7xxx ] \
    || rig_fail "host0 is not the aic7xxx adapter"

hil_lock
$PRIV delete || rig_fail "cannot delete $SCSI_ADDR"
sleep 1
timeout 120 $PRIV scan || log "scan of ID 3 ended with an error"

dev=
for _ in $(seq 1 20); do
    dev=$(disk_dev)
    [ -n "$dev" ] && break
    sleep 0.5
done
if [ -z "$dev" ]; then
    # A wedged adapter starts no commands at all; resetting it clears that.
    log "ID 3 does not answer; resetting the adapter and scanning again"
    $PRIV reset-host || rig_fail "cannot reset the adapter"
    $PRIV delete; sleep 1
    timeout 120 $PRIV scan || log "scan of ID 3 ended with an error"
    for _ in $(seq 1 20); do
        dev=$(disk_dev)
        [ -n "$dev" ] && break
        sleep 0.5
    done
fi
[ -n "$dev" ] || test_fail "ID 3 does not answer the scan"

vendor=$(tr -d ' ' < "$SDEV/vendor")
sectors=$(cat "/sys/block/$dev/size")
[ "$vendor" = "$EXPECT_VENDOR" ] || test_fail "ID 3 reports vendor '$vendor', expected $EXPECT_VENDOR"
[ "$sectors" = "$EXPECT_SECTORS" ] || test_fail "ID 3 has $sectors sectors, expected $EXPECT_SECTORS"

# The node appears before udev gives it to group spork; wait until it can be
# opened, so the first command after the scan does not race udev.
udevadm settle --timeout=10 2>/dev/null || true
for _ in $(seq 1 20); do
    [ -r "/dev/$dev" ] && [ -w "/dev/$dev" ] && break
    sleep 0.5
done
[ -r "/dev/$dev" ] && [ -w "/dev/$dev" ] || rig_fail "/dev/$dev is not accessible to $(id -un)"
log "ID 3 is /dev/$dev: $vendor, $sectors sectors, period $(cat $SPI/period) offset $(cat $SPI/offset)"
echo "$dev"
