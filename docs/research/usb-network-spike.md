# USB network spike

A standalone firmware for a bare Pico 2 that answers the open questions of
the USB network link (WEB-20 to WEB-24, WEB-40 to WEB-42) before the link
goes into the firmware. It lives in `spikes/usb-net/` as its own Cargo
project, outside the workspace, and needs no SCSI board.

## Build

- embassy-rp on the RP2350 with the versions the firmware uses.
- embassy-usb 0.6: composite device with the `cdc_ncm` class and a CDC ACM
  console, the NCM class's embassy-net driver.
- embassy-net 0.9 (smoltcp) with the static address `10.83.0.1/24` and
  an IPv6 link-local address from the device MAC address; ICMP echo on.
- DHCP server: `edge-dhcp` 0.8, with the spike's own receive loop so every
  exchange is logged. mDNS responder: `edge-mdns` 0.9, both on embassy-net
  through `edge-nal-embassy`.
- HTTP: a minimal server of the spike's own (four workers, one request per
  connection) serving the test page, `GET /api/status`, `GET /api/blob`
  and `PUT /api/blob`.
- Launch drive: a bulk-only mass-storage interface of the spike's own with
  a FAT12 volume generated from the device identity (WEB-45).
- Feature `subnet-from-id` for a subnet derived from the chip ID. CDC-ECM
  is built only if a host fails driver-free enumeration with NCM.
- Build, flashing and the test procedure per host: `spikes/usb-net/README.md`.
  Hosts: Windows 11, macOS, Linux on amd64.

## Questions and measurements

| # | Question | Hosts | Resolves |
|---|---|---|---|
| 1 | Enumerates as a network adapter without driver installation | Windows 11, macOS, Linux (amd64) | OQ-WEB-1 |
| 2 | Is CDC-ECM needed for any of them | same | OQ-WEB-1 |
| 3 | The computer takes the DHCP address; default route and DNS stay on its other interfaces; internet keeps working | all | WEB-22 |
| 4 | `http://spork.local` and `http://spork-XXXX.local` open in Firefox and Chrome | all | OQ-WEB-4 |
| 5 | `http://10.83.0.1` opens; behavior with a VPN route over 10/8 | all | OQ-WEB-2 |
| 6 | Two spikes plugged in at once: fixed subnet versus subnet from board ID | all | OQ-WEB-2 |
| 7 | Time from plug-in to page loaded | all | user experience |
| 8 | Upload and download throughput through the HTTP server | all | WEB-2 image transfer |
| 9 | Flash and RAM of USB, network stack, DHCP, mDNS and HTTP | – | WEB-10, budget |
| 10 | Console stays usable while the network carries traffic | all | WEB-20 |
| 11 | The launch drive mounts read-only and `OPEN-SPORK.html` opens the page | all | WEB-45 |

## Out of scope

SD card access, the configuration API, WiFi and the application itself.

## Results

### Footprint (question 9)

Release build, `opt-level = "s"`, LTO, IPv4 and IPv6, with the launch
drive: flash 173 KB (including the 4 KB test page); RAM 213 KB, of which
144 KB are the four HTTP workers' buffers (16 KB receive and 16 KB send
window, 4 KB header and transfer scratch each) and 5 KB the launch drive's
FAT, root directory and files.

### macOS (2026-12-01)

Measured with curl and the system resolver; browsers still to check.

| # | Result |
|---|---|
| 1 | CDC-NCM enumerates as a network adapter named after the USB product string, no driver prompt. |
| 2 | ECM not needed. |
| 3 | DHCP DISCOVER/OFFER/REQUEST/ACK, address `10.83.0.2/24`. Default routes and DNS servers unchanged; the link adds only `10.83/24`. |
| 4 | `spork.local` and `spork-XXXX.local` resolve; DNS-SD browsing shows `_http._tcp` `spork-XXXX`. With an IPv4-only device each name lookup took 5 s: the resolver also asks for AAAA and waits for an answer that never comes. With an IPv6 link-local address answered as AAAA, lookups take 7–150 ms and connections go over IPv6 link-local. |
| 4 (Firefox) | `http://spork.local/` loads. A bare `spork.local` is upgraded to HTTPS; the device refuses port 443 at once and Firefox shows "can't connect" without falling back to HTTP (OQ-WEB-7). |
| 5 | `http://10.83.0.1/` loads (VPN case not tested). |
| 7 | First plug-in of a new device: USB configured 3.7 s after power-up, address assigned 1.4 s later. Re-plugging a known device: configured after 0.25 s. |
| 8 | Download 0.78 MB/s, upload 0.64 MB/s (4 MiB, by address or by name). |
| 10 | Console log kept running during the transfers. |
| 11 | `SPORK` mounts in Finder as removable, read-only MS-DOS FAT12 with `OPEN-SPORK.html` and `README.TXT`; writes fail with "Read-only file system". Network link unaffected. |

Browsers open connections ahead of time and leave some idle. smoltcp has
no listen backlog: each listening socket takes one connection, and while
every worker holds a connection the port refuses new ones. With four
workers and no limit on the wait for the request header, idle browser
connections held all workers and port 80 refused from then on. The spike
now drops a connection that sends no header within 3 s, and limits every
read, write and close to 10 s; the server recovers within 3 s of a burst
of idle connections.

### Windows 11 (2026-12-01)

| # | Result |
|---|---|
| 1 | The network adapter enumerates without driver installation; the test page loads over the link. |
| 2 | ECM not needed. |
| 11 | The `SPORK` drive appears; `OPEN-SPORK.html` opened from it loads the test page. |

The remaining Windows items (name resolution per browser, timings,
throughput) were not recorded separately.

### Linux

Not tested.

### Conclusion

The spike passes: a CDC-NCM network interface with a DHCP server, mDNS
and an HTTP server, beside the CDC ACM console and the launch drive, works
without driver installation on macOS and Windows 11, and the launch drive
leads to the page on both. CDC-ECM is not needed on these hosts. The
design of WEB-20 to WEB-24 and WEB-40 to WEB-45 stands as written, with the
additions below. Not covered: Linux, Windows 10, two devices on one
computer (question 6), a VPN route over 10/8 (question 5), and how Chrome,
Edge and Safari handle a bare `spork.local` (OQ-WEB-7).

Consequences for the requirements: the device needs an IPv6 link-local
address on the USB link and answers AAAA queries with it (WEB-44).
At these rates a 100 MB image takes about 2.5 minutes to upload over the
USB link. The HTTP server in the firmware keeps more listening sockets than
a browser opens at once and limits the time an idle connection may hold
one (WEB-16).
