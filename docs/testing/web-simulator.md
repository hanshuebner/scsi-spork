# Web simulator: the web page without a board

`spork-websim` serves the firmware's web page and its JSON API from a
simulated board, so the page can be worked on in a desktop browser
without flashing anything. It reads `firmware/src/web/index.html` from
disk on every request: edit the page, reload the browser.

The answers come from the crates the firmware uses: the status JSON from
`spork-web`, the configuration schema, parser, format-preserving editor,
validation messages and the Board and SD card models from `spork-config`,
and the RAM log from `spork-log`. Messages, models and revisions are
therefore the firmware's own. The board around them (SD card, targets,
counters, WiFi, restarts, the link) is simulated and driven from a
control page.

## Running it

```
cargo run -p spork-websim -- --scenario spork-toml
```

then open `http://127.0.0.1:8080/` for the page and
`http://127.0.0.1:8080/sim` for the control page, in two tabs or two
windows side by side.

| Option | Effect |
|---|---|
| `--chip rp2040\|rp2350` | chip profile: workers (2 or 4), mailbox (8 or 16 KiB), RAM disk buffer (64 or 128 KiB), the RAM region of BCF-48 and WEB-25 and its messages; default `rp2350` |
| `--scenario NAME` | the SD card in the slot at start; default `disks` |
| `--list-scenarios` | lists the scenarios |
| `--port N`, `--bind ADDR` | where it listens; default `127.0.0.1:8080`, port 0 picks a free one |
| `--no-wifi-chip` | a Pico or Pico 2 without WiFi |
| `--sca` | a board with an SCA connector: the status says so and the page shows the SCA LED setting |
| `--switch open\|closed\|none` | the position of the image switch (DSK-120), or a board without its input; default `open` |
| `--link usb\|wifi` | the link the page comes over; `wifi` has two workers and asks for the board's `[web] password` (WEB-32, any user name) |
| `--board FILE` | the board configuration text the board starts with, as stored on its flash |
| `--state DIR` | writes the card to `DIR/card` (text files with content, image files as sparse files of their size) and the board configuration to `DIR/board.toml`, and reads both back at the next start |
| `--page FILE` | another page to serve |
| `--workers N` | another number of HTTP workers |
| `--all-devices` | serves CD-ROM images too, which the firmware lists as not served yet |
| `--seed N` | fixed boot identifiers and activity, for tests |
| `--update-check on\|off\|ask` | answers the update question (WEB-172i) at start; `ask`, the default, leaves it to the stored configuration, so a new board asks |

Without `--state` everything stays in memory for the run: saves of the
Board tab, `spork.toml`, blank images and the log.

Options for particular pictures and tests (`--help` lists all):

- `--initiator auto|manual`: initiator mode with a disk at ID 4 and a tape
  at ID 3, imaged automatically or from the page;
- `--initiator-at MS`: initiator mode's clock stands still at MS, for a
  picture of a copy that runs;
- `--version V`: the firmware version the board reports, instead of a
  development build;
- `--update-check on|off|ask`: the answer to the update question.

`crates/spork-websim/browser/screenshots.cjs` takes the manual's
screenshots with these; CI runs it on every push to main and commits the
pictures that changed (`ci/check.ts`).

## Scenarios

| Name | The card |
|---|---|
| `disks` | image files found by their names: three hard disks (one read-only), a CD-ROM, a tape and a disk in a folder that is not scanned; no configuration file |
| `spork-toml` | `spork.toml` with a system preset, `[defaults]`, an image list, an image directory of tapes and comments |
| `ini` | only `bluescsi.ini`: the SD card tab shows it converted, read-only, with Convert |
| `both` | `spork.toml` and `bluescsi.ini`: the ini file is ignored |
| `sector-format` | `bluescsi.ini` with IDs 5 and 6 on ranges of card sectors behind a 4 GiB file system (SCF-95, SCF-96) |
| `errors` | `spork.toml` with an unknown key, a value out of range and an image that is missing |
| `empty` | a card without image files: not presented unless passthrough is on (CFG-110) |
| `many` | 200 image files in two folders, for the paged image list (WEB-160) |
| `native` | `spork.toml` in native card mode: configured disks, a CD-ROM list with a raw-sector entry, a LUN table (not served), an image without `type`, an unused `HD6.img` |
| `switch` | `spork.toml` in native card mode with two images at ID 0 that the image switch selects (DSK-120) |
| `unformatted` | a card without a file system: presented whole with passthrough on |
| `no-card` | the slot is empty |

## Control page

`/sim` has buttons for every event below; each is a `POST` the tests and
`curl` use as well. Every answer is the simulator's state, as
`GET /sim/state` gives it. The control routes need no password and do
not count against the workers.

| Request | Effect |
|---|---|
| `POST /sim/scenario?name=N` | inserts the card of scenario N |
| `GET /sim/firmware-image?version=V&len=N` | an unsigned firmware image of version V and N bytes (default 16384) for the simulated chip, for a test feed or a file to install (WEB-172c, WEB-172e) |
| `POST /sim/card?present=0\|1` | pulls the card; inserts it again |
| `POST /sim/ramdisk?id=N[&size=64K]`, `?id=off` | sets or removes `[ramdisk] id` as the console's `:set` does |
| `POST /sim/passthrough?on=1\|0` | `[passthrough] enabled` |
| `POST /sim/board?key=web.password&value="secret12"` | any board key; without `value` the key is removed |
| `POST /sim/wifi?do=join\|joined\|off` | joins the board's network, ends a join as joined, turns WiFi off |
| `POST /sim/wifi?do=fail&why=N` | the join fails now with reason N (0 network not found, 1 authentication, 2 connection, 3 no answer, 4 password length) |
| `POST /sim/wifi?do=outcome&why=N` | every join fails with reason N; without `why` joins succeed again |
| `POST /sim/wifi?do=fault&why=5\|6` | the WiFi chip fails: off until a restart |
| `POST /sim/wifi/networks?set=default\|many\|none` | what "Find networks" finds: seven networks of every security, 24, or none |
| `POST /sim/activity?on=1\|0` | SCSI commands from ID 7 on the targets: counters, last command, synchronous agreements |
| `POST /sim/chatter?on=1\|0` | log lines every 1.5 s |
| `POST /sim/log?n=N` | N log lines, the request body as their text |
| `POST /sim/link?unplugged=1\|0` | the link answers nothing, as with the cable pulled |
| `POST /sim/link?slow=MS` | every answer waits MS |
| `POST /sim/link?drop=P` | P % of the requests are closed without an answer |
| `POST /sim/link?outage=MS` | for MS from now the requests to `/api/` are closed without an answer; the page itself loads (TST-8) |
| `POST /sim/link?busy=MS` | a busy SCSI bus: requests that need core 0 wait MS (WEB-3, WEB-129); the heartbeat, the event request and the RAM log stay quick |
| `POST /sim/restart` | the board restarts: the link is gone for 2.5 s, then a new boot identifier and a new log |
| `POST /sim/bus-reset` | a bus reset: the counter moves, the agreements end |
| `POST /sim/switch?closed=0\|1` | moves the image switch |
| `POST /sim/eject?id=N` | ejects or inserts the medium of a removable target |

## What is simulated

- Every route of `firmware/src/web/http.rs` with its status lines,
  headers (CORS, `Cache-Control`, `Connection: close`), error answers and
  body limits; uploads streamed through the mailbox in pieces with the
  connection kept after the answer (WEB-170); the long poll of `/api/events` with the generation, log
  end, boot identifier and the busy rule (WEB-71, WEB-73).
- The card configuration as the firmware loads it: `spork.toml`, else
  `bluescsi.ini` converted, else defaults; image discovery of
  `spork-config` on the simulated card, the RAM disk and passthrough of
  the board configuration, and the targets' INQUIRY identity.
- The board configuration's store: revision, save count, the working
  text the next save writes, import, reset to factory defaults (with
  `spork-board.old` on the card) and the RAM region of BCF-48 with the
  use it gets after a restart (BCF-48, WEB-25).
- WiFi: join (2.5 s), failure reasons with retries every 10 s, chip
  faults, the scan (2 s), the URLs once joined.
- Blank images at 20 MB/s with progress in the status, cancel, and the
  free space: known at once on FAT32, counted for about a second on
  exFAT (WEB-161, WEB-163).
- Card conversions (SCF-80 to SCF-90): the plan of `spork-config`
  (`GET /api/convert/plan?to=native|compatible[&keep-protocol=1][&keep=<path>]`),
  the run after `POST /api/convert/run` with the plan's fingerprint, one
  rename per 100 ms tick with progress and outcome in the status's
  `config.convert`, and the completion of a journal at every load and on
  `POST /api/convert/retry`.
- The Images sub-tab's files (WEB-164 to WEB-171): `GET /api/files` with
  the mapping column, `GET /api/files/download` with ranges, uploads
  through `<name>.part` that resume within one run
  (`POST|GET /api/files/upload`, `POST /api/files/cancel`), rename with
  the configuration's references in one journaled run, delete and new
  folders with the rules of WEB-168 and WEB-169, and `POST /api/rom`.
  Uploaded files keep their content in memory up to 64 MiB.
- The time of day from the browser (`POST /api/time`, PLT-191a, unless
  `[time] from-browser` is off), in the status's `time` in the board's
  time zone (PLT-197b); a restart forgets it. There is no NTP and no
  estimate from the card.
- The RAM log of 16 KiB and `log.txt` on the card.
- The workers: a connection holds one from its accept until it closes,
  one without a complete header within 3 s is closed, and one that finds
  all workers busy gets no answer (WEB-16).
- Answers that outgrow the firmware's mailbox or snapshot are cut as the
  firmware cuts them, with a note on the simulator's standard error.

## What differs from the device

- The page and the schema are sent uncompressed.
- `network.ip` in the status is the simulator's address and port, so the
  page's fallback to the device address (WEB-62) reaches the simulator.
- A connection that finds every worker busy is accepted and closed; the
  device's port refuses it. Both are a network error to the page.
- Image files have a size and no content, and no SCSI command runs: the
  activity is made up. The 10 s idle timeout of WEB-16, mDNS, DHCP, the
  launch drive and the USB console are not simulated.
- The page stays reachable whatever holds the RAM region; an RP2040 whose
  region goes to WiFi or the RAM disk has no USB network link.
- The simulator re-implements the firmware's glue around the crates:
  `firmware/src/web/http.rs` (routes, status), `service.rs` (snapshot,
  card jobs), `form.rs` (Board and SD card tab jobs), `images.rs`
  (blank images, free space), `firmware/src/region.rs`,
  `firmware/src/wifi/report.rs` (WiFi status) and the reload of
  `firmware/src/boot.rs`. A change there needs the same change in
  `crates/spork-websim`.

## Tests

`cargo test -p spork-websim` drives the API over HTTP and checks the
shapes and rules above. `node crates/spork-websim/page-sim-test.cjs`
starts the simulator for several scenarios and renders the page's views
from its answers with the page's own functions, as
`firmware/src/web/page-test.cjs` does with the recorded JSON.
`firmware/src/web/offline-test.cjs` checks the launch drive's offline
page (USB-12): reading the board export, the checks of each key and the
import file it writes. CI runs all three.

`crates/spork-websim/browser/page-browser-test.cjs` drives the real page
in a headless Chromium against the simulator (TST-8): the page loads on
every scenario of both chips without console errors or failed requests,
and the tests cover what the two suites above cannot see, such as
uploads through the Images sub-tab, the layout of an upload's row,
reloads while the API is unreachable or slow, the page notice, "Rename
for ID…" and the conversion to native mode. Each test starts its own
simulator; four run at once.

```
cargo build -p spork-websim
npm ci --prefix crates/spork-websim/browser
node crates/spork-websim/browser/page-browser-test.cjs [name-filter …]
```

The browser is `SPORK_CHROMIUM` when set, else the newest Chromium
headless shell in the Playwright cache (`npx playwright-core install
chromium-headless-shell` in `crates/spork-websim/browser` puts one
there). `SPORK_PAGE` serves another page, for example an older version
to see a test fail against it; `SPORK_BROWSER_JOBS` sets how many tests
run at once. CI runs the suite in its `browser` job.
