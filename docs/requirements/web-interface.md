# Web interface (WEB-)

One web application configures and manages the device. The device serves it
over two links, a USB network link and WiFi, so it works in every browser
without software installed on the computer. It edits both the card
configuration (`spork.toml`, `configuration-files.md`) and the board
configuration (`board-configuration.md`).

## 1. Scope

- WEB-1: Links per chip:
  - RP2350 (Pico 2, Pico 2 W, the scsi-spork board, Ultra): the USB
    network link (§3) and, on modules with WiFi (Pico 2 W, Ultra with an
    RM2), WiFi (§4).
  - RP2040 (Pico, Pico W): one link at a time, the USB network link (§3)
    or, on a Pico W, WiFi (§4), with the reduced resources of §4.1. Both
    take their RAM from the 64 KiB region of BCF-48, which the board
    configuration gives at boot to the RAM disk, WiFi or the USB network
    link (WEB-25). The USB network link is the default on a Pico and on a
    Pico W without a WiFi network. With the region given to the RAM disk
    the RP2040 has no web interface; the USB console with the board
    configuration commands (BCF-80 to BCF-83) configures it.

  The page and the API are the same on both chips (WEB-10, WEB-11).
- WEB-2: The web interface shall offer status, configuration editing, image
  file management (list, upload, download, delete, create blank), log view,
  trace control and download, initiator job control, and firmware update.
  Status, configuration, the card modes and the image file management
  are WEB-60 to WEB-171, firmware update WEB-172 to WEB-172h; trace
  control and initiator jobs are later work (WEB-173).
- WEB-3: Web access to the SD card shall never delay SCSI commands
  (see core-allocation note). The HTTP server runs on core 1.

## 2. Application

- WEB-10: The application is a single self-contained HTML file with no
  external references. Gzipped, it shall fit in 256 KiB of flash. The
  firmware embeds it and serves it on every link. The build and the web
  simulator serve it without its whole-line `//` comments and without
  the indentation of its lines.
- WEB-11: The application talks to the firmware through a JSON API over
  HTTP. The API is the same on every link and is documented with the
  firmware. API responses carry `Access-Control-Allow-Origin: *` and the
  server answers CORS preflight requests, so a page loaded under a name
  can reach the device by its address (WEB-62).
- WEB-12: Configuration editing works on `spork.toml` and on the board
  configuration in place through the format-preserving editor of SCF-41:
  comments, key order, blank lines and unknown keys survive an edit. With only `bluescsi.ini` on the card, the
  application shows the converted configuration read-only and offers the
  conversion of SCF-4 before the first edit.
- WEB-13: The editor shows each SCSI ID with its effective settings and
  where each value comes from (board configuration, card configuration
  table, image file name, preset, default; WEB-102), and validates input with the parser and
  validator of `spork-config` running in the firmware (WEB-101), so the
  editor and the firmware accept the same files. The card-reader fallback
  (WEB-51) validates as OQ-WEB-11 decides.
- WEB-14: A saved card configuration takes effect through a restart that
  loads it (WEB-132, PLT-057b); a saved board configuration takes effect by the class
  of each changed key (WEB-131); the application states which changes need a
  renegotiation or a restart and offers the restart (WEB-131, WEB-134).
- WEB-15: The application works in current Firefox, Chrome, Edge and
  Safari, on desktop and mobile.
- WEB-16: The HTTP server closes a connection that has not sent a
  complete request header within 3 s or makes no progress for 10 s; a
  waiting event request (WEB-71) is exempt from the 10 s while it waits.
  Browsers open connections ahead of time and leave some idle; the network
  stack has no listen backlog, so each idle connection holds a listening
  socket, and with every socket held the port refuses connections.
  The answer to an upload request keeps its connection open for the
  next request, for at most 1 s (`Connection: keep-alive`, WEB-170), and
  so do the answers to backup session requests (BAK-52);
  every other answer closes it. The server closes a connection by
  sending its FIN and waiting up to 2 s for the browser's, so the
  connection ends without a reset; a browser that does not close in
  that time gets a reset. Workers per link: four over USB on the
  RP2350, two over USB on the RP2040, two over WiFi on both chips. The
  status names the workers of the link it was asked over (`workers`).
  Beside the event request (WEB-71) the page keeps at most that number
  less two requests in flight, at least one, so a worker stays free for
  the connections a browser opens ahead of time: further requests,
  upload requests among them, wait in the page for their turn, and a
  request's time limit (WEB-62) starts when it is sent. Until the status
  names the workers, the page takes two. It retries a refused connection
  after 1 s without showing `reconnecting…` for the first retry
  (OQ-WEB-14). A connection that finds every worker taken is closed
  without an answer.
- WEB-16a: The HTTP server keeps the request line and the header fields it
  uses (`Content-Length`, `Authorization`) and drops every other field
  while it reads the header, so a header of any length is accepted as long
  as the kept lines fit the 1 KiB header buffer. Browsers send the cookies
  of every server they have seen at the board's address, which make a
  header several KiB long.

## 3. USB network link

- WEB-20: The USB device shall add a CDC-NCM network interface to the
  composite device of PLT-100, beside the CDC ACM console: on RP2350
  boards always, on the RP2040 while the USB network link holds the
  region of BCF-48 (WEB-25).
  The interface needs no driver installation on macOS, Linux and
  Windows 10/11 (measured on macOS and Windows 11,
  `docs/research/usb-network-spike.md`).
- WEB-21: USB mass-storage mode (PLT-103) and the USB network link are
  exclusive: in card-reader mode the computer owns the card's file system
  and the network interface is absent.
- WEB-22: The device runs a DHCP server on the link. It hands the computer
  one address and announces no router and no DNS server, so the computer's
  other connections keep their routes and name resolution.
- WEB-23: The device address on the link is fixed: by default `10.83.0.1`
  with the computer at `10.83.0.2` (/24), configurable with the board key
  `[web] usb-address` (BCF-21). The fixed address is the documented fallback for
  finding the device.
- WEB-24: The USB link needs no password: whoever can plug in the cable
  has the SD card in reach.
- WEB-25: On the RP2040 the RAM disk, WiFi and the USB network link share
  the 64 KiB region of BCF-48, and the board configuration gives it to one
  of them at boot:
  - WiFi when the board configuration has `[wifi] ssid` (BCF-52);
  - the RAM disk when `[ramdisk] id` is set (BCF-40); BCF-48 and BCF-49
    settle a board with both;
  - otherwise the USB network link, unless `[web] usb` or `[web] enabled`
    is `false`, which leave the region unused.

  A change of these keys that gives the region to another use takes
  effect after a restart. The console's answer to the change and the log
  say `The 64 KiB RAM region goes to <use> after a restart; <use> holds
  it now`, and the status view says it (WEB-86). On a module with WiFi
  the USB link takes the region after the start-up scan of WEB-155a;
  the WiFi chip is off from then on, and the Board tab lists the
  networks that scan found.
- WEB-26: RAM of the USB network link on the RP2040: the NCM packet
  buffers, the network stack with its sockets (two HTTP workers by
  WEB-16, the DHCP server, mDNS), the HTTP workers' buffers, the mDNS and
  DHCP buffers, the core-0 mailbox (WEB-56) and the futures of these tasks
  live in the region of BCF-48. Core 1 runs them beside the console on a
  16 KiB stack at the end of the region, which the start-up's SD
  measurement leaves alone: a poll of the network stack takes more than
  5 KiB of stack, and the USB interrupt and its executor come on top. The
  measured figures go into OQ-WEB-13.

## 4. WiFi link

- WEB-30: In station mode (an effective `[wifi] ssid`, BCF-32) the device obtains its address by
  DHCP and sends its host name with the request (DHCP option 12), so routers
  list it by name. `[web] wifi-address`, `wifi-netmask` and `wifi-gateway` set a
  static address instead.
- WEB-31: Not planned (decided 2026-12-19): the device opens no access
  point of its own. First-time setup goes over the SD card's `[wifi]` keys
  (BCF-32) or `spork-board-import.toml`, the USB console, or, on the
  RP2350, the page over the USB link (WEB-45, WEB-156). An access point
  would add only setup from a phone with the USB port and the card out of
  reach, against an open or weakly secured configuration network in radio
  range (OQ-WEB-3), a DHCP and a catch-all DNS server, and a WiFi client
  on the test rig.
- WEB-32: Over WiFi the server is off unless `[web] password` is set; every
  request then needs it, except that the backup requests also take the
  backup password (BAK-53). A password saved over the web interface applies
  at once; a removed one at the next restart, so the page that removed
  it can still restart the board.
- WEB-33: Losing the configured network leaves the device retrying the
  configured network.

### 4.1 WiFi on the RP2040 (Pico W)

The RP2040 build serves the page over the CYW43439 of the Pico W. Its WiFi
shares a 64 KiB RAM region with the RAM disk and the USB network link
(BCF-48, WEB-25), and its core 1
shares the XIP cache and PIO 0 with the SCSI path.

- WEB-34: The RP2040 joins the network of the board's `[wifi] ssid` at
  boot (BCF-52) and offers station mode (WEB-30), the password rule of
  WEB-32, mDNS and DNS-SD with both names (WEB-40, WEB-41, WEB-44) and
  the URL report of WEB-42.
- WEB-35: RAM budget: the CYW43439 driver with its packet buffers, the
  network stack with three sockets (two HTTP workers, mDNS), the HTTP
  workers' buffers and the core-0 mailbox (WEB-56) fit in the 64 KiB
  region of BCF-48. Estimate for the driver, packet buffers and stack:
  30 to 45 KiB; the measured figure goes into OQ-WEB-13.
- WEB-36: SCSI throughput with WiFi active: with the page open on the
  Status tab (event request open, activity counters polled every 2 s,
  WEB-76), sequential reads and writes over SCSI reach at least 80 % of
  the throughput of the same build with WiFi off. Both are measured with
  sequential `dd` from Linux (PLT-160) on a card image, since the RAM
  disk is off while WiFi is on (BCF-48); the figures go into OQ-WEB-15.
- WEB-37: With WiFi enabled, the RP2040's SCSI hot path (selection, the
  PHY transfer loops, parity and the data-phase handling of the target
  core) runs from RAM (PLT-153), so that core 1 running the network stack
  from flash does not evict it from the 16 KiB XIP cache. The RAM it
  takes comes from outside the region of BCF-48 (OQ-WEB-15).
- WEB-38: PIO and DMA on the RP2040: the CYW43439 gSPI program runs on
  PIO 0 beside the SCSI programs, in one state machine, in the
  instructions the SCSI programs leave (23 of 32 are in use, and the
  gSPI program takes 8, OQ-WEB-16), with one DMA channel that moves
  transmit and receive one after the other. The SD card keeps PIO 1,
  whose 32 instructions the SDIO programs fill.
- WEB-39: Power: the WiFi chip is powered only when the board
  configuration enables WiFi (BCF-48, NET-3), "Find networks" (WEB-155)
  asks for a scan, or for the start-up scan of WEB-155a; its transmit
  peaks reach
  about 300 mA. When the board runs from TERMPWR alone and WiFi is
  enabled, the firmware logs `WiFi enabled while powered from the SCSI
  bus (TERMPWR); transmit peaks draw about 300 mA`, on boards that can
  tell their supply (OQ-WEB-17). Applies to the Pico 2 W as well.
- WEB-39a: A fault of the WiFi chip leaves the rest of the board running.
  When the chip does not answer on its bus, its firmware does not load or
  its configuration fails, the firmware logs `WiFi off: <reason>; the chip
  is powered down until the next restart`, powers the chip down and
  reports the state in the status (WEB-86, WEB-154); the USB link, the
  console and the SCSI bus keep working. An error the chip answers to a
  command later is counted (`ioctl_errors` in the status) and ends that
  command only. A join that fails is retried as WEB-33 says, and each
  failure is logged with its reason (NET-13); a `[wifi] password` the
  chip would refuse (NET-6) is reported without an attempt.

### 4.2 Ethernet link (scsi-spork board)

- WEB-46: With an Ethernet controller present (HW-44, PLT-158) and
  `[ethernet] enabled` (BCF-54), the device serves the web interface over
  Ethernet. It obtains its address by DHCP with its host name (DHCP
  option 12); `[web] ethernet-address`, `ethernet-netmask` and
  `ethernet-gateway` set a static address instead.
- WEB-47: The board's own Ethernet MAC address is `[ethernet]
  mac-address`, by default a locally administered address from the
  board's unique ID: `02` followed by bytes 3–7 of the ID. It differs
  from the MAC address of the network devices (NET-9, NET-45).
- WEB-48: Over Ethernet the server follows the password rule of WiFi
  (WEB-32): off unless `[web] password` is set, and every request needs
  it.
- WEB-49: When the cable is plugged in, the device asks for an address
  again (DHCP) and announces its names (WEB-40); when it is pulled, the
  link's URLs leave the status page and the console (WEB-42). WiFi and
  Ethernet run side by side, each with its own address.
- WEB-52: The console command `i` and the status page show the Ethernet
  link: controller found, cable, speed and duplex, address and URLs, or
  why the link is off (WEB-43).

## 5. Finding the device

- WEB-40: The device answers multicast DNS on every link as `<host>.local`,
  `<host>` from `[web] hostname`, default `spork`, and advertises the web server
  by DNS-SD as `_http._tcp`. It announces these records unsolicited
  (RFC 6762 section 8.3) when it starts and each time a link comes up,
  three times within 3 s, so a computer resolves the names right after
  the device is plugged in again.
- WEB-41: It also answers to a unique name `spork-XXXX.local`, XXXX the last
  four hex digits of the board's unique ID, so several devices on one
  network can be told apart. The unique name is printed on the status page.
- WEB-42: Each time an address is assigned or changes, the device shall
  report the URLs it is reachable at (name and numeric address per link) in
  the log, on the USB console and on the front panel display. Every URL the
  device, its documentation and its files show is written with `http://`:
  browsers upgrade a bare name typed into the address bar to HTTPS, and
  the device serves HTTP only (OQ-WEB-7).
- WEB-43: The console command `i` prints the network status and URLs
  (extends PLT-102); for WiFi the state, the network, the address with
  the signal strength in dBm and the URLs, or why WiFi is off or not
  joined. A board with a network set and no `[web] password` reports
  WiFi as off until a web password is set (WEB-32), naming the network.
- WEB-44: The device has an IPv6 link-local address on each link (modified
  EUI-64 from its MAC address) and answers mDNS AAAA queries with it, so
  that hosts resolving `.local` names for both address families get both
  answers at once. Without an AAAA answer, macOS waits 5 s per lookup.
- WEB-45: Launch drive: the USB device shows the generated read-only
  drive `SPORK` of USB-1 to USB-51, independent of the SD card, beside the
  network interface on the RP2350 and beside the console on the RP2040.
  Its `OPEN-SPORK.html` opens the web interface at the device's `http://`
  address (WEB-42: the USB link address on the RP2350, the WiFi address
  on an RP2040 that has joined its network), and its `README.TXT` lists
  the URLs. Opening the file in any browser leads to the application without
  typing a name. The volume is absent in USB mass-storage mode (WEB-21).

## 6. Configuration keys

The keys of `[web]`, `[wifi]` and `[ethernet]` are board configuration;
their table is BCF-21.

## 7. Card reader fallback

- WEB-50: The firmware writes the application to the SD card root as
  `spork-config.html` when the file is missing or older than the firmware's
  copy, so a card always carries a matching application.
- WEB-51: Opened from the card in a card reader, without a device, the
  application reads the card through the browser's folder picker, offers
  the same editor, and saves by downloading the new `spork.toml` for the
  user to copy to the card. In browsers with the File System Access API it
  writes the file on the card directly. Both write `spork.toml` and, for
  the board configuration, `spork-board-import.toml` (BCF-66), and no
  other file (SCF-3).

## 8. Design constraints

The application runs in the browser; the firmware stays small. Every
response except an upload's (WEB-170) and a backup session's (BAK-52) closes its connection, and core 0 serves requests that need the
card or the parser between SCSI commands on its idle stack through one
mailbox from core 1:

| | RP2350 | RP2040 (USB link or WiFi) |
|---|---|---|
| HTTP workers (WEB-16) | four now, eight asked | two |
| Event requests held (WEB-73) | half the workers | one |
| Core-0/core-1 mailbox | 16 KiB | 8 KiB, inside the region of BCF-48 |
| Main stack | 42,896 bytes, deepest path 28,240 (PLT-154, OQ-PLT-17) | 80,328 bytes, deepest path 48,504 (OQ-WEB-13, OQ-PLT-17) |

Hence:

- WEB-55: The page renders every view in JavaScript from JSON the firmware
  serves: the status snapshot, the configuration schema (WEB-100) and the
  configuration model (WEB-102). Labels, help texts and layout live in the
  page and the schema, both served gzipped from flash, so the firmware's
  RAM use per request does not grow with the form. The page carries its
  icon inline (a `data:` URL), so a browser opening it requests nothing
  else from the device.
- WEB-56: The firmware parses, edits and validates `spork.toml` and the
  board configuration with `spork-config` (SCF-40, SCF-41, BCF-10) and is the only parser the device-served
  page uses. Each response that needs the parser or the card is built on
  core 0 within the mailbox (16 KiB on the RP2350, 8 KiB on the RP2040).
  The answers of the SD card tab's check and save (WEB-115, WEB-126,
  WEB-130), which carry the model (WEB-102), reach the page whole at any
  length: an answer longer than the mailbox comes as
  `{"part":[next,total],"text":"…"}`, `text` holding its bytes up to
  `next` of `total`. The page repeats the request with `at=next`; core 0
  builds the answer again and keeps the bytes from `next` on that fit
  the mailbox, ending at a character boundary; the page joins the
  pieces and reads the whole answer. A save writes the file only on the
  first request. So the model of every `spork.toml` within the text
  limit (`max_bytes`) reaches the page on both chips. An upload uses the mailbox as the query's 512 bytes
  and two halves behind it, so core 1 fills one half from the connection
  while core 0 writes the other to the card (WEB-170).

## 9. Layout and connection

- WEB-60: The page is, top to bottom: a header line (product name, the
  unique name of WEB-41, firmware version, connection state), the tab bar
  (Status, Board, SD card, Log), and the selected tab's content. Without
  a card the SD card tab shows the devices the board defines (WEB-75).
  Header
  line and tab bar have the content's width and centering, sit directly
  above the content, separated from it by a line, and stay at the top of
  the window while the content scrolls.
- WEB-61: The selected tab is kept in the URL fragment (`#status`,
  `#board`, `#card`, `#log`); reloading the page or opening a bookmark
  shows that tab. `#config` opens the SD card tab. `#card` without a card
  in the slot opens the Status tab.
- WEB-62: Connection state in the header: `connected`, `reconnecting…`
  when the device has not answered for 3 s, `restarting…` after a restart
  (WEB-134). Every request has a time limit (the event request 25 s, the
  others 5 s), so a link that is gone counts as a failure. On every tab
  the page sends a heartbeat, `GET /api/ping`, every second in which no
  other request was answered, which core 1 answers without core 0; every
  answered request counts as a heartbeat, and so does a request sent
  within the last 1.5 s and not yet answered; the activity refresh of
  WEB-76 runs in the heartbeat's turn and stands for it, so the
  heartbeat takes an HTTP worker only on an otherwise quiet link and the
  page's requests besides the event request do not overlap on a quiet
  page; on the RP2040 a request in flight holds the worker the heartbeat
  would need and stands for it until its time limit (WEB-16); an upload request that is
  sending counts as answered with each part of its body the device
  takes (WEB-170); a heartbeat without an answer within 1.5 s or
  a network error counts as a miss, and two misses in a row show
  `reconnecting…`, so the header shows it within 3 s of the link going
  away. A failed request is retried at once; a view's load (status,
  Board tab, SD card tab, file list) keeps retrying every 2 s and shows
  `Not connected.` only while the header does; while the device stays unreachable the page
  retries every 2 s, alternating between the page's host name and the
  device address from the last status (`network.ip`), so a name that no
  longer resolves does not keep it away. While not connected the content
  stays visible, dimmed, with the time of the last update, and unsaved
  configuration edits are kept. On reconnecting it reloads the status
  without a page reload, and when the boot identifier (WEB-71) changed it
  says that the device restarted.
- WEB-62a: A page notice (the device restarted, an action's outcome that
  belongs to no view) floats over the content at the top right, under the
  tabs, with space around its text and a shadow, so the content does not
  move when it appears or goes. It stays until its close button (×,
  labelled `Close`) is pressed or the state it reports ends (WEB-75); a
  new notice replaces it.
- WEB-63: At a width of 360 px the page needs no horizontal scrolling;
  tables become one block per row.
- WEB-63a: The content is grouped by headings and horizontal lines; the
  page draws no boxed panels. A collapsed section has a reason of its
  own: the page has one, "Diagnostics" of the Status tab (WEB-86).
  The header line and the tab bar form a coloured band; the selected tab
  joins one continuous sheet that holds the content; the control row and
  the sub-tabs form a tinted strip at the top of the sheet.
- WEB-63b: Colour palettes: Workstation (the default), Platinum, Beige
  box, Black cube, Amber and Green, each in a light and a dark variant
  that follows the system's colour scheme. A selector in the header line
  chooses the palette; the browser keeps the choice, so it applies to this
  page only and needs no board configuration.
- WEB-63c: The control row and the sub-tab row of the Board and SD card
  tabs, and the Log tab's sub-tab row, stay visible below the header band
  while the content scrolls. Below a width of 700 px only a slim control
  row (one line, the save state shortened) stays; the sub-tabs scroll
  with the content.
- WEB-63e: The page asks its questions and gives its notices in an
  in-page requester: a modal box over the page with the message and its
  buttons, Cancel and the action's verb ("Discard", "Restart", "Delete",
  …), or OK alone for a notice. Escape cancels, Enter presses the button with
  the focus. For an action that removes data or settings the focus
  starts on Cancel, else on the action.
- WEB-63d: The page's own text names the two configurations "card
  configuration" and "board configuration", in statements, notes,
  status lines, messages and tooltips; it names no file of them.
  `bluescsi.ini` keeps its name, since that is the file users have.
  Messages the firmware writes (WEB-128a) may name files.
- WEB-64: Sub-tabs: a tab whose content has views of its own (Log,
  WEB-65; Board and SD card, WEB-103) shows them as a row of tabs in the
  tab bar's style, smaller, at the top of its content; only the selected
  tab shows its sub-tab row, and only the selected sub-tab's content is
  shown. A row that does not fit the width wraps. The selected sub-tab is
  part of the URL fragment (`#log/ram`, `#log/file`, `#card/3`,
  `#card/system`, `#board/wifi`); the tab alone selects the sub-tab last
  shown in it, at first its first sub-tab.
- WEB-65: The Log tab has the sub-tabs "RAM log" and "log.txt" (WEB-64).
  The selected log updates by itself: the RAM log when the event request
  reports a new log end (WEB-71), `log.txt` every 5 s while the tab is
  shown. While the view is at its end it follows new lines; scrolling up
  stops following and shows a small "new lines ↓" control that scrolls to
  the end and follows again. Selecting a sub-tab, also the one already
  selected, reads its log afresh.

## 10. Live updates

- WEB-70: The firmware keeps a state generation number and increments it on
  every change the page shows, except activity counters (WEB-84) and log
  lines: card removed or inserted, configuration file written, apply or
  reload, a target added, removed or changed, medium ejected or inserted,
  image creation progress (WEB-163), restart pending.
- WEB-71: `GET /api/events?gen=N&log=P` waits for a change: it answers at
  once when the generation differs from N or the RAM log end is past P;
  otherwise it answers when either changes, or after 20 s. The answer
  holds the generation, the log end and a boot identifier that differs on
  every power-up or restart. The page keeps one such request open while it
  is shown and loads what changed after each answer. It ends the waiting
  request early only when what it watches changes (the RAM log shown or
  not, WEB-65); on the RP2040 the new request follows 300 ms later, after
  the board has let go of the ended one at its next look at the
  connection (WEB-16).
- WEB-72: The page shows a change within 1 s of the firmware recording it
  on core 0. The wait is answered from core 1 and does not wait for the
  SCSI bus to be free.
- WEB-73: At most half of the HTTP workers hold a waiting event request:
  two on the RP2350 with four workers, one on the RP2040 with two. A
  request beyond that is answered at once with `busy`; that page then
  polls `GET /api/status` every 2 s.
- WEB-74: Card removal and insertion are recorded when the firmware notices
  them, at the slot check of PLT-058 (OQ-WEB-9), and on boards with a
  card-detect switch (HW-31) within 100 ms of the switch changing.
- WEB-75: Without a card:
  - Status says "No SD card" once, in the SD card group; the device table
    lists what the board still answers (WEB-81) or says "No devices".
  - The SD card tab shows the ID row with the devices the board defines
    (the RAM disk) and the action that puts the RAM disk at an unused ID
    (WEB-150); the card's sub-tabs and the text view are left out, and
    the control row says "No SD card". When the card is removed while the
    tab is shown, the page says "SD card removed", and the notice goes
    when a card is inserted again; the card form's
    unsaved edits stay in the page. The Board tab (WEB-103) stays
    editable.
  - The image picker (WEB-161) is empty; the log tab shows the RAM log and
    says that `log.txt` needs a card.
  - On insertion the page reloads status, configuration and images by
    itself. Unsaved card edits kept from before the removal are offered
    again when the SD card tab is next opened: they are checked against
    the inserted card's file as in WEB-116, and when they do not apply to
    it the page says that they cannot be saved and offers to discard
    them.
- WEB-76: The activity counters refresh every 2 s while the Status tab is
  shown and the browser shows the page; a hidden page keeps only the event
  request (WEB-71) open.

## 11. Status view

- WEB-80: The group "This board" shows the board at a glance, one short
  label and value per line:
  - Role: target (emulates SCSI devices) or initiator at its ID with the
    initiator job's state;
  - SCSI IDs: the IDs it answers, or "none", followed by the IDs of
    tapes and CD-ROMs not served for lack of system RAM (WEB-81a);
  - Hosts seen: the initiator IDs seen selecting since power-up, or
    "none";
  - Bus resets: the count since power-up;
  - Card configuration (with a card): "on the SD card", "converted from
    `bluescsi.ini`" or "built-in defaults", followed by the card mode
    ("compatible mode", "native mode", SCF-53), with a check mark, or the
    number of problems the last load found (SCF-10) linking to the SD card
    tab, which shows each at its setting. A tape or CD-ROM not served
    for lack of system RAM (WEB-81a) counts as a problem. Notices of the load (the system
    preset in use, CFG-041) go to the log and count as no problem;
  - RAM disk and Passthrough: on with ID and size, or off; "set by
    the card configuration" when the card overrides the board's value
    (BCF-34);
  - ROM drive (PLT-121): "empty", or its size, device type, block size
    and stored ID, with the region's capacity; while it is programmed,
    the file and the progress (PLT-122);
  - Board settings: stored or factory defaults, the problems of the load
    (BCF-91) linking to the Board tab, and a link to the Board tab
    (`#board`).
  A label with several values shows each on a line of its own; a wrapped
  line is indented. This holds for every group of the Status tab.
  The card configuration line links to the SD card tab (`#card`). The
  network links are in the Network group (WEB-86).
- WEB-81: The table "Devices on the SCSI bus" has one row per SCSI ID the
  board answers, in ascending ID order. Columns:
  - ID;
  - Device: the emulated device in words (hard disk, removable disk,
    CD-ROM drive, tape drive, magneto-optical drive, floppy drive,
    Zip 100, network adapter, printer);
  - Reports as: vendor, product and revision as INQUIRY returns them to
    the host, inner runs of spaces kept, trailing spaces dropped;
  - Medium (WEB-82);
  - Capacity: in binary units and as "N blocks of B bytes"; for tapes the
    image size and the capacity limit (TAP-96);
  - Transfer (WEB-83);
  - Activity (WEB-84).
  Each cell shows its main value; the detail (where the image came from,
  the block count, the negotiation, the command counts) is the cell's
  tooltip. CHECK CONDITION replies that report a fault stay visible
  beside the last command (WEB-84).
- WEB-81b: Each ID seen selecting as an initiator (WEB-80, "Hosts seen")
  that the board does not answer has a row of its own in ID order:
  "Host", "initiator, seen selecting devices on the bus". Its ID sub-tab
  on the SD card tab says "host" instead of "not used" and notes that a
  device at the ID would collide with the initiator.
- WEB-81a: A tape or CD-ROM the last load found no media slot for
  (PLT-155) has its row in the table of WEB-81 too, at its ID: device,
  image path, and in place of capacity, transfer and activity "⚠ not
  served: not enough system RAM for another tape or CD-ROM (this board
  serves N at a time)". The status snapshot lists these IDs with their
  device and path (`load.unserved`) and the slot count
  (`load.media_slots`). Rationale: on a VAX the CD-ROM at ID 4 was
  missing from the table without a word.
- WEB-82: The Medium column names the image by its path on the card, the
  directory part dimmed, and states special cases in words:
  - passthrough (CFG-110): "Whole SD card (passthrough, no image files
    found)";
  - `RAW:` range: "SD card sectors A to B";
  - RAM disk (BCF-40): "RAM disk, contents lost at power-off";
  - ROM drive (DSK-45): "ROM drive in the board's flash" with the
    "read-only" tag;
  - image list or image directory: the current file and "2 of 3";
  - removable device without medium: "No medium (ejected)";
  - a read-only image file: a "read-only" tag.
  The detail says where the image came from: "configured in
  the card configuration", "found by its file name", "from bluescsi.ini", "board
  configuration".
- WEB-82a: For an ID with an image switch (DSK-120) the Medium column
  names the position the image in use belongs to, after the image. When
  the switch was moved since, it names the position now and what brings
  the other image: the next restart of the board, or the next bus reset with
  `switch-on-reset`. The status JSON has the switch in `load.switch`:
  `null` without the input, else `closed` and, as a bit per ID, `ids`
  (with a switch), `used` (holding the image of the closed switch) and
  `reset` (`switch-on-reset`).
- WEB-83: Transfer is shown per initiator that has negotiated with the
  target: "asynchronous", or "synchronous, 10.0 MB/s" with period in ns
  and offset as detail, and "wide" for 16-bit transfers; before any
  negotiation "asynchronous (not negotiated)". Agreements are per
  initiator by OQ-WEB-10.
- WEB-84: Activity per target: the last command by name (`READ(10)`) and
  its age ("3 s ago"), the number of commands, bytes read and written, and
  CHECK CONDITION replies since power-up. Core 0 keeps these as counters
  per target, updated once per command, and publishes them with the status
  snapshot. CHECK CONDITION replies count in two groups: faults, whose
  sense key is MEDIUM ERROR, HARDWARE ERROR, COPY ABORTED, ABORTED COMMAND
  (a parity error among them), VOLUME OVERFLOW or MISCOMPARE, show as a
  warning beside the last command ("⚠ 2 CHECK CONDITIONs reporting a
  fault"); the others are part of normal operation (a filemark, the end of
  the medium, a block of another length than asked for on a tape, no
  medium, unit attention, a refused request, blank check) and are counted
  in the cell's detail ("38,135 other CHECK CONDITIONs").
- WEB-85: When CFG-110 leaves the card off the bus, a note above the
  device table says "No images found on the SD card. The card is not presented
  on the SCSI bus because SD card passthrough is off.", lists the names
  looked for (CFG-110) and links to the passthrough setting (WEB-153).
- WEB-86: Below the device table the Status tab has three groups, one
  label and value per line:
  - Hardware: chip and clock, the WiFi chip or "none", the SCA connector
    (WEB-108b);
  - Firmware: version and commit, uptime, the board configuration's save
    count (BCF-6) and whether a change waits to be saved;
  - Network: the links that serve the page (USB, WiFi) with their
    addresses, and for a link that is off the reason in words: on the
    RP2040 the use that holds the region of BCF-48 or the key that turns
    the link off (WEB-25), with "after a restart" when the saved board
    configuration gives the region to another use; the reasons speak of
    what the user set or uses ("WiFi is in use", "no WiFi network is
    set"), never of RAM or requirement IDs; the names
    (`<host>.local`, the unique name of WEB-41), while the USB link
    serves its IPv6 address and the computer's address on it when they
    are known, and the counts of HTTP requests and mDNS answers.
  A collapsed "Diagnostics" section for developers holds the free stack
  of both cores, the slot check counters, the state generation and the
  boot identifier (WEB-71).

## 12. Configuration: schema and model

- WEB-100: The Board and SD card tabs are forms generated by the page
  from the configuration schema, `GET /api/config/schema`. The schema is generated
  at build time from the key tables of `spork-config`; a test checks that
  the schema, the parser and `docs/manual/src/configuration.md` list the same tables
  and keys. Per key it holds: where it is stored (card, board, or board
  default with card override; BCF-21, BCF-22), tables it is allowed in,
  name, label,
  one-line help, value type, unit, enumeration names, range or length,
  character set, built-in default, the device types it applies to, its
  apply class (WEB-131) and whether it is an advanced setting (for other
  clients; the page shows every key in its group). Gzipped, it
  is at most 8 KiB.
- WEB-100a: The forms show the settings the firmware acts on. These keys
  stay valid in the files, are parsed and checked, and are set in the
  text view alone until the firmware implements them; their messages
  appear in the tab's message list (WEB-127):
  - `[system]`: `speed-grade`, `enable-front-panel`, `max-volume`,
    `max-bus-width`, `debug-ignore-busy-free`, `phy-mode` (accepted for old
    files, without effect);
  - device keys: `disable-mac-sanity-check` (the quirk
    `apple-image-check` covers it), `sector-sd-begin`, `sector-sd-end`;
  - the table `[timing]`;
  - in `[initiator]`: `bus-width` and the USB drive keys `msc` and
    `msc-*`;
  - the card's `[wifi]` table: a setup feature of the file, through which
    a board whose flash memory holds no network joins the card's network
    (BCF-32).
  `disable-i2c` reads "Buttons on GPIO 16 and 17": on, the two pins read
  the board's buttons.
- WEB-101: The SD card tab and the Board tab each work on a working copy
  held by the page: `spork.toml` and the board configuration. The
  firmware applies edits to them, checks them and computes their model
  (WEB-115, WEB-126); the page renders.
- WEB-102: The model of the working copies, per scope (card: `[system]`,
  `[defaults]` in compatible mode, each SCSI ID with its LUNs,
  `[initiator]`, `[timing]`; board:
  `[ramdisk]`, `[passthrough]`, `[web]`, `[wifi]`, `[board]`, board
  `[system]`): for each key the configured value and its line, the
  effective value, and the effective value's source: built-in default,
  board configuration, system preset (named), device preset (named),
  `[system]`, `[defaults]`, `[device.<id>]`, image file name, image
  content (VHD footer, cue sheet), the card mode's quirk set
  (`original-defaults`, SCF-54), or a `bluescsi.ini` line (BCF-34).
  Each SCSI ID also carries the values its device derives: its effective
  type, block size and identity (vendor, product, revision, and the
  serial where the identity has one), the geometry of its open disk image
  (DSK-48 to DSK-50; source: the image) and a tape's early-warning zone
  from its capacity.
  Image file names are a source in compatible mode only (SCF-62). Sources
  from image names and contents refer to the files on the card at the
  time of the request.

## 13. Configuration: form

- WEB-103: Two tabs hold the configuration, each with its own form,
  save state and actions. Top to bottom each tab has the control row
  (save state, "Edit as text", Discard, Save and, on the SD card tab,
  Save and apply; WEB-130) and its sub-tabs (WEB-64). The save state is
  one line that says where the settings go: "Saved on the SD card" or
  "Saved in the board's flash memory", and with changes "3 changes · Save
  writes them to the SD card" (Board tab: "… to the board's flash memory"). On
  the SD card tab, changes that include settings the board stores (the
  RAM disk, WEB-103a) read "… to the SD card and the board's flash", and
  changes of those alone "… to the board's flash". On narrow screens
  the line shows the number of changes or "Saved" alone.
  - "SD card": without a card the tab says "No SD card. The board's own
    devices are shown; devices from the card need one." Sub-tabs: the label
    "ID" (not a tab), then one sub-tab per SCSI ID from 0 to the board's
    highest ID named by its number, dimmed while the ID has no device and
    selectable to set one up; then Images (WEB-164), Device defaults
    (WEB-105, compatible mode), System (WEB-106) and Initiator
    (WEB-106c).
    The tab alone opens the lowest ID with a device.
  - "Board": Sub-tabs: Passthrough (WEB-153), Web interface (`[web]`, its static WiFi address
    as a group; on a board that runs either WiFi or the USB network link
    (BCF-48) and has the USB link off, a note under the USB network link
    says why in the words of the status (WEB-80) and when it starts: "The
    USB network link is off: WiFi is in use. It starts when no WiFi
    network is set."), WiFi (WEB-154), Board settings (`[board]`, the group "Time and log" with
    `[time]` and `[log]` (BCF-21; the time zone: WEB-158), and the board defaults of BCF-22,
    grouped as in WEB-106), Firmware (WEB-172), and Import, export,
    reset (WEB-152).
    The Board tab holds the settings of the board itself; devices,
    including the RAM disk the board defines, are on the SD card tab.

  A sub-tab whose scope has an error or a warning is marked.
- WEB-103a: The SD card tab's ID row lists every device whatever its
  source: those of the card configuration, the RAM disk (board
  configuration) and the whole-card passthrough disk, in both card modes
  (SCF-63). Fields of the board
  configuration on the SD card tab (the RAM disk's) edit the board's
  working copy (WEB-101): the tab's change count and save state include
  them, Save and "Save and apply" save each configuration that has
  changes, and Discard discards both.
- WEB-104: Each ID sub-tab begins with a status line: the ID, where the
  device is defined ("defined on the card", "defined on the board (RAM
  disk)", "defined on the board (passthrough)"), its state (configured,
  found by file name in compatible mode) or "not used", and the
  effective device (WEB-108). An unused ID shows no device settings:
  in native mode the switch of WEB-104f puts a device there, in
  compatible mode the status line names the file name that would put a
  disk there (SCF-88) and the Image group of WEB-104a follows, whose
  "Assign by its name" gives a file that name. Below the status line of
  an ID with a device, the LUN row of WEB-104c. Its fields, in groups:
  - device: device type and device preset, block size,
    `max-sync-speed`. The schema names each preset's device type; the
    preset list holds the presets of the ID's effective type (in Device
    defaults those of its `type`, all without one), and a set preset of
    another type stays selected, marked "not for a <type>";
  - image, by the card mode: WEB-104a (compatible), WEB-104b (native),
    with the image menu of WEB-104d. At the RAM disk's ID the RAM disk
    section (WEB-150) comes first, then the card's device keys for the
    ID, since they apply to the RAM disk (BCF-33);
  - identity: vendor (8 characters), product (16), revision (4), serial;
  - the keys of the effective device type only: eject and reinsert keys
    for removable media, audio keys for CD-ROM, capacity, early warning,
    density and volume keys for tape, geometry for disks;
  - quirks (WEB-110);
  - other: the remaining device keys.
- WEB-104a: Image source in compatible mode (SCF-55, SCF-56):
  - An image found by its file name (a file, a cue folder, a folder
    tape, a directory `HDn` to `ZPn`) is shown read-only: its path,
    "assigned by its file name", and the ID, LUN, device type and block
    size the name gives, each read-only with "from the file name" as its
    source (a `type` set for the ID shows its line). The other fields
    stay editable. A note says how to change the assignment: rename the
    file in the Images sub-tab (WEB-171), or convert the card to native
    mode (WEB-144).
  - An ID without such an image has the menu: none, one image (`image`)
    and an image directory (`image-dir`, with `image` as its first
    image). The fields of the chosen source follow. Choosing another
    source removes the keys of the previous one; picking a file or
    directory sets the source too. One image is chosen in the image menu
    (WEB-104d), a directory with the picker (WEB-161).
  - An image list (`images`) or a range of card sectors (`RAW:`) in the
    file keeps working: the menu names it, the ID page shows it
    read-only with the note "Set in the card configuration's text; choose
    one image or an image directory to replace it".
  - Picking a file for the ID also offers "Assign by its name": the file
    is renamed so its name assigns it to this ID (the name rule of
    SCF-88, with the ID's device type and block size), shown before and
    after, as a rename of WEB-171. It is offered at LUN 0 for files
    outside image directories whose name does not assign them to this
    ID already, and asks before it renames.
- WEB-104b: Image source in native mode (SCF-60, SCF-61): the menu of
  WEB-104a (none, one image, an image directory) and, where a ROM drive
  is programmed, the ROM drive. The
  device type is the first field of the device group; an ID with an
  image and no `type` shows the warning of SCF-61. Type and block size
  come from the device table alone; the image menu (WEB-104d), the
  picker (WEB-161) and the Images sub-tab (WEB-166) set the image.
- WEB-104g: Image switch (DSK-120): for disks, on a board with the input,
  the image source menu of WEB-104a and WEB-104b also offers "Two images,
  chosen by a switch". Its fields are the image menus "Switch open"
  (`image`) and "Switch closed" (`switch-image`) and the checkbox "Switch
  at bus reset" (`switch-on-reset`), with a note that says where the
  switch connects. "● now" marks the position the switch is in and
  follows it. Changing from "one image" keeps the image for the open
  switch; another source removes `switch-image` and `switch-on-reset`.
  LUNs from 1 to 7 do not have this source. In compatible mode
  (DSK-120a) the menu shows it disabled with the words "needs native card
  mode"; one the file sets is shown with a note that links to the
  conversion.
- WEB-104d: Image menu. With the image source "one image" the image is a
  select of the image candidates (WEB-160) that fit the ID's effective
  device type by the rule of WEB-161, one option group per folder, the
  card root first, folders and entries in the name order of CFG-091. The folders read are the card root, the scan
  directories, the configured image directories and the folders in them,
  up to 16 folders. Folders are entries for CD-ROM drives and tapes (cue
  folders, folder tapes, CFG-090). An entry another ID uses says so
  ("in use by ID 3") and cannot be chosen. A set image that the list lacks stays listed and
  selected; unset, the menu selects "none". Choosing an entry writes
  `image`, "↺" removes it. The page reads the list when an ID sub-tab
  shows the menu and again after each load of the card configuration and
  each change of the card's files.
- WEB-104e: A tape or CD-ROM image that found no free media slot at the
  load of the card configuration (PLT-155) shows in its ID's status
  line the reason of WEB-81a, "not served: not enough system RAM for
  another tape or CD-ROM (this board serves N at a time)", with the
  device type its name or the configuration gives and the image path;
  its ID sub-tab is dimmed and marked like one with a problem, and the
  Images sub-tab does not count the image as in use. Rationale: on a VAX with a tape at ID 3 and a CD-ROM
  at ID 4, the sub-tab of ID 4 said "hard disk, configured", the type
  of an ID without a device.
- WEB-104f: In native mode each ID sub-tab of the card (not the RAM
  disk's or passthrough's ID) has the switch "Device enabled" in its
  status line. At an unused ID it is off; switched on, it adds the empty
  table `[device.<id>]` to the working copy, and the device settings
  follow. Switched off, a device keeps its settings with `enabled =
  false` (SCF-15); a table that holds nothing else and has no LUNs is
  removed instead. Switched on again, `enabled` is removed. "Save and
  apply" takes the ID off or puts it back without a restart. In
  compatible mode the images' file names decide which IDs have a
  device, and the sub-tab has no switch; `enabled = false` set in the
  file's text still applies. An ID that is
  off shows "off the bus" with the device it would be, its ID tab is
  dimmed, the Images sub-tab names its image "ID 4 · off the bus" and
  lets it be renamed and deleted, and the status table (WEB-81) lists
  it in ID order with "off the bus" across its columns, so the ID is
  seen free for another device. Rationale: attaching a real tape or
  CD-ROM drive to a full bus took renaming image files.
- WEB-104c: LUNs (SCF-70, SCF-71): below the status line each ID sub-tab
  has a row "LUN 0" followed by each configured LUN from 1 to 7 and "Add
  LUN", which writes the empty table `[device.<id>.lun.<n>]` of the
  lowest unused LUN into the working copy (WEB-115) and selects it; Save
  writes it like any other change. The selected LUN is part of
  the URL fragment (`#card/3/lun/1`). A LUN from 1 to 7 shows its image
  source and device fields, checked as LUN 0's, and an action that
  removes its table. A served LUN shows "Served: <image>."; one that is
  not served (SCF-71) shows the note "Configured, not served (the log of
  the last load gives the reason). The host sees no device at this LUN."
  and is marked "not served" in the LUN row. The Status tab lists each
  served LUN in a row under its ID: "LUN <n>: <image>". The status JSON
  carries them as `luns`, a list of `{id, lun, path}`.
- WEB-105: "Device defaults", in compatible mode, has the fields of an
  ID sub-tab without the image source and the status line, and writes
  `[defaults]`. Native mode has no Device defaults sub-tab; a
  `[defaults]` table in a native `spork.toml` (SCF-62) is listed among
  the System sub-tab's messages with two actions: "Copy into each
  device", which folds it as SCF-82 does, and "Remove".
- WEB-106: System holds the `[system]` keys grouped as: card mode
  (WEB-144); system preset; bus (parity, SCSI-2, unit attention,
  selection latch, selection and phase delays, sync speed, bus width, LUN
  mapping); quirks (WEB-110); image discovery (`scan`, `dirs`; compatible
  mode); logging (`debug`, `debug-ids`); LED (WEB-108a); CD audio; ROM
  drive; other (the remaining keys). WEB-100a names the keys the form
  leaves to the text view.
- WEB-106c: Initiator holds the card's `[initiator]` keys the firmware
  acts on (INI-): `mode`, `id`, `max-retry`, `density`, `use-read10`,
  `identify`, `vhd`, `image-handling` and `parity`, under the lead "In
  initiator mode the board is the host and copies the devices on the bus
  to the SD card; it emulates no devices. “Save and apply” restarts the
  board in the mode set here." with a link to the Board tab's "Image
  automatically" (`[initiator] auto-image`, WEB-179). With the board in
  initiator mode the SD card tab stays available while no copy
  runs (WEB-178), so the mode is switched off here as well.
- WEB-107: Each field is one row: its label, followed by a colon, in a
  column of fixed width, then the input, as wide as its kind of value
  needs (narrow for numbers and sizes, wide for paths), and its unit.
  Every field shows its effective value plainly: a checkbox is checked
  when the value is on, a select shows the effective entry, a text field
  shows the value set in the scope as its value and the value in effect
  in grey as its placeholder. No field without a value of its own is
  blank: it shows the inherited or built-in value, at an ID the value
  the device derives (WEB-102: identity, type, block size, geometry) and
  for `max-sync-speed` the System value; a key without any value names
  what applies: "all" (`debug-ids`), "DHCP" (static WiFi address fields),
  "the module's" (MAC address), "by device type" (identity keys in
  Device defaults), "by capacity" (geometry of an ID without an image),
  "none" (serial without one, WiFi network). The one-line help is the tooltip of the label and the
  input; for an inherited value from elsewhere than the built-in default
  the tooltip also names its source ("Value from preset mac-plus", "Value
  from [defaults]", "Value from the file name", "Value from the board").
  On touch screens the help shows below the field while the field has
  the focus.
- WEB-107c: A field whose key is set in the scope is marked by an accent
  bar in the left margin of its row and has a "↺" button that removes
  the key; an unset field has neither, so a key set to its inherited
  value differs from an unset one. The button shows while the pointer is
  over the row or the row has the focus, and always on touch screens.
  Its tooltip names the value the field returns to and where that comes
  from: "Back to the default: off", "Back to Device defaults: LAB",
  "Back to the board's value: on". A password field keeps its own
  remove action (WEB-111). A value converted from `bluescsi.ini` shows
  the original line.
- WEB-107a: A field under a heading does not repeat the heading's words:
  the schema gives such a field a short label (`sl`) the form shows, so
  under "Static WiFi address" the fields read Address, Netmask and
  Gateway, under Device the type and preset read Type and Preset.
- WEB-107b: A key with a fixed set of values is chosen from a list: names
  (`type`, presets, speed grade, security, reset sensing, image handling)
  and numbers with names (`max-bus-width` and `[initiator] bus-width`:
  8-bit, 16-bit) as a select, `true`/`false`/`"auto"` as a select of
  auto, on and off. Speed grade names match without regard to case. A
  select lists each value once: unset, it selects the effective value
  and carries no change marker (WEB-107c); choosing a value sets the
  key, "↺" removes it. A select whose key has no effective value (no
  preset, no ID) has one entry "none". Device types read in words
  ("Hard disk", "Removable disk", "CD-ROM drive", …), each option's
  value being the TOML value. Quirk selects keep their own entry "as
  System"/"as defaults" (WEB-110). A list of numbers from a range of at most 8 values (`eject-buttons`:
  "Button 1", "Button 2", the board's buttons) and a list of extension
  names show a checkbox per value; unchecking the last one removes the
  key, or writes an empty list while the inherited value is not empty.
- WEB-108: The status line of each ID sub-tab shows the effective device
  as the Status tab would after an apply (type, identity, image), marked
  "after apply" while the working copy differs from the loaded
  configuration.
- WEB-108a: The status LED keys `invert-status-led` and
  `disable-status-led` are one choice of three: normal, inverted, off.
  Choosing one writes the keys whose inherited value differs from the
  choice and removes the others. The choice is marked as set (WEB-107c)
  while either key is set, and "↺" removes both.
- WEB-108b: The status JSON says whether the board has an SCA connector
  (`board.sca`): the firmware takes it from the board model (the
  BlueSCSI v2 Desktop 50-pin board has none), the web simulator from its
  `--sca` option. The SCA LED key (`sca-model-led-enable`) is shown only
  on a board with an SCA connector.
- WEB-110: Quirks:
  - The quirks form a grid: one row per profile of SCF-20, its name in
    the first column, its quirks in aligned columns after it, and a last
    row "other" with the quirks of no profile, so every quirk has its
    checkbox and the grid itself shows the effective set.
  - In `[system]` each quirk is a checkbox. Ticking a profile writes the profile name; unticking one quirk
    of a profile writes `-quirk`. Status-format and sense-format quirks
    are one choice each (SCF-23).
  - In `[defaults]` and each device each quirk is a checkbox that shows
    its effective state. An inherited state is drawn grey; a state set in
    this scope is drawn in normal ink with the accent bar of WEB-107c.
    The tooltip names the level the inherited state comes from and its
    value ("System: on", "Device defaults: off"). Clicking a grey
    checkbox writes the opposite state into this scope (`quirk` or
    `-quirk`); clicking it back to the inherited state removes the entry,
    and an empty array removes the key. Bus quirks (SCF-22) act before a
    device is selected, so only the System sub-tab shows them; a profile
    row whose quirks are all bus quirks is left out of the other scopes.
  - The Quirks heading's tooltip explains the three levels.
  - Each ID sub-tab shows its effective quirk set (SCF-25) in the
    states of its checkboxes.
  - The page writes the shortest `quirks` array that gives the chosen set.
- WEB-111: Passwords (`[wifi] password`, `[web] password`,
  `[web] backup-password` of the board,
  `[wifi] password` of `spork.toml`, `WiFiPassword` of `bluescsi.ini`) are
  write-only: the field says whether one is set, "change" opens a
  password input for a new one, and "clear" removes it. An eye button
  inside each password input shows and hides the typed text. The board
  never sends a stored password: its texts show
  `"********"` in its place, the text view too, and saving a text with
  `"********"` keeps the stored value, and a new password goes to the board as an
  operation that its answers hide as well (BCF-62).
- WEB-112: Unknown tables and keys in the file (SCF-10) are listed in
  their scope with line number and the closest known name, with actions
  to rename to that name or remove; otherwise they are kept.

## 14. Configuration: editing and text view

- WEB-115: Form edits are key-level operations (set a key, remove a key,
  add an empty table, remove a table) that the firmware applies to the
  working copy through
  the format-preserving editor (SCF-41). Lines the operations do not touch
  stay byte for byte. Placement and form:
  - a new key goes after the last key of its table;
  - a new `[device.<id>]` table goes before the first device table with a
    higher ID, else after the last device table, else at the end;
  - removing a key removes the comment lines directly above it (no blank
    line between) and its end-of-line comment;
  - removing the last key of a table without comments removes the table
    header, except a LUN table (`[device.<id>.lun.<n>]`, SCF-70), which
    stays until it is removed as a table;
  - an added table goes where a new table of a key goes; a LUN table goes
    after the tables of its ID with a lower LUN, else after
    `[device.<id>]`; adding a table that exists changes nothing;
  - values are written as strings in quotes, names in lower case, sizes
    and durations as strings with the unit the user chose.
- WEB-115a: Operations sent and not yet answered count as unsaved
  changes of their tab: a reload of a configuration (after a status
  change, WEB-70, or a reconnection) leaves the working copy as it is
  while operations wait, so the field keeps the value the user chose.
- WEB-116: Every read and write of `spork.toml` carries the file's
  revision (CRC-32 of its content); every read and write of the board
  configuration carries its revision, a number the firmware advances on
  every change and save of the board configuration (BCF-2, BCF-6). A write against another revision is
  refused; the page then offers to load the file from the card and apply
  its pending operations again, listing the ones that do not apply to it.
- WEB-117: The tab bar shows the number of unsaved changes on the Board
  and SD card tabs, each its own. Switching tabs keeps them; leaving the
  page with unsaved changes asks first; Discard returns to the stored
  configuration (the file on the card, the board's flash).
- WEB-120: The text view ("Edit as text") is the expert view of each of
  the Board and SD card tabs, opened from a link next to the tab's Save
  button; the forms are the primary configuration UI of both tabs. It shows its working
  copy as text: `spork.toml`, or the board configuration in
  `spork-board.toml` syntax with secrets hidden. Form and text view edit the same working copy:
  switching to text shows the form's edits; switching back parses the
  text and the form shows what parsed, with the messages of WEB-127.
- WEB-121: The text view lists the messages of the working copy with line
  and column; selecting one moves the cursor to its line, and lines with
  messages are marked.

## 15. Configuration: validation

- WEB-125: The page checks each input against the schema as it is typed:
  type, range, length, character set, enumeration names.
- WEB-126: The firmware checks the working copy after each change (at most
  every 400 ms while typing) and before every save. The check reports all
  parser messages (SCF-10, SCF-40) and these conditions across keys:
  conflicting status or sense quirks (SCF-23); bus quirks in a device
  table (SCF-22); an image path, image list entry or image directory that
  is missing on the card; one image file at two IDs; a card image for the
  RAM disk's ID (BCF-33); RAM disk and passthrough on one ID (BCF-46); in
  native mode a `[defaults]` table, `scan` or `dirs` (SCF-62) and a
  device with an image and no `type` (SCF-61); a block size in an image's
  name that is not in use (SCF-61a); a `card-mode` changed in
  the text view, with the IDs whose device changes (SCF-52); a
  RAM disk size above the buffer (BCF-41); board tables in `spork.toml`
  (BCF-30); a block size outside the supported range or one that
  does not divide the image size; in initiator mode, a device at the
  initiator ID; an incomplete static WiFi address (WEB-30). Each message
  has a severity (error: the firmware ignores the value; warning: the
  value is used, with the stated effect), its scope, key and line.
- WEB-127: A message appears next to its field. Every other message
  appears in the list at the top of the tab with its line and a link to
  that line in the text view: messages without a field (syntax errors in
  hand-written text, unknown tables, board settings on the card), and
  messages whose setting the form shows in a combined control (quirks,
  LED) or does not show for this device. The list on a sub-tab holds
  that sub-tab's messages and those of no sub-tab.
- WEB-128: Form and text view save only without errors. Saving from the
  text view checks the whole text first (WEB-126); while errors remain,
  Save stays disabled and the message list says what blocks it. Warnings
  (for example an unknown key with a suggested name) allow saving after a
  confirmation that lists them.
- WEB-128a: Every message is written for the person editing: it names
  the line and column, the table and key, what is wrong in plain words,
  what is expected (type, range, allowed values with the closest one), and
  where it helps a corrected line to copy, e.g. `line 12: [device.3]
  block-size = 520: block size must be 256, 512, 1024, 2048 or 4096 (did
  you mean 512?)`. Syntax errors point at the character and say what was
  expected there (`line 4, column 9: expected "=" after the key name`).
- WEB-129: While the bus is idle, check results appear within 1 s. While
  SCSI commands run, the page shows "checking…" and input stays enabled
  (WEB-3).

## 16. Configuration: saving and applying

- WEB-130: Actions per tab: Save, Save and apply, Discard. The Board tab
  saves to flash (BCF-4) and needs no card. Saving the SD card tab
  writes `spork.new`, removes `spork.toml` and renames `spork.new` to
  `spork.toml`, so a power loss or card removal leaves the old or the new
  content. At (re)initialization a `spork.new` without a `spork.toml` is
  renamed first; a `spork.new` beside a `spork.toml` is removed.
- WEB-131: Each key has an apply class in the schema:
  - applies on apply: images, device type, identity, quirks, block size,
    delays, parity, unit attention, logging, LED, `[ramdisk]`,
    `[passthrough]` and the other keys read when targets are set up;
  - applies at the next negotiation: `max-sync-speed`, `max-bus-width`;
    the host renegotiates after its next bus reset;
  - needs a restart: `speed-grade`, `phy-mode`, `init-pre-delay`,
    `init-post-delay`, `[timing]`, `[initiator]`, the USB mass-storage
    keys (PLT-103), `[web]`, `[wifi]`, `[board] reset-sensing`.
  Before saving the page lists the changed keys grouped by class; after
  saving it says per class what happened: "applied", "takes effect when
  the host negotiates again, usually after its next bus reset", "restart
  needed" with a Restart button. Until the device restarts, the tab's
  save status keeps "Restart to apply" with the Restart button for the
  saved changes that need one.
- WEB-132: Apply runs while the bus is free: the board answers the
  request, then restarts to load the configuration (PLT-057b); the answer
  carries the header `X-Spork-Restarting: 1`, and the page shows
  `restarting…` and reconnects by itself, as after WEB-134. Every target
  comes back as after a power-on, with the transfer agreements kept
  (TGT-42a). The same holds for every other request that changes what
  the board loads from the card (PLT-057b). The answer's connection is
  closed, and the board restarts once the client has acknowledged the
  answer, at most 3 s after it; a fixed 0.3 s lost answers over WiFi at
  times, and the client waited for its timeout.
- WEB-133: For changes to device type, identity, capacity or block size the
  page notes: "The host reads this at start-up; it may need a rescan or a
  reboot to see the change."
- WEB-134: `POST /api/restart` restarts the device once the bus is free.
  The page shows `restarting…` and reconnects by itself (WEB-62); on the
  USB link the computer sees the device enumerate again.
- WEB-134a: `GET /api/status` names the link the request came over
  (`"via"`: `"usb"` or `"wifi"`). Over WiFi, a save that leaves the board
  without the web interface over WiFi after a restart (`[web] password`
  or `[wifi] ssid` removed) asks for confirmation first; the question
  says that the page then answers only over the USB link and names its
  address (`http://<usb-address>/`).

## 17. Configuration: source files

- WEB-140: With only `bluescsi.ini` on the card, the form shows the
  configuration converted in RAM (SCF-2), read-only, under the note "This
  configuration comes from bluescsi.ini. Convert it to a card
  configuration to edit it." The Convert action writes `spork.toml` by SCF-4; the form then
  becomes editable and the active source is `spork.toml`. The effective
  settings are unchanged (SCF-31), so nothing is reloaded. Fields show the
  `bluescsi.ini` line they came from; the text view shows `bluescsi.ini`
  read-only.
- WEB-141: With both files on the card, the tab notes "bluescsi.ini is on
  the card and is ignored" (SCF-2) with an action that shows it.
- WEB-142: With neither file, the form shows the built-in defaults; the
  first save creates `spork.toml` beginning with a comment naming the file
  and the firmware version that wrote it.
- WEB-143: The application never writes or removes `bluescsi.ini` (SCF-3).
- WEB-144: The System sub-tab begins with the group "Card mode": the mode
  and one sentence on its meaning, "File names assign images to SCSI IDs,
  as on bluescsi.ini cards; the card configuration adds settings, and the
  host quirks of those cards apply." (compatible) or "The card
  configuration assigns every device; file names carry no meaning, and
  the target follows the standards with the quirks chosen here."
  (native), and the action "Convert to native mode…" or "Convert to
  compatible mode…". With `bluescsi.ini` alone on the card, the
  conversion to native mode is offered beside the Convert action of
  WEB-140 (SCF-80). The form shows `card-mode` as no field of its own.
- WEB-145: The conversion dialog shows the plan of SCF-81 before
  anything changes: the renames (old and new name, with the ID), each
  ID's device after the conversion, the warnings and the conflicts, each
  conflict with what to change on the card. With unsaved changes on the
  SD card tab it first offers to save or discard them (SCF-80).
  The firmware serves the plan from `spork-convert.new` in pages that
  fit the mailbox (WEB-56): the renames, devices, notes and quirks in
  order, each page naming where the next starts; the page asks for the
  pages after the first with the plan's fingerprint and merges them.
  - To native mode, the dialog says: "Firmware that reads bluescsi.ini
    does not find the renamed images by their names. bluescsi.ini stays
    on the card unchanged." when that file is on the card, and lists the
    quirks it writes into the card configuration (SCF-82).
  - To compatible mode, the dialog lists per ID what stays in the card
    configuration because file names cannot express it, the files that
    get a leading `_` with their keep switches, and the quirks that apply
    again with the switch of SCF-88.

  The plan is computed in the board's start-up (SCF-81): the dialog
  asks for it with `POST /api/convert/plan`, whose answer restarts the
  board, and reads its pages with `GET /api/convert/plan` once the board
  is back. A changed keep switch asks for a new plan the same way.
  "Convert" runs it (`POST /api/convert/run` with the fingerprint),
  which restarts the board again; the dialog says that the board
  restarts to convert the card, offers no cancel, and ends with the
  outcome from the status (WEB-70): "Converted to native mode: 7 files
  renamed", or the failed rename, its reason and that the renames were
  undone (SCF-87). The page then reloads the configuration and the
  images.
- WEB-146: While a conversion journal stays on the card after a failed
  undo (SCF-87), the SD card tab begins with a note naming the failed
  rename and its reason and the action "Try again", which restarts the
  board: its start-up runs the completion of SCF-86 again (PLT-057b).
  File operations and conversions wait until the journal is gone.

## 18. Board configuration

- WEB-150: RAM disk section, on the SD card tab at the RAM disk's ID:
  an on/off switch, the SCSI ID (a list of
  0 to N−1 that marks IDs the card configuration or a file name uses and
  the passthrough ID; with no ID set it shows the lowest unmarked ID, so
  the list never shows an empty entry),
  size with unit (default and maximum the board's buffer, BCF-41), type
  (fixed, removable) and block size. It writes `[ramdisk]` (BCF-21). The
  Status tab shows it as the medium "RAM disk, contents lost at power-off"
  (WEB-82). The section works without a card. An unused ID offers "Put
  the RAM disk here", which sets `[ramdisk] id`. On the RP2040 with WiFi
  enabled the switch is disabled and the section shows the message of
  BCF-49, since the page itself is served over WiFi.
- WEB-151: Each board key shows its effective value and source (BCF-34).
  `GET /api/board` lists every board key with its value in TOML syntax
  (secrets as `[set]`), its source and, for a card source, the line.
  A board default that the card overrides (BCF-31) shows two lines in its
  row, the same for every kind of control (checkbox, select, text, the
  LED choice):
  - the value in effect, "<the card's value> · set by the card
    configuration while this card is inserted", with the card's line as
    its tooltip and a link "show" to the setting on the SD card tab
    (`#card/system/<table.key>`, which scrolls to the field and marks it);
  - "Board value, for cards that don't set it:" with the board's own
    control.
  The page reads the card's value from the card configuration's text;
  without it the first line names no value. A card WiFi setting in use
  (BCF-32) reads "<value> · in use from the card configuration while the
  board's flash memory holds no network", over "Board value, used by
  every card once set:", and the WiFi section offers "Store in the
  board's flash memory", which runs `:wifi-from-card`.
  Passwords show no value.
- WEB-152: Import, export and reset: "Download" of the board
  configuration as `spork-board.toml` (without passwords); "Import" of a
  `spork-board.toml` the browser uploads: the board checks it by BCF-64
  and the page shows the report of BCF-65 (each key applied, each entry
  rejected with its message), and the import applies and is saved
  after a confirmation, the report and its buttons staying while the
  tab is drawn anew; and "Reset to factory defaults" (BCF-70, BCF-71)
  after a confirmation that names what is lost: the old configuration
  goes to `spork-board.old` on a writable card, the board restarts and
  the page reconnects by itself (WEB-62). Export to and import from the
  card stay on the console (BCF-82).
- WEB-153: SD card passthrough section of the Board tab: the switch `[passthrough]
  enabled`, the ID (the effective ID when unset, the RAM disk's ID
  marked) and read-only. Turning it on asks for confirmation:
  "A card without image files will be presented to the host as one disk.
  The host can then overwrite everything on the card." Above the fields
  the section says what passthrough does: the whole SD card is offered to
  the host as one SCSI hard disk while the card in the slot has no image
  files (CFG-110). Below them it states the current situation: "In effect
  now: the whole card, <size>, appears as a hard disk at ID <n>", or "Not
  in effect now:" with the reason (passthrough is off, no SD card, the
  inserted card has image files).
- WEB-153a: While passthrough is in effect (a target's medium is the
  whole card), the SD card tab begins with the passthrough view above
  its sub-tab content, also when the card has no file system the board
  can read: "The whole card, <size>, appears as a hard disk at ID <n>",
  a warning that the host can write to the card and anything on it may
  be overwritten (with read-only passthrough: that the host can read the
  whole card), and how to change it: put image files on the card, or
  turn passthrough off, with a link to the Board's passthrough setting.
  In direct mode (DSK-41) the view says that the DIRECT jumper is on, that
  the card's configuration and image files and the mode settings are
  ignored, and that the way out is to move the jumper to OFF and restart.
  The passthrough section (WEB-153) then shows `enabled` read-only with
  the same reason.
- WEB-154: WiFi section of the Board tab: the link's live state (off and
  why, waiting for a network, joining, joined with its address and the
  URLs `http://<address>/` and `http://<host>.local/`, or the last
  failure in plain words), "Find networks", and the WiFi keys. On a
  module with WiFi whose buffer the RAM disk holds (BCF-48), the section
  says so and offers to switch the board to WiFi: it removes `[ramdisk]
  id`, saves and restarts.
- WEB-155: "Find networks" scans with the WiFi chip and lists the
  networks by signal strength: name, signal bars, the security (open,
  WEP, WPA, WPA2, WPA2/WPA3, WPA3 or enterprise, from the key management
  the network announces), and channel, the configured network marked. "Other network…" takes a typed
  name for a network that hides it. The scan runs on a module with WiFi
  whose buffer is free; it powers the chip when no network is set yet.
  Every scan, this one and the start-up scan of WEB-155a, is passive:
  the chip listens for beacons on each channel. On the CYW43439 of the
  Pico W and the Pico 2 W an active scan ends after about 1 ms with
  status 0 and no results.
- WEB-155a: On an RP2040 module with WiFi whose region goes to the USB
  network link (no `[wifi] ssid`, WEB-25), core 1 starts the WiFi chip
  at boot in that region before the USB link takes it, scans once,
  keeps the result and powers the chip down. The result keeps name,
  signal, security and channel of as many networks as fit in 1 KiB,
  each network once with its strongest signal, strongest first; names
  that hide themselves are left out. The scan ends after 3 s at the
  latest and keeps what it found by then; a chip that does not start
  leaves no result. Core 0 never waits for it: the targets answer
  selections as early as without the scan (PLT-162), and the USB
  network link and the web interface over it come up once the scan
  has ended. `GET /api/wifi/scan` answers with this result and
  `"boot":true` without powering the chip; the WiFi section lists it
  as WEB-155 does, with the note "Found at start-up · restart the
  board to look again" and "Other network…". Without a result it
  offers "Other network…" alone. The Connection text says: "WiFi is
  off: no network set. This board runs either WiFi or the USB link;
  WiFi takes over after a restart once a network is set."
- WEB-156: Selecting a network asks for its password in a masked field
  with an eye button (WEB-111), the security setting (`[wifi] security`) preset
  from the scanned security: WPA3 or WPA3/WPA2 as announced, otherwise
  WPA2 for a protected network. "Connect" saves `[wifi] ssid`,
  `password` and `security` (BCF-21), and the board joins the new
  network at once, starting the WiFi chip when it waits (WEB-39); only
  a board whose RAM disk holds the WiFi buffer restarts with WiFi on,
  and the page reconnects over USB by itself (WEB-62). The section then shows
  the outcome: joined with address and URLs, or the reason in plain
  words (wrong password or security setting, network not found, no
  address from DHCP within 30 s), with the settings kept for correction.
- WEB-157: Without a `[web] password` the connect dialog asks for one
  too, with the explanation "Over WiFi the web interface asks for this
  password; any user name works. Over USB it needs none." It is saved
  with the network and applies at once: the web server on WiFi answers
  from then on (WEB-32), and a changed web password replaces the old
  one at once.
- WEB-158: The board's time zone is the field "Time zone" in the group
  "Time and log" of the Board settings sub-tab (WEB-103): a text field
  for the POSIX TZ string of `[time] timezone` (PLT-197), with the
  default `UTC0` as its placeholder while the key is unset and the help
  "POSIX TZ string for log lines, file times and the status page, like
  CET-1CEST,M3.5.0,M10.5.0/3". A refused value is marked at the field
  (PLT-197a, WEB-127). Saved, it applies at once (BCF-55): the status
  page's time (PLT-199) shows the new zone's offset with its next
  refresh.
- WEB-158a: The browser's own time zone is offered as a suggestion, never
  set by itself. The page takes the browser's IANA zone name
  (`Intl.DateTimeFormat().resolvedOptions().timeZone`) and finds its
  POSIX TZ string from the browser's UTC offsets over the current year
  and the seven after it: no change in any of them gives a fixed zone;
  two changes in each year between the same two offsets give the
  daylight saving time rule. Each change becomes the first `Mm.w.d`
  rule that hits it in all eight years, the week 5 tried first when
  the day is in the last seven days of its month: on the day of the
  change with its local time, else on the day after with the time
  less 24 h (`M3.5.0/-1`), else on the day before with the time plus
  24 h (`M3.4.4/26`); 02:00 is left out. The names are the browser's
  abbreviations (`CET`, `EST`), else the offset in `<…>` (`<+04>`).
  When a string of at most 64 bytes results and it differs from the
  board's effective value, the field is followed by "This computer's
  time zone is Europe/Berlin: CET-1CEST,M3.5.0,M10.5.0/3" and a "Use
  it" button that sets the field, a change saved like any other. When
  no string results (other changes, as Morocco's), the note says that
  the computer's zone cannot be written as a POSIX TZ string and is
  entered by hand.

## 19. Images

- WEB-160: `GET /api/images` lists the image candidates: files in the card
  root, the scan directories (`[system] dirs`) and configured image
  directories, with path, size, read-only attribute, in compatible mode
  the device type, ID and block size their names imply (CFG-060 to
  CFG-081), and the IDs and LUNs that use each one now (WEB-165). Configuration, log and `.ori` files, hidden and
  system files are left out. Listing runs on core 0 in pieces between
  SCSI commands and is paged at 128 entries per response.
- WEB-161: The image picker of an ID sub-tab ("Pick a directory…" for
  an image directory) lists the files that fit the
  device type (in compatible mode by the name's prefix, in native mode by
  the extensions the schema lists per device type), with a "show all"
  switch, their size, and a mark on files
  another ID uses. Picking a file writes `image`, picking a directory
  `image-dir`.
  It shows the card's free space: the FAT32 FSInfo count where it is
  valid, else a count of the FAT or the exFAT allocation bitmap that
  runs between SCSI commands in pieces of at most 5 ms and shows
  "counting…" until it is done; it is kept for later picks, lowered by
  each blank image and counted again after a card change or a save.
- WEB-162: In compatible mode an ID sub-tab notes when a file name on the card assigns an
  image to its ID by discovery ("HD3_512.hda is used for ID 3 by its
  name") and when a picked file's name implies another ID, type or block
  size.
- WEB-163: Create blank image, one dialog used by the picker and by the
  Images sub-tab (WEB-164): file name and size with unit. From the
  picker the name is preset from the sub-tab's type, ID and block size
  (compatible mode: the name rule of SCF-88; native mode:
  `scsi<id>-<type>.img`, SCF-83) and the file goes to the folder the
  picker shows; from the Images sub-tab the name starts empty and the
  file goes to the folder shown. In compatible mode what a typed name
  implies is shown beside it (WEB-162). The firmware creates the file by CFG-100 and CFG-101 rules (zero
  filled, contiguous where possible, refused when the file exists, the
  name has 5 characters or fewer, or the card lacks the space), writing
  between SCSI commands in pieces of at most 5 ms of card time (WEB-3).
  Progress reaches the page through WEB-70; Cancel stops the creation and
  removes the partial file. The new file is offered for the sub-tab's ID.

### 19.1 Images sub-tab

- WEB-164: The SD card tab's sub-tab "Images" browses the card's folders
  from the SD root. It shows the folder's path as a breadcrumb, then its
  folders and files, each group in the name order of CFG-091, with
  name, size and the read-only attribute, and the mapping of WEB-165.
  Hidden and system entries show with the switch "Show hidden files".
  Above the list it shows the card's size and free space, counted as
  WEB-161 says and updated after each upload, deletion and blank image.
  A listing while the free space is unknown starts the count; the page
  asks for the state each second until the count is done and then shows
  it.
  The folder is part of the URL fragment (`#card/images/<path>`). The
  listing comes in pages of 128 entries (WEB-160), which the page loads
  until the folder is complete. Actions: upload (WEB-170), download,
  rename, delete and new folder (WEB-171), create blank image (WEB-163)
  and assign (WEB-166).
- WEB-165: The mapping column names each ID and LUN that uses a file or
  folder, with its role: "ID 3 · image", "ID 4 · list, 2 of 3", "ID 5 ·
  image directory", "ID 1 · by its name" (compatible mode), "ID 3 LUN 1 ·
  not served" (SCF-71); "open" marks the image a target has open now.
  Uses that the working copy adds or removes against the saved
  configuration are marked: an added use shows with "after save", a
  removed one struck through with "removed on save"; a use whose role
  changes (a list position) shows its new role with "after save". In
  compatible mode a file whose name implies an assignment that discovery
  skipped says why ("name gives ID 6; ID 6 is taken by HD6.img",
  CFG-063).
- WEB-165a: "Use at ID…" and "Rename for ID…" are absent for files that
  hold text, firmware, an archive or an overlay, by their extension. In
  initiator mode the mapping column is headed "Set up for" and greyed, and
  a line above the list says that the board serves no images and the IDs
  apply once initiator mode is off.
- WEB-166: Assign. In native mode a file or folder has the action "Use
  at ID…": an ID and a LUN, then for a file "as the image" or "added to
  the list", for a folder "as image directory", or "as the image" for a
  cue folder or a folder tape. The device type is preset for an ID
  without one from the schema's extensions per type (WEB-161), else
  fixed disk. The action edits the working copy (WEB-101), which Save
  writes. In compatible mode the action is "Rename for ID…", which
  renames the file by the name rule of SCF-88 as WEB-171 does, with what
  the new name implies shown (WEB-162). The ID sub-tab assigns through
  the picker (WEB-161, WEB-104a, WEB-104b). In native mode a `.rom` file
  has the action "Program into ROM drive", which shows the file's size,
  the drive's current content and capacity, and programs it after
  confirmation (SCF-63, CFG-077); a file larger than the capacity is
  refused with both sizes. The request answers once the programming has
  started; the Status tab shows its progress (WEB-80) and the log its
  lines (PLT-122).
- WEB-167: Transfers and file operations run on core 0 between SCSI
  commands: the data moves through the mailbox (WEB-56) in pieces of at
  most 5 ms of card time (WEB-163), each piece while the bus is free and
  within the bound of PLT-161, so SCSI commands come first (WEB-3). One
  transfer runs at a time on the RP2040, two on the RP2350; the page
  queues further files and shows per file the progress, the rate and the
  remaining time. File operations are refused, with the reason, while
  the card is write-protected, a RAW mapping is presented (CFG-111), the
  board is in card-reader mode (WEB-21) or a conversion journal is on the
  card (SCF-86).
- WEB-168: A file a target has open (its current image, the files of its
  current cue folder or folder tape) is neither deleted nor replaced. The
  message names the ID and how to free the file: choose another image
  for that ID and apply, or move its list or directory to the next
  image. The same holds for a folder that contains such a file. Renaming
  it is allowed (WEB-171).
- WEB-169: The card configuration files (`spork.toml`, `spork.new`,
  `bluescsi.ini`, `bluescsi_timings.ini`), the conversion's files
  (`spork-convert.toml`, `spork-convert.new`, `spork-convert.cfg`,
  `spork-convert.req`) and `log.txt` can be
  downloaded and are neither renamed, replaced nor deleted from the
  Images sub-tab (SCF-3).
- WEB-170: Upload of files chosen or dropped into the folder shown:
  - Before the upload starts, the firmware checks the name by the file
    system's rules, the free space, and the size limit of the file system
    (4 GiB − 1 byte on FAT32); a name that exists asks to replace it,
    which WEB-168 and WEB-169 can refuse.
  - The page sends the file in requests of up to 1 MiB,
    `POST /api/files/upload?path=…&offset=…&size=…[&replace=1]` with
    the bytes from `offset` as the body. The first request of an upload
    carries one piece (below), so a name that exists or a file that does
    not fit is answered before the rest of the file is sent.
  - The firmware moves a request's body through the mailbox in pieces,
    a whole number of sectors each. The mailbox holds the request's query
    (at most 512 bytes) and two pieces behind it (WEB-56): pieces are
    3.5 KiB on the RP2040 and 7.5 KiB on the RP2350. Core 1 reads a piece
    from the connection into one half and hands it to core 0, which
    writes it to the card between SCSI commands (WEB-167), and meanwhile
    reads the next piece into the other half, so the connection is
    drained while the card is written. One piece is with core 0 at a
    time; core 1 waits for it only when the next piece is complete
    before core 0 is done. Core 1 holds the mailbox for at most 64 pieces
    in a row and then lets other requests use it. Core 0 keeps the `.part` file open from piece to
    piece and from request to request of one upload, until the upload
    ends, is cancelled, another file operation runs or the card changes,
    and completes the card's write at the end of each request.
  - The answer comes after the request's last piece:
    `{"received":N,"size":S,"done":…}`. A request whose `offset` is not
    the received length is answered with the received length and writes
    nothing; it and a request that fails are answered after the rest of
    the body has been read, so the browser receives the answer. A
    request cut short keeps the pieces written before the cut; the page
    resumes from the received length. The answer keeps the connection
    open for the next request (WEB-16).
  - An upload's rate is bounded by the TCP receive window over the
    round-trip time, so each WiFi HTTP worker has an 11 KiB receive
    window, as large as the region of BCF-48 allows with 1 KiB kept
    free, and the WiFi chip runs without power saving. The WiFi driver
    queues three frames to send: the board sends acknowledgements and
    answers of at most 1 KiB per connection. When the WiFi
    driver's receive queue is full, the driver leaves further frames in
    the chip until the network stack has taken one, so a window's worth
    of frames arriving back to back is received without loss. The WiFi
    status counts the frames left in the chip (`rx_held`) and the frames
    dropped (`rx_dropped`, only while the chip gives no transmit credit).
  - A piece the card fails to take is written once more after the
    card's write is closed and the `.part` file is mapped again; when it
    fails again the request fails with `writing the SD card failed`. The
    log names the failed step of each failed card write: the start
    command's status, the block's transfer, the CRC status token or its
    absence, or the card staying busy, and whether the write continued
    an open one (PLT-059).
  - While an upload request is sending, the page sends no heartbeat (its
    progress counts as an answer, WEB-62) and, on the RP2040, does not
    poll the Status tab (WEB-76), so the upload's connection and the
    event request keep the two workers (WEB-16, WEB-73).
  - The log has a line per finished upload, `Uploaded <path>, <n> bytes
    in <ms> ms, <rate> KiB/s`, timed from its first piece to its last,
    and at debug level a line per request with its bytes, time, rate
    and the timing of its pieces. The status (`GET /api/status`) has the
    figures of the last upload request under `upload`: `bytes`, `ms`,
    `pieces`; the time from handing a piece to core 0 until core 0 starts
    it (`pickup_us_avg`, `pickup_us_max`); core 0's time writing a piece
    to the card (`write_us_avg`, `write_us_max`); and the time core 1
    waited for a free half (`wait_ms`).
  - The file is written as `<name>.part`, reserved at its full size,
    contiguous where possible (CFG-101), and renamed to `<name>` when it
    is complete; a replaced file goes in that rename.
  - The firmware keeps the received length of each unfinished upload
    until a restart or a card change; after a lost connection or a page
    reload the page resumes the upload from there. After a restart or a
    card change a `<name>.part` shows as "incomplete upload" with
    "Delete" and "Upload again", which starts from the beginning. Cancel
    removes the `.part` file.
- WEB-171: Download, rename, delete and folders:
  - Download sends the file with its length and answers range requests,
    so a browser resumes an interrupted download. A file a target has
    open for writing is read as it is at each moment; the page says that
    the copy may be inconsistent while the host writes and asks before
    it starts.
  - Rename changes a name within its folder, checked as an upload's
    name. A file or folder the card configuration names is renamed
    together with its references in `spork.toml`, in one journaled run
    with one rename (SCF-85 to SCF-87); the SD card tab must have no
    unsaved changes. A target with the file open keeps it (SCF-85). In
    compatible mode the dialog shows what the new name implies
    (WEB-162), and when an assignment changes the board restarts to load
    the configuration (WEB-132, PLT-057b; not in initiator mode,
    INI-008).
  - Delete asks first, naming the file, its uses and, for a folder, the
    count and size of the files in it, and runs in steps. A folder goes
    with everything in it, its folders at any depth: the firmware removes
    one entry per step, holding only the path of the folder it works in,
    and each request removes entries for 5 ms of card time (WEB-167),
    and at least one entry; the page repeats the request until the firmware reports
    the folder gone.
  - References in `spork.toml` to a deleted file, or to anything in a
    deleted folder, that no target has open (a list entry other than the
    current one, an image a target does not serve) are removed in the
    same run, and the SD card tab must have no unsaved changes: `image`
    and `image-dir` lose their key, `images` the entry, and a list left
    empty its key, in `[device.<id>]` and the LUN tables. The new
    configuration is installed through a journal of no renames (SCF-85
    steps 1, 2, 4 and 5) before the first entry is removed, so a power
    loss in between leaves the files on the card and a configuration that
    no longer names them. When the configuration changes, the board
    restarts to load it (WEB-132, PLT-057b).
  - "New folder" makes a folder in the folder shown, its name checked as
    an upload's name.
  - Rename and delete of an image take its overlay (DSK-101) along;
    delete names the overlay and asks for both.
- WEB-174: Copy: an image or other file is copied into a folder under a
  new name, checked as an upload's name, after a check of the free space.
  The copy runs on the card in pieces while the bus is free, like an
  upload, with progress and cancel; a cancelled copy leaves no file
  behind (a partial copy is named `<name>.part` until it is complete,
  as WEB-170). A file a target has open for writing is copied as it is
  at each moment, with the warning of a download. An image with an
  overlay offers "with its changes" (DSK-109) or "image only".
- WEB-171f: Each entry of the list has a checkbox, and a bar above the list
  has the actions as buttons for the entries chosen, with their count and
  size; it stays in view while the list scrolls. Download, Rename, Delete
  and the assignment of WEB-166 always show, off when they do not apply,
  with the reason as the tooltip. Actions few entries have (upload again,
  the ROM drive, overlays) show when the one entry chosen has them. "All"
  chooses every entry. Delete takes several entries: it asks once, naming
  up to 12 of them with their uses, the number of files and their size,
  and the files of the board (`log.txt`, the card configuration) that
  stay. It deletes one after the other, those with uses last, waits when
  a deletion restarts the board, goes on after one that is refused, and
  names at the end what stayed and why.
- WEB-175: Overlays: an image with an overlay file shows "Overlay
  active" and the number of blocks it holds, and offers "Discard
  overlay" (DSK-110), "Consolidate into the image" (DSK-107, not for a
  dynamic VHD) and "Consolidate into a new file…" (DSK-109). Discard and
  consolidate into the image ask first and say that the ID goes offline
  for the duration (DSK-111). The ID page has the `overlay` switch
  (DSK-100).
- WEB-182: Backup: the ID page has the `backup` switch (BAK-2) for the
  device types of BAK-1 on an RP2350, and the status page shows the
  backup state of BAK-54.

## 20. Firmware update

- WEB-172: The Board tab has the sub-tab "Firmware": the version running
  (PLT-001a), the chip, and the releases of the update feed (PLT-119)
  for this chip that are newer than the running one, newest first, each
  with its version, date, a "prerelease" pill for a prerelease, and its
  notes: the summary, then each group's title with its notes, `code`
  spans set as code; a release without groups shows its flat list of
  notes (PLT-119). The notes of every newer release show, so the list
  says what an update brings. "Install <version>" stands at the newest. "Show other
  versions" lists the remaining releases, older ones included, each with
  its own "Install" (a reinstall or a downgrade). A development build
  (PLT-001a) lists every release with the line "This is a development
  build; any release replaces it."
- WEB-172a: The page reads the feed from the browser, directly from the
  feed's URL (`[web] update-feed`, BCF-21); the board makes no
  connection to the internet. It reads it when the Firmware sub-tab
  opens and once per page load for WEB-172b, while `[web] update-check`
  is `true` (WEB-172i). Without an answer the sub-tab says "The update
  server is not reachable from this computer"; an error answer gives
  "The update server has no list of releases (HTTP n)", an answer that
  is not JSON "The update server's list of releases is not readable".
  Each offers WEB-172e. Rationale: an HTTPS
  connection from the board needs TLS buffers the RP2040 does not have
  next to WiFi and the SCSI buffers; the computer showing the page
  reaches the internet in most setups.
- WEB-172b: With a newer release in the feed, the status page's
  Firmware group shows "<version> available" next to the running version
  (WEB-86), linked to the Firmware sub-tab.
- WEB-172c: "Install" asks in the requester (WEB-63e), with Cancel as
  the default button: "Install firmware <version>? The board stops
  answering on the SCSI bus while it installs and restarts; stop the
  host's work with its disks first. Do not switch the power off while
  the status LED flashes fast." with the action "Install". On a module
  with WiFi the status LED belongs to the WiFi chip, which is off while
  the installer runs; there the last sentence reads "Do not switch the
  power off until this page reports the board back." (OQ-PLT-22)
- WEB-172d: The installation shows its steps in one line with the
  progress of each, as the upload does (WEB-170): downloading from the
  update server, sending to the board, checking, installing, waiting for
  the board, then "Firmware <version> installed" once the board answers
  with the new version (WEB-62), or the step that failed and why. The
  download and the sending run while the board serves the bus; the
  board is off the bus from "installing" until it restarts. Leaving the
  page before "installing" cancels the update and removes the partial
  file. Cancel during the download or the sending ends the upload on
  the board: the page asks `GET /api/firmware/check` afterwards and
  cancels again while a piece that was under way when the page gave up
  on it has started the upload anew.
- WEB-172e: "Install from a file…" takes a release's `.uf2` or `.bin`
  file from the computer. The page converts a `.uf2` into the image
  (its blocks for this chip's UF2 family, up to the length the
  identification record names and the signature block after it,
  PLT-114a, PLT-114b; a file for another chip is refused with "This
  file is for the <chip>"), sends it, and after the
  check (WEB-172f) asks WEB-172c with the version the image's record
  names (PLT-114a). Reinstalling the running version is allowed here.
  An image without a valid release signature (PLT-114b) is refused with
  "This image is not signed as a scsi-spork release" unless
  `[web] allow-unsigned-firmware` is on (BCF-21); then the requester
  adds "This image is not a signed release." to its question.
- WEB-172f: The API: `POST /api/firmware/upload?offset=&size=&sha256=`
  takes the image in pieces of the upload's size (WEB-56) into
  `spork-update.bin` in the SD root, allocated contiguous where the
  card allows; the SHA-256 is the feed's, absent for a file from the
  computer. `GET /api/firmware/check` answers the record's version,
  chip and size, and the problems of PLT-114. `POST
  /api/firmware/install` starts PLT-115 and answers before the board
  stops. `POST /api/firmware/cancel` removes the file. Each needs the
  password on the WiFi link (WEB-32), as every request does.
- WEB-172g: The update needs an SD card with room for the image; without
  one the Firmware sub-tab says so and keeps the list.
- WEB-172i: The version check is opt-in, and the page asks before
  anything else: `[web] update-check` is unset on a new board and after a
  reset to factory defaults, and while it is unset the page reads no
  feed and opens, on its first load on any computer, a requester that
  covers the page and has no Cancel and no close (Escape does nothing):
  "Check for new firmware versions? The page then asks the update
  server (<host of the feed URL>) for the list of releases each time it
  is opened. The request tells the server this board's firmware
  version, chip and family and a random board number, not the address
  of this computer; the server keeps them without a deletion date to
  count the boards and the versions in use." with the link "Privacy statement"
  (the feed host's `/datenschutz.html`, in a new window) and the
  buttons "Check for updates" and "Don't check". The answer sets the key
  to `true` or `false`; the page then works as usual and does not ask
  again. The Firmware sub-tab keeps the switch "Check for new versions"
  with the same text and link, and shows the board number while the
  check is on, so its owner can name it for a request under the privacy
  statement. With `false` the sub-tab shows the running version and
  WEB-172e alone.
- WEB-172j: The feed request carries the query
  `?v=<version>&chip=<chip>&board=<board family>&id=<update id>`:
  the running version (PLT-001a), the chip, the board family (PLT-001)
  and `[web] update-id`, and nothing else; no serial number, MAC
  address, host name, network address or configuration. The update
  server keeps no client addresses or headers in its log, and keeps
  its log lines without a deletion date; its privacy statement says so.
  Turning the check on creates the update id, 16 random hex digits from
  the chip's ring oscillator (on both chips; the id only needs to differ between
  boards, not to resist guessing);
  turning it off removes it, so a later opt-in counts as a new board.
  Rationale: the project counts the boards in use and the versions they
  run from the update server's log (OQ-PLT-19); the id counts a board
  once however many computers open its page.
- WEB-172k: A board whose firmware cannot install from the web
  interface (none at present: the RP2040 and the RP2350 both install,
  PLT-115) reports so in its status (`update.install`). Its Firmware sub-tab lists the releases
  with their notes as WEB-172 does, each with a link to its release
  page (`page` in the feed, PLT-119) instead of "Install", says
  "This board installs firmware over USB: download the release's .uf2
  for the RP2350 from its release page, hold BOOTSEL while plugging the
  Pico in and copy the file onto the drive that appears.", and has no
  "Install from a file…". The status page's "available" link (WEB-172b)
  stays. The firmware refuses `POST /api/firmware/install` there.
- WEB-172h: While an installation runs, the other tabs show the notice
  "Installing firmware <version>; the board restarts" and send no
  requests that change the card or the configuration.

## 21. Initiator mode

- WEB-176: In initiator mode the page shows an Imaging view in place of
  the device configuration:
  - one line per ID: vendor and product, device type, capacity (sectors ×
    sector size) and state: ready, stopped, starting, no medium, not
    ready (INI-005) or copying; for an ID without a device to image, why;
  - the card's free space.
  The copy has a modal dialog over the page: the source ID, the
  destination file name, data copied of total, speed, elapsed and
  remaining time, a progress bar, and at the end how it ended with the
  count of unreadable sectors. Each figure has a labeled column of its
  own with fixed decimals, so the layout stays the same while the values
  change, from the preparation of the drive to the end. It opens when a copy starts or the page
  loads during one, and when a copy started by hand ends. "Hide" and
  Escape close it while the copy goes on, so the page stays usable; "Show
  copy…" in the device's line opens it again. The view and the dialog
  update once per second.
- WEB-177: With no job running, each device has an "Image…" action, except
  one without a medium. It opens the dialog with a file name field,
  prefilled with the INI-040 name (and the next free name of INI-042 when
  that one exists), the output format (raw or VHD, INI-075), and a start
  button. The page refuses a name that is invalid on the card's file
  system or exists on the card, and an image that does not fit the free
  space (INI-043). For a device that is not ready the dialog says that the
  board starts a stopped drive. From the start until the first sectors
  arrive the dialog says that the device is being made ready.
- WEB-177a: With no job running, each device has a "Stop" button when it
  is ready or starting and a "Start" button when it is stopped or not
  ready; for a tape they are "Unload" and "Load". The firmware sends START
  STOP UNIT with Immed = 1 and LoEj = 0. A device without a medium has
  neither, except a tape, which has "Load". Until the state changes the
  button is off and reads "Starting…" or "Stopping…"; after 20 s without a
  change the page says so.
- WEB-178: While a job runs, the dialog offers "Stop…" (INI-006), which
  asks with the buttons "Continue" and "Stop copy" and the checkbox "Keep
  the partial image", off at first: without it the image is deleted. The
  copy goes on until the answer. The page offers no
  configuration: the device, settings and board forms, image creation,
  conversion and firmware update are absent until the job ends. Downloads
  of files other than the image being written stay available.
- WEB-179: The board form has the setting `[initiator] auto-image`
  (BCF-21) as a choice of "by card mode" (unset), "on" and "off", shown
  when initiator mode is set. With automatic imaging (INI-005) the Imaging view
  shows the automatic loop's state and the "Image" actions are absent
  while the loop images.

## 22. Help

- WEB-180: The Log tab has the button "Get help…", which hands a report to
  the support service at `[web] help-url` (BCF-21); with an empty or
  invalid URL the button is absent. It asks first (WEB-63e), naming the
  service's host, what the report holds, that the service needs an
  account in the VzEkC forum, which members and non-members of the club
  can have, and that an AI model of Anthropic analyses the report after
  the user agrees on the service. The service opens in a new window.
- WEB-181: The report goes from this page to the service's window inside
  the browser; the board makes no connection to the internet. When the
  service's window sends `{type: "spork-help-ready"}`, the page answers
  that window and origin, and no other, with
  `{type: "spork-report", report}`. The report's members are texts, empty
  where the board has none: `board`, `module`, `firmware`, `log`
  (`log.txt`, or the RAM log without a card), `lastlog`
  (`lastlog.txt`), `config` (the card's configuration) and `settings`
  (the board configuration). Configurations have no passwords (WEB-111).
  Of a log beyond 800 KiB the report has the first 64 KiB, a line that
  names the bytes left out, and the end.

## 23. Later

These are planned after the configuration UI and are not part of it:

- WEB-171a: A download keeps its file open from piece to piece: the next
  piece of the same path is read without mounting the volume and looking
  the path up again. Each download request opens the file afresh, so it
  holds the file as it is when the request comes (a growing `log.txt`
  up to its latest line, PLT-073b). Any other file operation, an upload
  piece, a configuration reload and a card change close it, and the next
  piece opens it again. Other requests are answered between two pieces;
  a file that is gone by then ends the connection. Rationale: on the rig,
  each 8 KiB piece spent 13.7 ms on core 0, most of it mounting and
  looking up; with the file kept open 7.9 ms, and a download of a tape
  image went from 265 to 360 KB/s over WiFi.
- WEB-171b: A job that only reads (a listing, a download piece, the
  upload state, the image picker's state, the board form and its check)
  leaves the status snapshot as it is; every other job reads the card's
  part of the snapshot again and publishes it. Rationale: on the rig, the
  card's part took about 19 ms of core 0 after each 8 KiB download
  piece, and the next piece waited for it; without it a download of a
  tape image went from 350 to over 500 KB/s over WiFi.
- WEB-173 (later): Trace control and download (TRC-); initiator jobs
  other than imaging (copying, verifying, MIX-6).
