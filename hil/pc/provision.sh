#!/bin/bash
# provision.sh: brings the lab PC into the HIL runner state. Idempotent; run
# as root from a copy of hil/pc on the PC:
#
#   sudo ./provision.sh [--probe-rs BIN] [--runner BIN] [--token-file FILE]
#
# --probe-rs BIN    probe-rs binary to install as /usr/local/bin/probe-rs
# --runner BIN      forgejo-runner binary to install as /usr/local/bin/forgejo-runner
# --token-file FILE runner registration token; registers the runner when
#                   /home/hil/runner/.runner does not exist yet
#
# The PC has no curl; download the binaries elsewhere, verify their
# checksums and copy them over (docs/testing/hil-runner.md).
set -euo pipefail

here=$(cd "$(dirname "$0")" && pwd)
probe_rs= runner= token_file=
while [ $# -gt 0 ]; do
    case $1 in
        --probe-rs) probe_rs=$2; shift 2 ;;
        --runner) runner=$2; shift 2 ;;
        --token-file) token_file=$2; shift 2 ;;
        *) echo "unknown argument $1" >&2; exit 64 ;;
    esac
done
[ "$(id -u)" = 0 ] || { echo "run as root" >&2; exit 1; }

INSTANCE=https://code.netzhansa.com
RUNNER_NAME=weinberg-labor-hil
RUNNER_HOME=/home/hil/runner

say() { echo "provision: $*"; }

# install_if_changed SRC DST MODE: installs SRC when DST differs; returns 0
# when it changed something.
install_if_changed() {
    if [ -e "$2" ] && cmp -s "$1" "$2"; then return 1; fi
    install -D -m "$3" -o root -g root "$1" "$2"
    say "installed $2"
}

# Packages.
pkgs="sg3-utils lsscsi e2fsprogs usbutils util-linux python3 git nodejs"
missing=
for p in $pkgs; do
    dpkg-query -W -f='${Status}' "$p" 2>/dev/null | grep -q "ok installed" || missing="$missing $p"
done
if [ -n "$missing" ]; then
    say "installing$missing"
    apt-get update -q
    DEBIAN_FRONTEND=noninteractive apt-get install -y -q $missing
fi

# Users and groups: hil runs the runner; group spork owns the emulated disk
# and contains hil and hans, so both run the HIL scripts.
getent group spork > /dev/null || groupadd --system spork
if ! id hil > /dev/null 2>&1; then
    useradd --create-home --shell /bin/bash --comment "scsi-spork HIL runner" hil
    say "created user hil"
fi
usermod -a -G dialout,plugdev,spork,adm hil
id hans > /dev/null 2>&1 && usermod -a -G spork hans

# Privileged helper and its sudoers entry.
install_if_changed "$here/spork-hil-priv" /usr/local/libexec/spork-hil-priv 0755 || true
visudo -c -q -f "$here/spork-hil.sudoers"
install_if_changed "$here/spork-hil.sudoers" /etc/sudoers.d/spork-hil 0440 || true

# Board lock.
install_if_changed "$here/spork-board-lock.conf" /etc/tmpfiles.d/spork-board-lock.conf 0644 || true
systemd-tmpfiles --create /etc/tmpfiles.d/spork-board-lock.conf

# udev rules for the debug probe and the emulated disk.
udev_changed=
install_if_changed "$here/69-spork-debugprobe.rules" /etc/udev/rules.d/69-spork-debugprobe.rules 0644 && udev_changed=1
install_if_changed "$here/70-spork-disk.rules" /etc/udev/rules.d/70-spork-disk.rules 0644 && udev_changed=1
if [ -n "$udev_changed" ]; then
    udevadm control --reload
    # The disk rule applies from the next rescan of ID 3.
    udevadm trigger --subsystem-match=usb --attr-match=idVendor=2e8a
fi

# Hardware watchdog fed by systemd.
if install_if_changed "$here/spork-watchdog.conf" /etc/systemd/system.conf.d/spork-watchdog.conf 0644; then
    systemctl daemon-reexec
fi

# Tools.
[ -n "$probe_rs" ] && { install_if_changed "$probe_rs" /usr/local/bin/probe-rs 0755 || true; }
[ -n "$runner" ] && { install_if_changed "$runner" /usr/local/bin/forgejo-runner 0755 || true; }
[ -x /usr/local/bin/probe-rs ] || { echo "probe-rs missing: pass --probe-rs" >&2; exit 1; }
[ -x /usr/local/bin/forgejo-runner ] || { echo "forgejo-runner missing: pass --runner" >&2; exit 1; }

# Runner configuration and registration.
install -d -o hil -g hil -m 0750 "$RUNNER_HOME" "$RUNNER_HOME/work"
config_changed=
if ! cmp -s "$here/runner-config.yaml" "$RUNNER_HOME/config.yaml"; then
    install -o hil -g hil -m 0640 "$here/runner-config.yaml" "$RUNNER_HOME/config.yaml"
    config_changed=1
    say "installed $RUNNER_HOME/config.yaml"
fi
if [ ! -e "$RUNNER_HOME/.runner" ]; then
    [ -n "$token_file" ] || { echo "runner not registered: pass --token-file" >&2; exit 1; }
    install -o hil -g hil -m 0600 "$token_file" "$RUNNER_HOME/.token"
    (cd "$RUNNER_HOME" && runuser -u hil -- /usr/local/bin/forgejo-runner register --no-interactive \
        --config "$RUNNER_HOME/config.yaml" --instance "$INSTANCE" --name "$RUNNER_NAME" \
        --labels hil-scsi:host --token "$(cat "$RUNNER_HOME/.token")")
    rm -f "$RUNNER_HOME/.token"
    say "registered runner $RUNNER_NAME"
fi

# Runner service.
unit_changed=
install_if_changed "$here/forgejo-runner-hil.service" /etc/systemd/system/forgejo-runner-hil.service 0644 \
    && unit_changed=1
[ -n "$unit_changed" ] && systemctl daemon-reload
systemctl enable --quiet forgejo-runner-hil.service
if [ -n "$unit_changed$config_changed" ] || ! systemctl is-active --quiet forgejo-runner-hil.service; then
    systemctl restart forgejo-runner-hil.service
    say "runner service (re)started"
fi
say "done"
