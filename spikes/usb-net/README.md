# USB network spike

Standalone firmware for a bare Pico 2 that answers the questions in
`docs/research/usb-network-spike.md`. Not part of the workspace.

The Pico enumerates as a composite USB device (VID/PID 1209:0001, the
pid.codes test ID):

- a CDC-NCM network adapter. The device is at `10.83.0.1/24` and at an
  IPv6 link-local address from its MAC address; its DHCP
  server hands the computer `10.83.0.2` (range .2–.9) with a subnet mask,
  no router and no DNS server;
- a CDC ACM serial console with a timestamped event log: USB configuration,
  every DHCP exchange, every answered mDNS query, every HTTP request with
  the time since USB configuration and the throughput. `i` prints the
  status, `b` reboots into BOOTSEL for the next UF2;
- the launch drive (WEB-45): a 1 MB read-only FAT12 volume `SPORK` with
  `OPEN-SPORK.html`, which forwards the browser to `http://10.83.0.1/`, and
  `README.TXT` with the URLs.

On the link it answers mDNS for `spork.local` and `spork-XXXX.local` (XXXX
from the chip ID) with a DNS-SD `_http._tcp` record, and serves HTTP on
port 80: a test page, `/api/status`, and `/api/blob` for download and upload
throughput.

## Build and flash

```
cargo build --release
python3 ../../tools/elf2uf2.py rp2350 target/thumbv8m.main-none-eabihf/release/spike-usb-net spike-usb-net.uf2
```

Hold BOOTSEL while plugging the Pico 2 in and copy `spike-usb-net.uf2` to
the `RP2350` drive. `--features subnet-from-id` builds the variant whose
subnet is `10.83.<n>.0/24` with n from the chip ID
(`spike-usb-net-subnet-id.uf2`), for question 6.

With a debug probe, `cargo run --release` flashes and shows the same log
over defmt.

## Test procedure per host

Open the console first, so the log from the plug-in on is visible:

- macOS: `screen /dev/tty.usbmodem* 115200`
- Linux: `screen /dev/ttyACM0 115200`
- Windows 11: PuTTY or Windows Terminal on the new COM port (Device
  Manager, Ports)

Then, numbers as in the spike plan:

1. **Driver-free enumeration.** Unplug and plug in. Check that a network
   adapter appears with no driver prompt (macOS: System Settings, Network;
   Linux: `ip -br link`; Windows: `ipconfig /all`, Device Manager, Network
   adapters). Note the driver name Windows uses.
3. **Addressing and routes.** The console shows `DHCP: DISCOVER … OFFER` and
   `REQUEST … ACK`. On the computer: the adapter has `10.83.0.2`; the
   default route and DNS servers are unchanged (macOS: `netstat -rn -f inet`,
   `scutil --dns`; Linux: `ip route`, `resolvectl status`; Windows:
   `route print -4`, `ipconfig /all`). Internet still works.
4. **Names.** In Firefox and in Chrome open `http://spork.local/` and
   `http://spork-XXXX.local/` (XXXX from the console banner). Also
   `ping spork.local`. The console logs each answered mDNS query.
5. **Fixed address.** `http://10.83.0.1/` in both browsers. If a VPN with
   10/8 routes is available, repeat with it connected.
6. **Two devices.** With two spike Picos, plug in both with the default
   build, then both with the `subnet-from-id` build. Note which pages load.
7. **Time to page.** The console logs each HTTP request with the time since
   USB configuration; note it for the first page load after plug-in, and
   the wall time from plug-in until the adapter has its address.
8. **Throughput.** Download and upload buttons on the test page (4 MiB
   each).
10. **Console under load.** Keep the console open during the throughput
    test and press `i`; the status must still come back.
11. **Launch drive.** The `SPORK` drive appears (macOS: Finder; Linux:
    file manager or `lsblk`; Windows: Explorer). Open `OPEN-SPORK.html` by
    double-click in Firefox and in the default browser; the test page must
    load. The drive must be read-only. The console logs SCSI commands the
    drive rejects; note them.

Question 2 (CDC-ECM) is open only if a host fails question 1; question 9
(footprint) is measured from the build.

Record results in `docs/research/usb-network-spike.md`.
