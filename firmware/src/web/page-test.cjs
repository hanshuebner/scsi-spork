// Checks the web page's script: it parses, and its status view renders the
// recorded status JSON of crates/spork-web/testdata as WEB-80 to WEB-86
// describe. Run with `node firmware/src/web/page-test.cjs`.
"use strict";
const fs = require("fs");
const path = require("path");
const vm = require("vm");
const assert = require("assert");

const html = fs.readFileSync(path.join(__dirname, "index.html"), "utf8");
const script = html.match(/<script>([\s\S]*)<\/script>/)[1];
const sandbox = {module: {exports: {}}, AbortController, setTimeout, Date, Promise, TextEncoder, TextDecoder, URL, URLSearchParams};
vm.runInNewContext(script, sandbox);
const page = sandbox.module.exports;
const data = (name) =>
  JSON.parse(fs.readFileSync(path.join(__dirname, "../../../crates/spork-web/testdata", name), "utf8"));
const text = (h) => h.replace(/<[^>]*>/g, "").replace(/&amp;/g, "&").replace(/\s+/g, " ").trim();
// The tooltips of a piece of HTML, which hold the detail lines.
const tips = (h) => [...h.matchAll(/title="([^"]*)"/g)].map((m) => m[1].replace(/&quot;/g, '"').replace(/&amp;/g, "&")).join(" | ");
// Text with a space after each cell, button, link and line, as a reader sees it.
const words = (h) => text(h.replace(/<\/(td|th|button|a|span|li|p|h3|h4|b)>/g, "</$1> "));
const tests = [];
const test = (name, f) => tests.push([name, f]);

test("web_134a_warns_before_cutting_off_wifi", () => {
  const m = {"web.password": {k: "web.password", v: '"********"'}, "wifi.ssid": {k: "wifi.ssid", v: null},
    "web.usb-address": {k: "web.usb-address", e: '"10.83.0.1"'}};
  assert.strictEqual(page.wifiCutQuestion("usb", m, ["wifi.ssid"]), "");
  assert.strictEqual(page.wifiCutQuestion("wifi", m, ["wifi.security"]), "");
  assert.match(page.wifiCutQuestion("wifi", m, ["wifi.ssid"]), /no WiFi network.*only over the USB link, at http:\/\/10\.83\.0\.1\//s);
  const noPw = {...m, "web.password": {k: "web.password", v: null}, "wifi.ssid": {k: "wifi.ssid", v: '"x"'}};
  assert.match(page.wifiCutQuestion("wifi", noPw, ["web.password"]), /web password is removed/);
});

test("web_131_restart_to_apply_stays", () => {
  assert.doesNotMatch(page.saveState(0, "d", "in the board's flash"), /Restart/);
  page.needRestart.add("wifi.ssid");
  const h = page.saveState(0, "d", "in the board's flash");
  assert.match(text(h), /Saved in the board's flash · Restart to apply Restart/);
  assert.match(h, /data-restart="1"/);
  assert.match(text(page.saveState(2, "d")), /^2 changes/);
  page.needRestart.clear();
});

test("web_104_image_source_is_one_choice", () => {
  const v = (x) => ({v: x});
  assert.strictEqual(page.sourceOf({}, ""), "");
  assert.strictEqual(page.sourceOf({}, "images"), "images");
  assert.strictEqual(page.sourceOf({image: v('"a.hda"')}), "image");
  assert.strictEqual(page.sourceOf({image: v('"RAW:0:99"')}), "raw");
  assert.strictEqual(page.sourceOf({image: v('"a.hda"'), "image-dir": v('"/CD3"')}), "image-dir");
  assert.strictEqual(page.sourceOf({image: v('"a.iso"'), images: v('["b.iso"]')}), "images");
  const t = "device.1";
  assert.deepStrictEqual([...page.sourceOps(t, {images: v('["a.iso", "b.iso"]')}, "image")],
    ["unset device.1 images", 'set device.1 image "a.iso"']);
  assert.deepStrictEqual([...page.sourceOps(t, {image: v('"a.hda"'), "image-dir": v('"/CD3"')}, "")],
    ["unset device.1 image", "unset device.1 image-dir"]);
  const fs = ["image", "images", "image-dir"].map((k) => ({t, k, l: k, g: "image"}));
  const one = (f) => `[${f.l}]`;
  const h = page.imageSource(fs, one, {"image-dir": v('"/CD3"')}, t, "", {prefix: "c1"});
  assert.match(h, /<option selected value="image-dir">Image directory/);
  assert.match(h, /\[image-dir\]\[First image\]/);
  assert.doesNotMatch(h, /\[images\]/);
  // A list or a sector range in the file shows read-only (WEB-104a).
  assert.doesNotMatch(page.imageSource(fs, one, {}, t, "", {prefix: "c1"}), /Image list|SD card sectors/);
  const raw = page.imageSource(fs, one, {image: v('"RAW:100:2047"')}, t, "", {prefix: "c1"});
  assert.match(raw, /<option selected value="raw">SD card sectors/);
  assert.match(text(raw), /SD card sectors 100 to 2047 ?Set in the card configuration's text; choose one image or an image directory to replace it/);
  const list = page.imageSource(fs, one, {images: v('["a.iso", "b.iso"]')}, t, "", {prefix: "c1"});
  assert.match(text(list), /Image list a\.iso, b\.iso ?Set in the card/);
  assert.doesNotMatch(list, /<input/);
  // WEB-104b: the ROM drive as the source, `image = "ROM:"` (SCF-60).
  assert.strictEqual(page.sourceOf({image: v('"ROM:"')}), "rom");
  assert.deepStrictEqual([...page.sourceOps(t, {image: v('"a.hda"'), images: v('["b.hda"]')}, "rom")],
    ["unset device.1 images", 'set device.1 image "ROM:"']);
  assert.deepStrictEqual([...page.sourceOps(t, {image: v('"ROM:"')}, "image")], ["unset device.1 image"]);
  const rom = page.imageSource(fs, one, {image: v('"ROM:"')}, t, "", {prefix: "c1"});
  assert.match(rom, /<option selected value="rom">ROM drive/);
  assert.match(text(rom), /The ROM drive in the board's flash, read-only/);
  assert.doesNotMatch(rom, /\[image\]/);
  assert.doesNotMatch(page.imageSource(fs, one, {}, t, "", {prefix: "c1"}), /ROM drive/);
});

test("web_104g_two_images_chosen_by_a_switch", () => {
  const v = (x) => ({v: x}), t = "device.1";
  const m = {image: v('"a.img"'), "switch-image": v('"b.img"')};
  assert.strictEqual(page.sourceOf(m), "switch");
  // Chosen, the source holds while only the first image is set.
  assert.strictEqual(page.sourceOf({image: v('"a.img"')}, "switch"), "switch");
  assert.deepStrictEqual([...page.sourceOps(t, {image: v('"a.img"')}, "switch")], []);
  assert.deepStrictEqual([...page.sourceOps(t, m, "image")], ["unset device.1 switch-image"]);
  const fs = ["image", "image-dir", "switch-image", "switch-on-reset"].map((k) => ({t, k, l: k, g: "image"}));
  const one = (f) => `[${f.l}]${f.after || ""}`;
  const opt = (sw, native = true) => ({prefix: "c1", sw, native});
  const h = page.imageSource(fs, one, m, t, "", opt({closed: true}));
  assert.match(h, /<option selected value="switch">Two images, chosen by a switch/);
  assert.match(text(h), /\[Switch open\].*\[switch-image\].*\[switch-on-reset\].*pins 1 \(GND\) and 3 \(SDA\)/);
  assert.match(h, /data-sw="open" hidden>/);
  assert.match(h, /data-sw="closed">/);
  // A board without the input does not offer it; a set one stays shown.
  assert.doesNotMatch(page.imageSource(fs, one, {image: v('"a.img"')}, t, "", opt(null)), /value="switch"/);
  assert.match(text(page.imageSource(fs, one, m, t, "", opt(null))), /no input for the switch/);
  // Compatible mode shows the source disabled; a set one says what it needs.
  assert.match(page.imageSource(fs, one, {image: v('"a.img"')}, t, "", opt({closed: false}, false)),
    /<option disabled value="switch">Two images, chosen by a switch \(needs native card mode, see System\)/);
  assert.match(page.imageSource(fs, one, m, t, "", opt({closed: false}, false)), /needs native card mode: the image for the open switch is used\. Convert the card under <a href="#card\/system">/);
  // WEB-165: the mapping column.
  const set = [[t, "image", '"a.img"', 1], [t, "switch-image", '"b.img"', 2]];
  assert.deepStrictEqual([...page.configUses(set, "b.img").values()], ["ID 1 · image, switch closed"]);
  assert.deepStrictEqual([...page.configUses(set, "a.img").values()], ["ID 1 · image, switch open"]);
});

test("web_82a_the_medium_names_the_switch", () => {
  const s = (closed, reset) => ({load: {switch: {closed, ids: 1, used: 0, reset}}});
  assert.strictEqual(text(page.switchNote(s(false, 0), 0)), "switch open");
  assert.match(page.switchNote(s(true, 0), 0), /switch now closed: the other image comes with the next restart of the board/);
  assert.match(page.switchNote(s(true, 1), 0), /with the next bus reset/);
  assert.strictEqual(page.switchNote(s(true, 0), 1), "");
  assert.strictEqual(page.switchNote({load: {switch: null}}, 0), "");
});

test("web_80_board_at_a_glance", () => {
  const t = text(page.boardRows(data("status.json")));
  assert.match(t, /SCSI IDs0, 3, 4, 5, 6/);
  assert.match(t, /Hosts seenID 7/);
  assert.match(t, /Bus resets2/);
  assert.match(t, /Card configurationon the SD card ⚠ 1 problem/);
  assert.doesNotMatch(t, /spork\.toml/);
  assert.match(t, /RAM diskon · ID 5 · 256 KiBPassthrough/);
  assert.match(t, /PassthroughoffBoard settings/);
  // WEB-80, PLT-121: the ROM drive with its content and capacity.
  const r = Object.assign({}, data("status.json"), {rom: {capacity: 380928, content: null, active: null, programming: null}});
  assert.match(text(page.boardRows(r)), /ROM driveempty · holds up to 372 KiBBoard settings/);
  r.rom = {capacity: 380928, content: {id: 5, bytes: 65536, block_size: 512, device: "fixed"}, active: 5,
    programming: {path: "/roms/a&b.rom", done: 16384, total: 65536}};
  const rt = page.boardRows(r);
  assert.match(text(rt), /ROM drive64 KiB hard disk, 512-byte blocks, stored ID 5 · presented at ID 5 · programming \/roms\/a&b\.rom: 25 % · holds up to 372 KiB/);
  assert.match(rt, /a&amp;b/);
  assert.strictEqual(page.romLine({capacity: 0}), "none on this board");
  const n = text(page.boardRows(data("status-nocard.json")));
  assert.match(n, /SCSI IDsnone/);
  assert.match(n, /Hosts seennone/);
  assert.doesNotMatch(n, /Card configuration|card/i);
  assert.match(n, /Board settingsfactory defaults/);
});

test("web_25_web_80_network_links_and_region", () => {
  const s = data("status.json");
  s.network = Object.assign({}, s.network, {ip: "10.83.0.1"});
  s.region = {now: "usb", next: "usb", usb_off: null, wifi_off: "no WiFi network is set"};
  // The links are in the Network group (WEB-86), not in "This board".
  assert.doesNotMatch(text(page.boardRows(s)), /Network|USB/);
  const t = text(page.netRows(s));
  assert.match(t, /LinksUSB 10\.83\.0\.1WiFi off \(no WiFi network is set\)Names/);
  assert.doesNotMatch(t, /After a restart/);
  s.region = {now: "usb", next: "wifi", usb_off: null, wifi_off: "x"};
  assert.match(text(page.netRows(s)), /After a restart the board switches to WiFi/);
  s.region = {now: "wifi", next: "wifi", usb_off: "WiFi is in use", wifi_off: null};
  s.wifi = {state: 2, ip: "192.168.1.9"};
  assert.match(text(page.netRows(s)), /USB off \(WiFi is in use\)WiFi 192\.168\.1\.9/);
  // The USB link's addresses show only while it serves (WEB-80).
  assert.doesNotMatch(text(page.netRows(s)), /IPv6|Computer/);
  const w = text(page.wifiSetup({module: true, ready: false}, {}, null, {now: "usb"}));
  assert.strictEqual(w, "Other network…");
});

test("web_81_rows_in_id_order_with_words", () => {
  const s = data("status.json");
  s.targets.reverse();
  const raw = page.deviceRows(s).split("<tr>").slice(1);
  const rows = raw.map(text);
  assert.deepStrictEqual(rows.map((r) => r.split(" ")[0]), ["0", "3", "4", "5", "6", "7"]);
  // WEB-81b: the host seen selecting at ID 7 has a row of its own.
  assert.match(rows[5], /^7 Host – initiator, seen selecting devices on the bus/);
  assert.match(rows[0], /Hard disk QUANTUM FIREBALL 1080S 1\.0/);
  // Inner runs of spaces stay as INQUIRY returns them.
  assert.match(raw[0], /QUANTUM FIREBALL {2}1080S 1\.0/);
  assert.match(rows[1], /CD-ROM drive/);
  assert.match(rows[2], /Tape drive/);
  assert.match(raw[0], /title="2,097,152 blocks of 512 bytes">1 GiB/);
});

test("web_81a_web_80_a_tape_without_system_ram_is_listed_with_the_reason", () => {
  const s = data("status.json");
  s.load = Object.assign({}, s.load, {media_slots: 2, unserved: [{id: 2, device: "tape", path: "/TP2.tap"}]});
  const rows = page.deviceRows(s).split("<tr>").slice(1).map(text);
  assert.deepStrictEqual(rows.map((r) => r.split(" ")[0]), ["0", "2", "3", "4", "5", "6", "7"]);
  assert.match(rows[1], /Tape drive – \/TP2\.tap ⚠ not served: not enough system RAM for another tape or CD-ROM \(this board serves 2 at a time\)/);
  const b = text(page.boardRows(s));
  assert.match(b, /SCSI IDs0, 3, 4, 5, 6 · 2 not served: not enough system RAM/);
  // The fixture's one configuration problem and the unserved tape.
  assert.match(b, /⚠ 2 problems/);
});

test("web_82_media_in_words", () => {
  const rows = page.deviceRows(data("status.json")).split("<tr>").slice(1);
  assert.match(rows[0], /<span class="dim">images\/<\/span>HD0_512\.hda/);
  assert.match(words(rows[0]), /read-only/);
  assert.match(tips(rows[0]), /found by its file name/);
  assert.match(tips(rows[1]), /configured in the card configuration, image 2 of the list/);
  assert.match(words(rows[2]), /No medium \(ejected\)/);
  assert.match(words(rows[3]), /RAM disk, contents lost at power-off/);
  assert.match(text(rows[4]), /SD card sectors 2,048 to 4,095/);
  // DSK-45: the ROM drive, read-only.
  assert.match(words(page.medium({kind: "rom", ro: true}, "defaults")), /^ROM drive in the board's flash read-only programmed from a \.rom file/);
  assert.match(
    text(page.medium({kind: "passthrough", ro: false}, "defaults")),
    /Whole SD card \(passthrough, no image files found\)/,
  );
  assert.match(
    text(page.medium({kind: "file", path: "HD1.hda", from: "config", index: 0, ro: false}, "bluescsi.ini")),
    /from bluescsi\.ini$/,
  );
});

test("web_83_transfer", () => {
  assert.strictEqual(text(page.transfer({period: 0, offset: 0, width: 0, by: null})), "asynchronous not negotiated");
  assert.strictEqual(
    text(page.transfer({period: 25, offset: 15, width: 0, by: 7})),
    "synchronous, 10.0 MB/s100 ns, offset 15; agreed with ID 7",
  );
  assert.match(text(page.transfer({period: 12, offset: 15, width: 1, by: 6})), /^synchronous, 40\.0 MB\/s, wide/);
  assert.strictEqual(text(page.transfer({period: 0, offset: 0, width: 0, by: 7})), "asynchronous agreed with ID 7");
});

test("web_84_activity", () => {
  const raw = page.deviceRows(data("status.json")).split("<tr>").slice(1), rows = raw.map(text);
  // A CHECK CONDITION without a fault is counted, not warned about.
  assert.match(rows[0], /READ\(10\), 2 s ago$/);
  assert.match(tips(raw[0]), /1,203 commands · 50 MiB read · 0 bytes written · 1 other CHECK CONDITION/);
  const t = {device: "tape"};
  const a = {n: 40000, chk: 38137, flt: 2, op: 0x08, at: 1000, rd: 0, wr: 0};
  assert.match(text(page.activity(a, t, 3000)), /^READ, 2 s ago ⚠ 2 CHECK CONDITIONs reporting a fault40,000/);
  assert.match(text(page.activity(a, t, 3000)), /40,000 commands · 0 bytes read · 0 bytes written · 38,135 other CHECK CONDITIONs$/);
  assert.match(rows[1], /no commands yet/);
  assert.strictEqual(page.opName(0x01, "tape"), "REWIND");
  assert.strictEqual(page.opName(0x01, "fixed"), "REZERO UNIT");
  assert.strictEqual(page.opName(0xc5, "fixed"), "operation C5h");
});

test("web_85_no_images_panel", () => {
  assert.match(text(page.noImagesPanel(data("status-noimages.json"))),
    /No images found on the SD card\. The card is not presented on the SCSI bus because SD card passthrough is off\./);
  assert.strictEqual(page.noImagesPanel(data("status.json")), "");
});

test("web_75_no_card_said_once", () => {
  const s = data("status-nocard.json");
  assert.match(text(page.cardText(s)), /^No SD card/);
  assert.strictEqual(text(page.deviceRows(s)), "No devices");
  assert.doesNotMatch(text(page.boardRows(s)), /SD card/);
  assert.strictEqual(text(page.deviceRows(data("status-noimages.json"))), "No devices");
});

test("web_86_hardware_firmware_network_diagnostics", () => {
  const s = data("status.json");
  const hw = text(page.hwRows(s));
  assert.match(hw, /ChipRP2350, 150\.0 MHz/);
  assert.match(hw, /SCA connectornone/);
  const fw = text(page.fwRows(s));
  assert.match(fw, /Board configuration4 saves/);
  assert.match(fw, /Uptime/);
  const net = text(page.netRows(s));
  assert.match(net, /Names.*\.local/);
  assert.match(net, /Requests/);
  const d = text(page.diagRows(s));
  assert.match(d, /core 0 14\.7 KiBcore 1 1\.76 KiB/);
  assert.match(d, /120 checks0 removals0 insertions/);
  assert.match(d, /Stategeneration/);
  assert.doesNotMatch(d, /RP2350|saves|HTTP/);
});

test("plt_199_time_of_day_on_the_status_page", () => {
  assert.strictEqual(text(page.timeText(null)), "not set");
  const t = {ms: 1796823312345, source: "browser", local: "2026-12-09 14:35:12.345", offset: 3600};
  assert.strictEqual(text(page.timeText(t)), "2026-12-09 14:35:12 UTC+1from the browser");
  assert.strictEqual(text(page.timeText({...t, source: "estimated from the SD card", offset: 19800})),
    "2026-12-09 14:35:12 UTC+5:30estimated from the SD card");
  assert.match(text(page.timeText({...t, offset: -18000})), /UTC−5/);
  const s = data("status.json");
  assert.match(text(page.fwRows(s)), /Timenot set/);
});

test("web_108b_sca_connector", () => {
  const s = JSON.parse(JSON.stringify(data("status.json")));
  const schema = data("schema.json"), b = data("board.json");
  assert.doesNotMatch(page.renderBoardForm(schema, b, s, "settings"), /sca-model-led-enable/);
  s.board.sca = true;
  assert.match(text(page.hwRows(s)), /SCA connectoryes/);
  assert.match(page.renderBoardForm(schema, b, s, "settings"), /data-k="system\.sca-model-led-enable"/);
});

test("web_108a_led_three_states", () => {
  const schema = data("schema.json"), b = JSON.parse(JSON.stringify(data("board.json")));
  const off = {v: null, e: "false", src: "default"};
  const h = page.ledHtml("system", off, off, {prefix: "b"});
  assert.match(h, /value="normal" data-led="system" checked/);
  assert.doesNotMatch(text(h), /by default/);
  assert.doesNotMatch(h, /data-unsetled|class="fld set"/);
  assert.strictEqual(JSON.stringify(page.ledOps("system", off, off, "inverted")), JSON.stringify(["set system invert-status-led true"]));
  assert.strictEqual(JSON.stringify(page.ledOps("system", off, off, "off")), JSON.stringify(["set system disable-status-led true"]));
  assert.strictEqual(JSON.stringify(page.ledOps("system", off, off, "normal")), JSON.stringify([]));
  const inv = {v: "true", e: "true", src: "board"};
  assert.match(page.ledHtml("system", inv, off, {prefix: "b"}), /value="inverted" data-led="system" checked/);
  assert.match(page.ledHtml("system", inv, off, {prefix: "b"}), /class="fld set"[^]*data-unsetled="system" title="Back to the default: normal">↺/);
  assert.strictEqual(JSON.stringify(page.ledOps("system", inv, off, "normal")), JSON.stringify(["unset system invert-status-led"]));
  assert.strictEqual(JSON.stringify(page.ledOps("system", inv, off, "off")), JSON.stringify(["unset system invert-status-led", "set system disable-status-led true"]));
  // An inherited "inverted" from the board needs an explicit false in the card.
  const fromBoard = {v: null, e: "true", src: "board", srcLabel: "from the board"};
  assert.strictEqual(JSON.stringify(page.ledOps("system", fromBoard, off, "normal")), JSON.stringify(["set system invert-status-led false"]));
  assert.match(page.ledHtml("system", fromBoard, off, {prefix: "c"}), /title="[^"]*Value from the board"/);
  // One LED choice, no separate checkboxes, in the board settings.
  const bh = page.renderBoardForm(schema, b, data("status.json"), "settings");
  assert.match(bh, /data-led="system"/);
  assert.doesNotMatch(bh, /data-f="system\.invert-status-led"|data-f="system\.disable-status-led"/);
});

test("web_107_field_rows", () => {
  const f = {t: "device.1", k: "block-size", l: "Block size", h: "Logical block size", ty: "size", u: "bytes", d: "512"};
  const opt = {prefix: "c1", ids: 8, lists: {}};
  // Inherited: the effective value as placeholder, the source in the tooltip.
  const inh = page.fieldHtml(f, {v: null, e: "1024", src: "name", srcLabel: "from the file name"}, opt);
  assert.match(inh, /placeholder="1024"/);
  assert.doesNotMatch(text(inh), /^[^]*Block size[^]*from the file name[^]*Logical/);
  assert.doesNotMatch(inh, /class="clr"|class="src"|class="fld set"/);
  assert.match(inh, /<div class="lab" title="Logical block size\nValue from the file name"><label for="[^"]+">Block size<\/label>/);
  // Built-in default: placeholder only, no note.
  const def = page.fieldHtml(f, {v: null, e: "512", src: "default"}, opt);
  assert.match(def, /placeholder="512"/);
  assert.doesNotMatch(def, /class="src"/);
  // Set: the marker and a "↺" that names what the field returns to (WEB-107c).
  const set = page.fieldHtml(f, {v: "2048", e: "2048", src: "device"}, opt);
  assert.match(set, /^<div class="fld set"/);
  assert.match(set, /value="2048" placeholder=""/);
  assert.match(set, /data-unset="device\.1\.block-size" title="Back to the default: 512">↺/);
  const up = page.fieldHtml(f, {v: "2048", e: "2048", src: "device"}, Object.assign({}, opt, {back: () => ({to: "Device defaults", v: "1024"})}));
  assert.match(up, /title="Back to Device defaults: 1024">↺/);
  // Unset with no value at all: the placeholder names what applies (WEB-107).
  const none = page.fieldHtml({t: "device.1", k: "serial", l: "Serial", h: "", ty: "str", max: 32}, undefined, opt);
  assert.match(none, /value="" placeholder="none"/);
  assert.doesNotMatch(text(none), /not set/);
  // Booleans: set to false differs from unset.
  const b = {t: "system", k: "debug", l: "Debug log", h: "", ty: "bool", d: "false"};
  const bUnset = page.fieldHtml(b, {v: null, e: "false", src: "default"}, opt);
  const bFalse = page.fieldHtml(b, {v: "false", e: "false", src: "device"}, opt);
  assert.doesNotMatch(bUnset, /class="inh"|class="fld set"| checked/);
  assert.doesNotMatch(text(bUnset), /by default/);
  assert.match(bFalse, /^<div class="fld set"/);
  assert.match(bFalse, /data-unset="system\.debug" title="Back to the default: off"/);
  // Widths by kind: numbers narrow, paths wide.
  assert.match(page.fieldHtml({t: "d", k: "i", l: "I", ty: "path"}, undefined, opt), /class="w-l"/);
  assert.match(def, /class="w-n"/);
});

test("web_64_subtabs", () => {
  const c = data("card.json");
  const h = page.cardSubtabs(data("schema.json"), c, "1");
  assert.match(h, /^<span class="lbl">ID<\/span><a href="#card\/0"/);
  assert.match(h, /<a href="#card\/1" data-sub="1" class="on id">1<\/a>/);
  assert.match(h, /<a href="#card\/2" data-sub="2" class="id dim">2<\/a>/);
  for (const s of ["images", "defaults", "system", "initiator"]) assert.match(h, new RegExp(`href="#card/${s}"`));
  // The card's WiFi and timing tables are set in the text view (WEB-100a).
  assert.doesNotMatch(h, /href="#card\/(wifi|timing)"/);
  // Scopes with messages are marked (WEB-103).
  assert.match(h, /data-sub="system" class="mark"/);
  assert.match(h, /data-sub="3" class="id mark"/);
  assert.strictEqual(page.firstDevice(c), "0");
  const one = page.renderCardForm(data("schema.json"), Object.assign({}, c, {text: ""}), data("status.json"), "1");
  assert.match(one, /data-id="1"/);
  assert.doesNotMatch(one, /data-id="0"|data-t="system"/);
  assert.match(page.subtabsHtml("log", [["ram", "RAM log"], ["file", "log.txt"]], "file"), /<a href="#log\/file" data-sub="file" class="on ">log\.txt<\/a>/);
});

test("web_158a_browser_zone_as_posix_tz", () => {
  const ms = Date.UTC(2026, 11, 10), z = (tz) => page.browserZone(ms, tz).posix;
  assert.strictEqual(z("Europe/Berlin"), "CET-1CEST,M3.5.0,M10.5.0/3");
  assert.strictEqual(z("Europe/London"), "GMT0BST,M3.5.0/1,M10.5.0");
  assert.strictEqual(z("America/New_York"), "EST5EDT,M3.2.0,M11.1.0");
  assert.strictEqual(z("Australia/Sydney"), "<+10>-10<+11>,M10.1.0,M4.1.0/3");
  assert.strictEqual(z("Pacific/Chatham"), "<+1245>-12:45<+1345>,M9.5.0/2:45,M4.1.0/3:45");
  assert.strictEqual(z("Australia/Lord_Howe"), "<+1030>-10:30<+11>-11,M10.1.0,M4.1.0");
  // A time beyond 24 h or below 0 where the change day moves against the weekday.
  assert.strictEqual(z("Asia/Jerusalem"), "<+02>-2<+03>,M3.4.4/26,M10.5.0");
  assert.strictEqual(z("America/Nuuk"), "<-02>2<-01>,M3.5.0/-1,M10.5.0/0");
  assert.strictEqual(z("America/Santiago"), "<-04>4<-03>,M9.1.6/24,M4.1.6/24");
  // Fixed zones.
  assert.strictEqual(z("UTC"), "UTC0");
  assert.strictEqual(z("Asia/Kolkata"), "<+0530>-5:30");
  assert.strictEqual(z("America/Sao_Paulo"), "<-03>3");
  // Changes no rule describes.
  assert.deepStrictEqual({...page.browserZone(ms, "Africa/Casablanca")}, {name: "Africa/Casablanca", posix: null});
});

test("web_158_web_158a_time_zone_field_and_suggestion", () => {
  const berlin = {name: "Europe/Berlin", posix: "CET-1CEST,M3.5.0,M10.5.0/3"};
  const unset = {k: "time.timezone", v: null, e: '"UTC0"', src: "default"};
  const h = page.zoneHintHtml(berlin, unset);
  assert.strictEqual(text(h), "This computer's time zone is Europe/Berlin: CET-1CEST,M3.5.0,M10.5.0/3 Use it");
  assert.match(h, /<button type="button" data-tz="CET-1CEST,M3\.5\.0,M10\.5\.0\/3">Use it<\/button>/);
  // Nothing to suggest when the board has the zone already.
  assert.strictEqual(page.zoneHintHtml(berlin, {...unset, v: '"CET-1CEST,M3.5.0,M10.5.0/3"'}), "");
  assert.strictEqual(page.zoneHintHtml({name: "UTC", posix: "UTC0"}, unset), "");
  assert.strictEqual(page.zoneHintHtml(null, unset), "");
  assert.match(text(page.zoneHintHtml({name: "Africa/Casablanca", posix: null}, unset)),
    /Africa\/Casablanca, cannot be written as a POSIX TZ string; enter the board's zone by hand/);
  // The field in Time and log, the suggestion right after it (WEB-158).
  const schema = data("schema.json"), b = data("board.json");
  const html = page.renderBoardForm(schema, Object.assign({}, b, {zone: berlin}), null, "settings");
  const at = html.indexOf('data-k="time.timezone"');
  assert.ok(at > html.indexOf("<h3>Time and log</h3>"));
  const row = html.slice(at, html.indexOf('data-k="time.from-browser"'));
  assert.match(row, /<label for="f-btime-timezone">Time zone<\/label>/);
  assert.match(row, /placeholder="UTC0"/);
  assert.match(row, /POSIX TZ string for log lines, file times and the status page/);
  assert.match(row, /id="tzHint".*data-tz="CET-1CEST/s);
  assert.doesNotMatch(page.renderBoardForm(schema, b, null, "settings"), /tzHint/);
});

test("web_100_web_150_board_form_from_schema", () => {
  const schema = data("schema.json"), b = data("board.json");
  const html = page.renderBoardForm(schema, b, data("status.json"));
  const t = text(html);
  for (const title of ["SD card passthrough", "Web interface", "Static WiFi address", "Connection", "Board", "LED", "Export", "Import", "Reset"]) {
    assert.ok(t.includes(title), title);
  }
  // One sub-tab alone (WEB-64).
  const wifi = page.renderBoardForm(schema, b, data("status.json"), "wifi");
  assert.match(wifi, /data-k="wifi\.ssid"/);
  assert.doesNotMatch(wifi, /data-k="ramdisk\.id"/);
  // The RAM disk is set up on the SD card tab alone (WEB-103).
  assert.doesNotMatch(html, /data-k="ramdisk\.|<h3>RAM disk/);
  assert.ok(!page.BOARD_SUBS.some(([s]) => s === "ramdisk"));
  const ram = page.ramdiskSection(schema, b, data("status.json"));
  assert.match(ram, /^<div data-store="board">/);
  // A set value is shown as set, with an action that removes it (WEB-107).
  const id = ram.slice(ram.indexOf('data-k="ramdisk.id"'));
  assert.match(id.slice(0, 1200), /<option selected value="3">3/);
  assert.match(id.slice(0, 1200), /data-unset="ramdisk.id" title="Back to the default"/);
  // An inherited value is its placeholder; a built-in default names no source.
  assert.match(html, /placeholder="10\.83\.0\.1"/);
  // No folds (WEB-63a).
  assert.doesNotMatch(html, /<details|Advanced/);
  // The RAM disk switch is on; IDs the card uses are marked (WEB-150).
  assert.match(ram, /data-switch="ramdisk" checked/);
  assert.match(ram, /value="0">0 \(used by the SD card\)/);
  // Passwords are write-only (WEB-111): their state and actions, no value.
  const pw = html.slice(html.indexOf('data-k="web.password"'));
  assert.match(text(pw.slice(0, 900)), /Password setchange×/);
  assert.doesNotMatch(pw.slice(0, pw.indexOf("</div></div>")), /<input/);
  const editing = page.renderBoardForm(schema, Object.assign({}, b, {editing: {"web.password": true}, secrets: {"web.password": "typed"}}), null);
  assert.match(editing, /type="password" class="w-m" id="f-bweb-password" data-f="web.password" value="typed"/);
  assert.match(editing, /data-show="f-bweb-password"/);
  assert.match(text(editing), /new password, not saved yet/);
  // Messages sit next to their field (WEB-127).
  const host = html.slice(html.indexOf('data-k="web.hostname"'));
  assert.match(text(host.slice(0, 1500)), /hostname must be 1 to 32 letters, digits or -/);
  assert.match(html, /class="fld set err" data-k="web.hostname"/);
  // Board defaults of [system] are in Board settings.
  assert.match(html, /data-k="system.debug"/);
  assert.match(html, /data-k="web.wifi-address"/);
});

test("web_150_ramdisk_off_with_wifi_on_rp2040", () => {
  const schema = data("schema.json"), b = JSON.parse(JSON.stringify(data("board.json")));
  b.hw.shared_ram = true;
  b.model.find((m) => m.k === "wifi.ssid").v = '"lab"';
  const t = page.ramdiskSection(schema, b, null);
  assert.match(t, /data-switch="ramdisk" checked disabled/);
  assert.match(text(t), /the RAM disk and WiFi share 64 KiB of RAM on the RP2040; unset wifi.ssid first/);
});

test("web_115_values_and_splices", () => {
  const f = (ty, extra) => Object.assign({ty, l: "Value"}, extra);
  assert.strictEqual(page.tomlValue(f("str"), "lab \"1\""), '"lab \\"1\\""');
  assert.strictEqual(page.tomlValue(f("size"), "64K"), '"64K"');
  assert.strictEqual(page.tomlValue(f("size"), "4096"), "4096");
  assert.strictEqual(page.tomlValue(f("name"), "TurboMax"), '"TurboMax"');
  assert.strictEqual(page.tomlValue(f("bool"), "true"), "true");
  assert.strictEqual(page.plain('"a\\"b"'), 'a"b');
  assert.strictEqual(page.applySplice("id = 3\nä = 1\n", [5, 6, "12"]), "id = 12\nä = 1\n");
  assert.strictEqual(page.applySplice("ä = 1\n", [5, 6, "2"]), "ä = 2\n");
  // The request: one operation per line, an empty line, the text.
  assert.strictEqual(page.opsRequest([], "# a\n"), "\n# a\n");
  assert.strictEqual(page.opsRequest(["set a b 1", "unset c d"], "x"), "set a b 1\nunset c d\n\nx");
});

test("web_125_input_checks", () => {
  const schema = data("schema.json");
  const fld = (t, k) => schema.fields.find((x) => x.t === t && x.k === k && x.s !== "c");
  assert.match(page.checkInput(fld("web", "hostname"), "lab_1", 8), /letters, digits or -/);
  assert.strictEqual(page.checkInput(fld("web", "hostname"), "lab-1", 8), "");
  assert.match(page.checkInput(fld("web", "usb-address"), "10.83.0", 8), /IPv4/);
  assert.match(page.checkInput(fld("ramdisk", "block-size"), "520", 8), /power of two/);
  assert.strictEqual(page.checkInput(fld("ramdisk", "size"), "64K", 8), "");
  assert.match(page.checkInput(fld("ramdisk", "size"), "64KB", 8), /size/);
  assert.match(page.checkInput(fld("wifi", "ssid"), "x".repeat(33), 8), /at most 32/);
});

test("web_117_web_131_changes_by_class", () => {
  const schema = data("schema.json");
  const a = [{k: "ramdisk.id", v: null}, {k: "web.hostname", v: null}, {k: "system.debug", v: null}];
  const b = [{k: "ramdisk.id", v: "3"}, {k: "web.hostname", v: '"lab"'}, {k: "system.debug", v: null}];
  const keys = page.changedKeys(a, b);
  assert.deepStrictEqual(keys, ["ramdisk.id", "web.hostname"]);
  const g = page.applyGroups(schema, keys);
  assert.strictEqual(JSON.stringify(g), '{"apply":["ramdisk.id"],"neg":[],"restart":["web.hostname"]}');
});

test("web_121_text_view_marks_lines", () => {
  const b = data("board.json");
  const g = page.gutter(b.text, b.messages).split("\n");
  assert.strictEqual(g[6], "<b>7</b>");
  assert.strictEqual(g[0], "1");
  assert.match(page.messageList(b.messages, true), /<a data-line="7" data-col="12">line 7: \[web\] hostname/);
});

test("web_154_wifi_state_in_words", () => {
  const model = {"wifi.ssid": {v: '"lab"'}, "web.password": {v: '"[set]"'}, "web.hostname": {e: '"spork"'}};
  assert.match(text(page.wifiState({state: 2, ip: "192.168.1.20"}, model)), /Joined “lab”, address 192\.168\.1\.20 · http:\/\/192\.168\.1\.20\//);
  assert.match(text(page.wifiState({state: 3, why: 1}, model)), /wrong password/);
  assert.match(text(page.wifiState({state: 1}, model)), /Joining “lab”/);
  assert.match(text(page.wifiState({state: 3, why: 4}, model)), /8 to 63 characters/);
  assert.match(text(page.wifiState({state: 5, why: 5}, model)), /WiFi is off: the WiFi chip does not answer; it stays off until the board restarts/);
  assert.match(text(page.wifiState({state: 0}, {})), /no network set/);
  assert.match(text(page.wifiState({state: 0}, {"wifi.ssid": {v: '"lab"'}})), /needs a web password/);
  assert.match(text(page.wifiSetup({module: false}, {}, null)), /no WiFi chip/);
  assert.match(page.wifiSetup({module: true, ready: false}, {"ramdisk.id": {v: "3"}}, null), /id="wifiSwitch"/);
});

test("web_155a_start_up_scan_on_the_usb_link", () => {
  const w = {module: true, ready: false, state: 0};
  const usb = {now: "usb"};
  const scan = {boot: true, networks: [{ssid: "lab", rssi: -48, ch: 6, protected: true, security: "wpa2"}]};
  const t = text(page.wifiSetup(w, {}, scan, usb));
  assert.match(t, /^Found at start-up · restart the board to look again Other network…/);
  assert.match(t, /lab ▂▄▆█WPA2 channel 6/);
  assert.doesNotMatch(page.wifiSetup(w, {}, scan, usb), /wifiFind/);
  assert.match(text(page.wifiSetup(w, {}, {boot: true, networks: []}, usb)), /No networks found/);
  assert.strictEqual(text(page.wifiSetup(w, {}, {none: true}, usb)), "Other network…");
  assert.strictEqual(text(page.wifiState(w, {}, usb)),
    "WiFi is off: no network set. This board runs either WiFi or the USB link; WiFi takes over after a restart once a network is set.");
  assert.strictEqual(text(page.wifiState(w, {}, {now: "wifi"})), "WiFi is off: no network set.");
  // The list is fetched once while the USB link holds the RAM.
  const s = {wifi: w, region: usb};
  assert.ok(page.bootScanDue(s, null));
  assert.ok(!page.bootScanDue(s, scan));
  assert.ok(!page.bootScanDue({wifi: {module: false}, region: usb}, null));
  assert.ok(!page.bootScanDue({wifi: {module: true, ready: true}, region: {now: "wifi"}}, null));
});

test("web_155_networks_by_signal", () => {
  const scan = {networks: [{ssid: "lab", rssi: -48, ch: 6, protected: true}, {ssid: "café", rssi: -80, ch: 11, protected: false}]};
  const t = text(page.wifiSetup({module: true, ready: true}, {"wifi.ssid": {v: '"lab"'}}, scan));
  assert.match(t, /lab configured ▂▄▆█protected channel 6/);
  assert.match(t, /café ▂open channel 11/);
  assert.match(t, /Other network…/);
  const typed = {networks: [{ssid: "a", rssi: -50, ch: 1, protected: true, security: "wpa3-wpa2"},
    {ssid: "b", rssi: -60, ch: 6, protected: true, security: "wpa"}]};
  const t2 = text(page.wifiSetup({module: true, ready: true}, {}, typed));
  assert.match(t2, /WPA2\/WPA3 channel 1/);
  assert.match(t2, /WPA channel 6/);
  assert.match(page.connectDialog({ssid: "a", protected: true, security: "wpa3"}, {}), /<option selected>wpa3<\/option>/);
});

test("web_156_web_157_connect", () => {
  const d = page.connectDialog({ssid: "lab", protected: true}, {});
  assert.match(d, /type="password" class="w-m" id="cPass"/);
  assert.match(d, /<option selected>wpa2<\/option>/);
  assert.match(text(d), /Over WiFi the web interface asks for this password; any user name works\. Over USB it needs none\./);
  assert.doesNotMatch(page.connectDialog({ssid: "lab", protected: true}, {"web.password": {v: '"[set]"'}}), /cWeb/);
  const r = page.connectOps("lab", "secret12", "wpa2", "webpw", true);
  assert.strictEqual(r.ops.join("|"), 'set wifi ssid "lab"|set wifi security "wpa2"|set wifi password "secret12"|set web password "webpw"');
  assert.match(page.connectOps("lab", "short", "wpa2", "", false).error, /8 to 63/);
  assert.match(page.connectOps("lab", "", "wpa2", "", true).error, /web password/);
  assert.match(page.connectOps("cafe", "", "wpa2", "", false).ops.join("|"), /unset wifi password/);
});

test("web_104_web_108_device_panels", () => {
  const schema = data("schema.json"), c = data("card.json");
  c.text = ""; c.readonly = false;
  c.board = data("board.json");
  const html = page.renderCardForm(schema, c, data("status.json"));
  const t = text(html);
  // One panel per ID with where it is defined, its state and the effective device (WEB-104, WEB-108).
  assert.match(t, /ID 0 · defined on the card · found by file name · Hard disk, LAB HARDDRIVE 0\.1, HD0_1024\.hda/);
  assert.match(t, /ID 1 · defined on the card · configured · CD-ROM drive/);
  assert.match(t, /ID 5 · defined on the board \(RAM disk\) · Hard disk/);
  assert.match(t, /ID 6 · defined on the board \(passthrough\)/);
  assert.match(t, /ID 2 · not used/);
  // The RAM disk's fields edit the board configuration (WEB-103a, WEB-150).
  const p5 = html.slice(html.indexOf('data-id="5"'), html.indexOf('data-id="6"'));
  assert.match(p5, /<div data-store="board"><div class="grp"><h3>RAM disk \(board configuration\)<\/h3>/);
  assert.match(p5, /data-f="ramdisk\.size"/);
  assert.match(text(p5), /The card configuration's settings for this ID apply to the RAM disk/);
  const p2 = html.slice(html.indexOf('data-id="2"'), html.indexOf('data-id="3"'));
  assert.match(p2, /data-ramhere="2">Move the RAM disk here/);
  // An image found by its name is read-only in compatible mode (WEB-104a).
  assert.match(t, /HD0_1024\.hda assigned by its file name/);
  // Keys of the effective type only: CD audio for the CD-ROM, tape keys for the tape.
  const p1 = html.slice(html.indexOf('data-id="1"'), html.indexOf('data-id="2"'));
  assert.match(p1, /data-k="device\.1\.cda-volume"/);
  assert.doesNotMatch(p1, /tape-density/);
  const p3 = html.slice(html.indexOf('data-id="3"'), html.indexOf('data-id="4"'));
  assert.match(p3, /data-k="device\.3\.tape-density"/);
  // Inherited values name their source (WEB-107).
  assert.match(p3, /title="Density reported until the host selects one\nValue from preset tz30"/);
  assert.match(p1, /Value from \[defaults\]"><input type="text" class="w-s" id="f-c1device\.1-vendor" data-f="device\.1\.vendor" value="" placeholder="LAB"/);
  assert.match(html.slice(html.indexOf('data-id="0"')), /Value from the system preset"><input[^>]*placeholder="139"/);
  assert.doesNotMatch(html.slice(html.indexOf('data-id="1"')), /class="src"/);
  // No "not set" placeholders, no folds (WEB-107, WEB-63a).
  assert.doesNotMatch(html, /not set"|<details|Advanced/);
  // A value set in the scope is set, with reset (WEB-107).
  assert.match(p1, /data-unset="device\.1\.block-size"/);
  // Its message is next to it (WEB-127).
  assert.match(text(p3), /cd\/a\.iso is the image of \[device\.1\] too/);
  assert.doesNotMatch(p1, /data-unset="device\.1\.images"/);
  // Sections (WEB-103).
  for (const title of ["Device defaults", "System", "Quirks", "Other"]) assert.ok(t.includes(title), title);
  assert.match(html, /placeholder="next \(from \[system\]\)"|value="next"/);
});

test("web_110_quirks", () => {
  const schema = data("schema.json");
  assert.strictEqual(page.quirkArray(schema, ["apple-identity", "apple-mode-page", "apple-cd-audio", "apple-image-check", "inquiry-254"]).join(","), "apple,vms");
  assert.strictEqual(page.quirkArray(schema, ["apple-identity", "omti-sense"]).join(","), "apple-identity,omti-sense");
  const sys = page.quirkEditor(schema, "system", null, ["apple-identity"], true);
  assert.match(sys, /data-quirk="apple-identity" checked/);
  // A device's quirks are two-state checkboxes: set here in normal ink
  // with the marker, inherited in grey, each naming the level above.
  const dev = page.quirkEditor(schema, "device.3", '["-apple-cd-audio", "vms"]', ["apple-identity", "inquiry-254"], false, {sys: ["apple-identity", "apple-cd-audio"]});
  assert.match(dev, /<label class="q chk set" title="System: on"><input type="checkbox" data-quirk="apple-cd-audio" data-inh="1" data-set="1"> apple-cd-audio/);
  assert.match(dev, /<label class="q chk set" title="System: off"><input type="checkbox" data-quirk="inquiry-254" data-inh="0" data-set="1" checked>/);
  assert.match(dev, /<label class="q chk inh" title="System: on"><input type="checkbox" data-quirk="apple-identity" data-inh="1" checked>/);
  assert.doesNotMatch(dev, /<select/);
  // Bus quirks show on System only.
  assert.doesNotMatch(dev, /xebec-selection|ewsd-status-delay/);
  assert.match(dev, /data-quirk="xebec-status"/);
  const dev2 = page.quirkEditor(schema, "device.3", '["-omti-sense"]', [], false, {sys: [], defaults: '["omti-sense"]'});
  assert.match(dev2, /title="Device defaults: on"><input type="checkbox" data-quirk="omti-sense" data-inh="1" data-set="1">/);
});

test("web_140_bluescsi_ini_read_only", () => {
  const schema = data("schema.json"), c = data("card.json");
  c.readonly = true;
  const t = text(page.renderCardForm(schema, c, null));
  assert.match(t, /This configuration comes from bluescsi\.ini\. Convert it to a card configuration to edit it\./);
  c.readonly = false; c.ini = true;
  assert.match(text(page.renderCardForm(schema, c, null)), /bluescsi\.ini is on the card and is ignored/);
});

test("web_117_card_changes", () => {
  const a = [["system", "debug", "true", 3], ["device.1", "type", '"cdrom"', 7]];
  const b = [["system", "debug", "false", 3], ["device.1", "type", '"cdrom"', 7], ["device.2", "type", '"mo"', 9]];
  assert.strictEqual(page.changedSet(a, b).join(","), "system.debug,device.2.type");
  assert.strictEqual(page.shown({ty: "paths"}, '["a.img", "b.img"]'), "a.img, b.img");
});

test("web_112_unknown_key_actions", () => {
  const m = [{sev: "w", line: 2, col: 1, t: "system", k: "selction-delay", m: "line 2: [system] selction-delay: unknown key, ignored (did you mean selection-delay?)"}];
  const h = page.messageList(m, false, true);
  assert.match(h, /rename to selection-delay/);
  assert.match(h, /data-remove=/);
});

test("web_161_web_162_image_picker", () => {
  const list = [
    {p: "HD3_1024.hda", s: 1048576, ro: false, d: false, t: "fixed", id: 3, bs: 1024},
    {p: "cd/a.iso", s: 650 * 1048576, ro: true, d: false},
    {p: "disks", s: 0, ro: false, d: true},
  ];
  const used = page.usedPaths(data("card.json").model);
  assert.strictEqual(used["cd/a.iso"], 3);
  const dev = {id: 1, type: "cdrom", block_size: 2048};
  const h = page.pickerHtml(list, dev, false, used);
  const t = text(h);
  assert.match(t, /cd\/a\.iso read-onlyused by ID 3 650 MiBuse/);
  assert.doesNotMatch(t, /add to list/);
  assert.match(t, /disks\/ directoryuse as image directory/);
  assert.doesNotMatch(t, /HD3_1024/);
  const all = text(page.pickerHtml(list, dev, true, used));
  assert.match(all, /HD3_1024\.hdaits name implies ID 3; its name implies Hard disk; its name implies 1024-byte blocks/);
});

test("web_161_web_163_free_space_and_blank_images", () => {
  const dev = {id: 3, type: "cdrom", block_size: 2048};
  assert.strictEqual(page.suggestedName(dev), "CD3_2048.iso");
  assert.strictEqual(page.nameHints("images/HD2_1024.hda"), "the name implies Hard disk, ID 2, 1024-byte blocks");
  assert.strictEqual(page.nameHints("scratch.img"), "the name implies nothing; the configuration assigns it");
  assert.strictEqual(page.sizeBytes("1.5", "M"), 1572864);
  assert.strictEqual(page.sizeBytes("x", "M"), null);
  const h = page.pickerHtml([], dev, false, {}, {free: 1073741824});
  assert.match(text(h), /Images for ID 31 GiB free/);
  assert.match(h, /id="nName" value="CD3_2048\.iso"/);
  assert.match(text(page.pickerHtml([], dev, false, {}, {free: null, counting: true})), /free space: counting…/);
  const w = page.blankHtml(dev, {create: {path: "CD3_2048.iso", size: 1000, done: 250, state: "writing"}});
  assert.match(text(w), /Writing CD3_2048\.iso ?25 % ?250 of 1000 bytes/);
  assert.match(w, /id="bCancel"/);
  const done = page.blankHtml(dev, {create: {path: "CD3_2048.iso", size: 1000, done: 1000, state: "done"}});
  assert.match(text(done), /CD3_2048\.iso: written use for ID 3/);
});

test("web_152_import_report", () => {
  const r = {applied: 1, rejected: 1, events: [{ok: true, line: 2, key: "ramdisk.id"},
    {sev: "e", line: 5, m: "line 5: [web] hostname = \"a_b\": hostname must be 1 to 32 letters, digits or -, in quotes"}]};
  const t = text(page.importReport(r));
  assert.match(t, /1 key applied, 1 entry rejected/);
  assert.match(t, /line 2: ramdisk\.id applied/);
  assert.match(t, /line 5: \[web\] hostname/);
});

test("web_100a_card_form_without_wifi_timing_and_unused_initiator_keys", () => {
  const schema = page.formSchema(data("schema.json")), c = JSON.parse(JSON.stringify(data("card.json")));
  const html = page.renderCardForm(schema, c, null);
  assert.doesNotMatch(html, /data-k="(wifi|timing)\./);
  assert.doesNotMatch(html, /data-k="initiator\.(bus-width|msc)/);
});

test("web_100a_lun_mapping_and_usb_mass_storage_keys_are_in_the_forms", () => {
  const schema = page.formSchema(data("schema.json")), c = JSON.parse(JSON.stringify(data("card.json")));
  const html = page.renderCardForm(schema, c, data("status.json"), "system");
  for (const k of ["map-luns-to-ids", "enable-usb-mass-storage", "usb-mass-storage-wait-period", "usb-mass-storage-present-images",
    "init-pre-delay", "init-post-delay", "use-fat-alloc-size"])
    assert.match(html, new RegExp(`data-k="system\\.${k}"`));
  for (const k of ["speed-grade", "max-volume", "enable-front-panel"])
    assert.doesNotMatch(html, new RegExp(`data-k="system\\.${k}"`));
  // The board default of card reader mode is on the Board tab as well (BCF-22).
  assert.match(page.renderBoardForm(schema, data("board.json"), data("status.json"), "settings"), /data-k="system\.enable-usb-mass-storage"/);
});

test("web_106c_initiator_subtab_holds_the_initiator_keys_the_firmware_uses", () => {
  const schema = page.formSchema(data("schema.json")), c = JSON.parse(JSON.stringify(data("card.json")));
  c.model.set = (c.model.set || []).concat([["initiator", "mode", "true", 9]]);
  const html = page.renderCardForm(schema, c, null, "initiator");
  for (const k of ["mode", "id", "max-retry", "density", "use-read10", "identify", "vhd", "image-handling", "parity"])
    assert.match(html, new RegExp(`data-k="initiator\\.${k}"`));
  assert.doesNotMatch(html, /data-k="initiator\.(auto-image|bus-width|msc)/);
  // The set mode shows as set and checked.
  const row = html.slice(html.indexOf('data-k="initiator.mode"'), html.indexOf('data-k="initiator.id"'));
  assert.match(row, /^data-k="initiator.mode"/);
  assert.match(row, /<input type="checkbox"[^>]*data-f="initiator.mode"[^>]* checked/);
  assert.match(html, /href="#board\/settings"/);
  assert.doesNotMatch(html, /data-k="system\./);
});

test("web_151_card_override_names_the_card_value_and_the_board_value", () => {
  const schema = data("schema.json"), b = JSON.parse(JSON.stringify(data("board.json")));
  const dbg = b.model.find((m) => m.k === "system.debug");
  Object.assign(dbg, {v: null, e: null, src: "card", cl: 2, cf: "spork.toml"});
  b.cardText = "[system]\ndebug = true # on\n";
  const h = page.renderBoardForm(schema, b, data("status.json"), "settings");
  const row = h.slice(h.indexOf('data-k="system.debug"'));
  const t = text(row.slice(0, row.indexOf('class="fmsg"')));
  assert.match(t, /Debug log on · set by the card configuration while this card is inserted show/);
  assert.match(t, /Board value, for cards that don't set it:/);
  assert.match(row, /<a href="#card\/system\/system\.debug">show<\/a>/);
  assert.match(row.slice(row.indexOf('class="ovb"')), /<input type="checkbox"[^>]*data-f="system.debug"(?![^>]*checked)/);
  assert.match(row, /title="Line 2 of the card configuration sets it"/);
  assert.doesNotMatch(h, /spork\.toml|line 2/);
  // Without the card's text the line names no value.
  delete b.cardText;
  assert.match(text(page.renderBoardForm(schema, b, null, "settings")), /Debug log set by the card configuration while this card is inserted/);
  // The LED choice and a card WiFi key read the same way.
  for (const k of ["system.disable-status-led", "wifi.ssid"]) Object.assign(b.model.find((m) => m.k === k), {v: null, e: null, src: "card", cl: 3});
  b.cardText = "[system]\ndebug = true\ndisable-status-led = true\n[wifi]\nssid = \"lab\"\n";
  const led = text(page.renderBoardForm(schema, b, null, "settings"));
  assert.match(led, /Status LED off · set by the card configuration while this card is inserted show/);
  b.model.find((m) => m.k === "wifi.ssid").cl = 5;
  const w = page.renderBoardForm(schema, b, null, "wifi");
  assert.match(text(w), /lab · in use from the card configuration while the board.s flash memory holds no network ?Board value/);
  assert.match(text(w), /Board value, used by every card once set:/);
  assert.doesNotMatch(w, /href="#card\/wifi/);
  assert.strictEqual(page.lineValue('a = 1\nname = "x # y" # c\n', 2), '"x # y"');
  assert.strictEqual(page.lineValue("[t]\n", 1), null);
});

test("web_103_save_state_says_where_settings_go", () => {
  assert.strictEqual(text(page.saveState(0, "the SD card", "on the SD card")), "Saved on the SD card");
  assert.strictEqual(text(page.saveState(0, "the board's flash", "in the board's flash")), "Saved in the board's flash");
  assert.strictEqual(text(page.saveState(3, "the SD card and the board's flash")), "3 changes · Save writes them to the SD card and the board's flash");
  assert.match(page.saveState(1, "the board's flash"), /<span class="where">/);
});

test("web_107a_short_labels_under_headings", () => {
  const schema = data("schema.json"), b = data("board.json");
  const h = page.renderBoardForm(schema, b, data("status.json"), "web");
  const st = text(h.slice(h.indexOf("Static WiFi address") + 30));
  assert.match(st, /Address .*Netmask .*Gateway/);
  assert.doesNotMatch(st, /WiFi (address|netmask|gateway)/);
});

test("web_107b_enumerations_as_selects", () => {
  const schema = data("schema.json"), opt = {prefix: "b", ids: 8, lists: schema.lists};
  const fld = (t, k) => schema.fields.find((x) => x.t === t && x.k === k);
  // Speed grades: a select; a name in other case selects its entry.
  const sg = page.fieldHtml(fld("system", "speed-grade"), {v: '"turbomax"', e: '"turbomax"', src: "board"}, opt);
  assert.match(sg, /<select[^>]*data-f="system\.speed-grade"/);
  assert.match(sg, /<option selected value="TurboMax">TurboMax<\/option>/);
  assert.doesNotMatch(sg, /value="turbomax"/);
  // Bus width: numbers with names; unset, the effective value is selected
  // and listed once.
  const bw = page.fieldHtml(fld("system", "max-bus-width"), {v: null, e: "0", src: "default"}, opt);
  assert.match(bw, /<select[^>]*><option selected value="0">8-bit<\/option><option value="1">16-bit<\/option><\/select>/);
  assert.doesNotMatch(bw, /class="fld set"/);
  // Device types in words, the TOML value as the option's value.
  const ty = page.fieldHtml(Object.assign({}, fld("device", "type"), {t: "device.1"}), {v: null, e: '"fixed"', src: "defaults"}, opt);
  assert.match(ty, /<select[^>]*><option selected value="fixed">Hard disk<\/option><option value="removable">Removable disk<\/option>/);
  assert.strictEqual((ty.match(/Hard disk/g) || []).length, 1);
  // No preset: one "none" entry.
  const pr = page.fieldHtml(fld("system", "system"), {v: null, e: null, src: "default"}, opt);
  assert.match(pr, /<select[^>]*><option selected value="">none<\/option>/);
  assert.strictEqual((pr.match(/value=""/g) || []).length, 1);
  // On, off or auto.
  const ra = page.fieldHtml(fld("initiator", "use-read10"), {v: "true", e: "true", src: "device"}, opt);
  assert.match(ra, /<option selected value="true">on<\/option>/);
});

test("web_107b_eject_buttons_as_checkboxes", () => {
  const schema = data("schema.json"), opt = {prefix: "c1", ids: 8, lists: schema.lists};
  const f = Object.assign({}, schema.fields.find((x) => x.t === "device" && x.k === "eject-buttons"), {t: "device.1"});
  const h = page.fieldHtml(f, {v: "[2]", e: "[2]", src: "device"}, opt);
  assert.match(h, /data-nums="device\.1\.eject-buttons" value="1"> Button 1/);
  assert.match(h, /data-nums="device\.1\.eject-buttons" value="2" checked> Button 2/);
  assert.match(h, /title="The board's buttons that eject this device"/);
  // Inherited: dimmed, and unchecking all keeps an empty list.
  const inh = page.fieldHtml(f, {v: null, e: "[1]", src: "defaults", srcLabel: "from [defaults]"}, opt);
  assert.match(inh, /value="1" data-keep="1" checked/);
  assert.doesNotMatch(inh, /class="fld set"/);
});

test("web_104_presets_of_the_device_type", () => {
  const schema = data("schema.json");
  const fixed = page.presetOpt(schema, "fixed", {v: '"tz30"'});
  assert.deepStrictEqual([...fixed.lists.device], ["st32430n", "sasi", "xebec-s1410", "xebec-s1420", "omti-5000", "dtc-510", "sa1400", "wd1002-shd", "acb-4000"]);
  assert.strictEqual(fixed.marks.tz30, "not for a hard disk");
  const f = Object.assign({}, schema.fields.find((x) => x.t === "device" && x.k === "device"), {t: "device.0"});
  const h = page.fieldHtml(f, {v: '"tz30"', e: '"tz30"', src: "device"}, Object.assign({prefix: "c0", ids: 8}, fixed));
  assert.match(h, /<option selected value="tz30">tz30 \(not for a hard disk\)<\/option><option value="st32430n">/);
  assert.doesNotMatch(h, /tzk10/);
  assert.deepStrictEqual([...page.presetOpt(schema, "tape", null).lists.device], ["tdc3820", "tz30", "tzk10", "tlz04", "tz85", "tz86", "tz87"]);
  assert.strictEqual(page.presetOpt(schema, null, null).lists.device.length, 16);
});

test("web_150_web_153_id_never_blank", () => {
  const schema = data("schema.json"), b = JSON.parse(JSON.stringify(data("board.json")));
  const id = b.model.find((m) => m.k === "ramdisk.id");
  Object.assign(id, {v: null, e: null, src: "default"});
  const h = page.ramdiskSection(schema, b, data("status.json"));
  const sel = h.slice(h.indexOf('data-f="ramdisk.id"'), h.indexOf("</select>", h.indexOf('data-f="ramdisk.id"')));
  // The lowest ID the card leaves free is shown; no empty entry.
  assert.doesNotMatch(sel, /value=""/);
  assert.match(sel, /<option selected value="1">1<\/option>/);
  assert.match(sel, /value="0">0 \(used by the SD card\)/);
  const p = page.renderBoardForm(schema, b, data("status.json"), "passthrough");
  const ps = p.slice(p.indexOf('data-f="passthrough.id"'), p.indexOf("</select>", p.indexOf('data-f="passthrough.id"')));
  assert.doesNotMatch(ps, /value=""/);
  assert.match(ps, /<option selected value="1">1<\/option>/);
});

test("web_153_web_153a_passthrough_in_words", () => {
  const s = JSON.parse(JSON.stringify(data("status.json")));
  assert.strictEqual(page.passthroughView(s), "");
  assert.match(page.passthroughState(s), /^Not in effect now: passthrough is off\.$/);
  s.board.passthrough = {on: true, id: 1, ro: false};
  assert.strictEqual(page.passthroughState(s), "Not in effect now: the inserted card has image files.");
  s.targets = [{id: 1, device: "fixed", medium: {kind: "passthrough", ro: false}}];
  s.card.bytes = 31914983424;
  const v = text(page.passthroughView(s));
  assert.match(v, /Passthrough is in effect: the whole card, 29\.7 GiB, appears as a hard disk at ID 1\./);
  assert.match(v, /The host can write to the card; anything on it may be overwritten\./);
  assert.match(page.passthroughView(s), /href="#board\/passthrough"/);
  assert.match(page.passthroughState(s), /^In effect now: the whole card, 29\.7 GiB, appears as a hard disk at ID 1\.$/);
  const b = page.renderBoardForm(data("schema.json"), data("board.json"), s, "passthrough");
  assert.match(text(b), /Passthrough offers the whole SD card to the host as one SCSI hard disk/);
  assert.doesNotMatch(text(b), /does not apply/);
});

test("web_75_web_103a_devices_without_card", () => {
  const schema = data("schema.json"), s = JSON.parse(JSON.stringify(data("status-nocard.json")));
  s.targets = [{id: 4, device: "fixed", vendor: "SPORK", product: "RAMDISK", revision: "1", medium: {kind: "ram"}}];
  const c = page.noCardView(s);
  assert.strictEqual(c.model.devices.find((d) => d.id === 4).state, "ram");
  assert.strictEqual(page.cardSubtabs(schema, c, "4").includes("defaults"), false);
  const h = page.renderCardForm(schema, c, s, "4");
  assert.match(text(h), /ID 4 · defined on the board \(RAM disk\) · Hard disk, SPORK RAMDISK 1/);
  const u = text(page.renderCardForm(schema, Object.assign({}, c, {board: data("board.json")}), s, "2"));
  assert.match(u, /ID 2 · not used ?Devices from the card need an SD card\. ?Move the RAM disk here/);
});

const nativePlan = {to: "native", blocked: false, fingerprint: 2773926137, ini: true,
  renames: [["/HD0_512.hda", "/scsi0-fixed.hda"], ["/CD3_2048.iso", "/scsi3-cdrom.iso"]],
  devices: [{id: 0, before: {path: "/HD0_512.hda", type: "fixed", bs: 512}, after: {path: "/scsi0-fixed.hda", type: "fixed", bs: 512}},
    {id: 3, before: {path: "/CD3_2048.iso", type: "cdrom", bs: 2048}, after: {path: "/scsi3-cdrom.iso", type: "cdrom", bs: 2048}}],
  notes: [], quirks: [[0, ["apple", "no-unit-attention"]]], config: ""};
const compatPlan = {to: "compatible", blocked: false, fingerprint: 2266855158, ini: false,
  renames: [["/MacOS9.img", "/HD0-MacOS9.img"], ["/HD6.img", "/_HD6.img"]],
  devices: [{id: 0, before: {path: "/MacOS9.img", type: "fixed", bs: 512}, after: {path: "/HD0-MacOS9.img", type: "fixed", bs: 512}},
    {id: 2, before: {path: "/discs/a.iso", type: "cdrom", bs: 2048}, after: {path: "/discs/a.iso", type: "cdrom", bs: 2048}}],
  notes: [{w: "warning", kind: "kept-in-config", id: 2, path: "", other: "", text: "warning: ID 2: kept"},
    {w: "warning", kind: "kept-in-config", id: 2, path: "discs/a.iso", other: "", text: "warning: ID 2: kept (discs/a.iso)"},
    {w: "warning", kind: "hidden", id: 6, path: "/HD6.img", other: "/_HD6.img", text: "warning: ID 6: hidden"}],
  quirks: [[0, ["no-unit-attention", "reset-ascq"]], [1, ["no-unit-attention", "reset-ascq"]]], config: ""};

test("web_80_card_mode_in_the_status", () => {
  const s = JSON.parse(JSON.stringify(data("status.json")));
  s.config.mode = "native";
  assert.match(text(page.boardRows(s)), /Card configurationon the SD card · native mode ⚠ 1 problem/);
  s.config.mode = "compatible";
  assert.match(text(page.boardRows(s)), /on the SD card · compatible mode/);
});

test("web_144_web_106_card_mode_group", () => {
  const schema = data("schema.json"), c = Object.assign(data("card.json"), {text: "", readonly: false});
  const sys = page.renderCardForm(schema, c, null, "system");
  assert.match(text(sys), /^Card mode ?Compatible mode\. File names assign images to SCSI IDs, as on bluescsi\.ini cards; the card configuration adds settings, and the host quirks of those cards apply\. ?Convert to native mode…/);
  assert.match(sys, /data-convert="native"/);
  assert.doesNotMatch(sys, /data-k="system\.card-mode"/);
  assert.match(sys, /data-k="system\.scan"/);
  const n = JSON.parse(JSON.stringify(c));
  n.model.mode = "native";
  const nsys = page.renderCardForm(schema, n, null, "system");
  assert.match(text(nsys), /Native mode\. The card configuration assigns every device; file names carry no meaning, and the target follows the standards with the quirks chosen here\. ?Convert to compatible mode…/);
  assert.doesNotMatch(nsys, /data-k="system\.(scan|dirs)"/);
  // Device defaults only in compatible mode (WEB-105); Images after the IDs (WEB-164).
  assert.deepStrictEqual([...page.cardSubList(schema, n).map(([s]) => s).slice(0, 2)], ["images", "system"]);
  assert.deepStrictEqual([...page.cardSubList(schema, c).map(([s]) => s).slice(0, 3)], ["images", "defaults", "system"]);
  assert.strictEqual(page.renderCardForm(schema, n, null, "defaults"), "");
  assert.match(page.cardSubtabs(schema, c, "images"), /<span class="gap"><\/span><a href="#card\/images" data-sub="images" class="on ">Images<\/a>/);
  // With bluescsi.ini alone, the conversion to native mode is beside Convert (WEB-140).
  c.readonly = true;
  assert.match(page.renderCardForm(schema, c, null, "0"), /id="cConvert">Convert<\/button> <button data-convert="native">Convert to native mode…/);
});

test("web_105_defaults_in_native_mode", () => {
  const model = {set: [["system", "card-mode", '"native"', 2], ["defaults", "vendor", '"ACME"', 4], ["defaults", "quirks", '["apple"]', 5],
    ["device.1", "image", '"a.img"', 7], ["device.1", "quirks", '["vms"]', 8], ["device.3", "vendor", '"X"', 9], ["device.3.lun.1", "image", '"b.img"', 11]]};
  assert.deepStrictEqual([...page.defaultsOps(model, "copy")], ['set device.1 vendor "ACME"', 'set device.1 quirks ["apple", "vms"]',
    'set device.3 quirks ["apple"]', "drop defaults"]);
  assert.deepStrictEqual([...page.defaultsOps(model, "remove")], ["drop defaults"]);
  const m = [{sev: "w", line: 4, col: 1, t: "defaults", k: "vendor", m: "line 4: [defaults]: native card mode has no device defaults; the table is ignored (copy its keys into each device)"}];
  const h = page.messageList(m, false, true);
  assert.match(h, /data-defaults="copy">Copy into each device<\/button> <button class="link" data-defaults="remove">Remove/);
  // The message shows on the System sub-tab.
  const schema = data("schema.json"), c = Object.assign(data("card.json"), {text: "", readonly: false, messages: m});
  c.model.mode = "native";
  assert.strictEqual(page.cardFormWithMessages(schema, c, null, "system").loose.length, 1);
  assert.strictEqual(page.cardFormWithMessages(schema, c, null, "0").loose.length, 0);
});

test("web_145_conversion_dialog_to_native", () => {
  assert.strictEqual(page.convertQuery({to: "native"}), "to=native");
  // WEB-145: later pages of the plan add to the first.
  const first = {to: "native", renames: [["/a", "/b"]], devices: [], notes: [], quirks: [], next: 1};
  page.mergePlanPage(first, {renames: [], devices: [{id: 1}], notes: [{kind: "cue"}], quirks: [[0, ["x"]]], next: null});
  assert.deepStrictEqual(first.renames, [["/a", "/b"]]);
  assert.deepStrictEqual(first.devices, [{id: 1}]);
  assert.strictEqual(first.notes.length, 1);
  assert.strictEqual(first.next, null);
  assert.strictEqual(page.convertQuery({to: "compatible", keepProtocol: true, keep: ["/HD6.img"]}), "to=compatible&keep-protocol=1&keep=%2FHD6.img");
  const h = page.convertDialogHtml({to: "native", phase: "plan", plan: nativePlan});
  const t = text(h);
  assert.match(t, /^Convert to native mode ?Firmware that reads bluescsi\.ini does not find the renamed images by their names\. bluescsi\.ini stays on the card unchanged\./);
  assert.match(t, /Renames ?ID ?Name now ?New name ?0 ?HD0_512\.hda ?scsi0-fixed\.hda ?3 ?CD3_2048\.iso ?scsi3-cdrom\.iso/);
  assert.match(t, /Devices after the conversion ?0 ?Hard disk, scsi0-fixed\.hda, 512-byte blocks ?3 ?CD-ROM drive, scsi3-cdrom\.iso, 2,048-byte blocks/);
  assert.match(t, /Quirks written into the card configuration ?System: apple, no-unit-attention/);
  assert.match(h, /data-cv="run">Convert/);
  assert.doesNotMatch(h, /data-cv="run" disabled/);
  const blocked = Object.assign({}, nativePlan, {ini: false, blocked: true,
    notes: [{w: "conflict", kind: "collision", id: 1, path: "/a", other: "/b", text: "conflict: ID 1: the name is too long; shorten /a"}]});
  const b = page.convertDialogHtml({to: "native", phase: "plan", plan: blocked});
  assert.match(b, /data-cv="run" disabled/);
  assert.match(text(b), /Conflicts ?ID 1: the name is too long; shorten \/a/);
  assert.doesNotMatch(text(b), /bluescsi\.ini/);
  // Unsaved changes first (SCF-80), then the restart that converts
  // without cancel (SCF-85, PLT-057b), then the outcome.
  assert.match(text(page.convertDialogHtml({to: "native", phase: "unsaved", changes: 2})), /2 unsaved changes\. Save or discard them before the conversion\. Save and continue Discard and continue Cancel/);
  assert.match(text(page.convertDialogHtml({to: "native", phase: "loading"})), /The device restarts and computes the plan; nothing changes on the card yet/);
  const r = page.convertDialogHtml({to: "native", phase: "running", total: 7});
  assert.match(text(r), /The device restarts and converts the card: 7 files to rename\./);
  assert.doesNotMatch(r, /data-cv/);
  const d = page.convertDialogHtml({to: "native", phase: "done", outcome: "Converted to native mode: 7 files renamed"});
  assert.match(d, /<p class="ok">Converted to native mode: 7 files renamed<\/p>/);
  assert.match(page.convertDialogHtml({to: "native", phase: "done", outcome: "Not converted: renaming /a failed"}), /class="bad"/);
  assert.match(words(page.convertDialogHtml({to: "native", phase: "plan", plan: null, error: "a conversion journal is on the card"})), /a conversion journal is on the card Close/);
});

test("web_145_conversion_dialog_to_compatible", () => {
  const h = page.convertDialogHtml({to: "compatible", phase: "plan", plan: compatPlan, keepProtocol: true});
  const t = text(h);
  assert.match(t, /Renames ?ID ?Name now ?New name ?0 ?MacOS9\.img ?HD0-MacOS9\.img ?6 ?HD6\.img ?_HD6\.img/);
  assert.match(t, /Stays in the card configuration, file names cannot express it ?ID 2: its device table, discs\/a\.iso/);
  assert.match(t, /Files whose names would assign them ?HD6\.img becomes _HD6\.img keep its name/);
  assert.match(h, /data-keep="\/HD6\.img">/);
  assert.match(t, /Quirks that apply again in compatible mode ?IDs 0, 1: no-unit-attention, reset-ascq keep the current protocol behaviour/);
  assert.match(h, /data-keepproto="1" checked/);
  assert.doesNotMatch(t, /Warnings/);
  const kept = Object.assign({}, compatPlan, {notes: [{w: "warning", kind: "kept-name", id: 6, path: "/HD6.img", other: "", text: "x"}]});
  const k = page.convertDialogHtml({to: "compatible", phase: "plan", plan: kept});
  assert.match(text(k), /HD6\.img keeps its name and makes the device at ID 6 keep its name/);
  assert.match(k, /data-keep="\/HD6\.img" checked/);
  assert.deepStrictEqual([...page.quirkLines([[0, ["a"]], [3, ["a"]], [5, ["b"]], [6, []]], false)].map((x) => x[0]), ["IDs 0, 3", "ID 5"]);
});

test("web_146_journal_note", () => {
  const s = {config: {convert: {running: false, done: 0, total: 0, outcome: "", journal: false}}};
  assert.strictEqual(page.journalNote(s), "");
  s.config.convert = {journal: true, outcome: "Not converted, and undoing failed: renaming /HD1.hda failed: write error"};
  const h = page.journalNote(s);
  assert.match(text(h), /renaming \/HD1\.hda failed: write error File operations and conversions wait until the conversion is complete\. Try again/);
  assert.match(h, /id="cRetry"/);
});

test("web_104a_image_found_by_name_is_read_only", () => {
  const schema = data("schema.json"), c = Object.assign(data("card.json"), {text: "", readonly: false});
  const d = Object.assign({}, c.model.devices.find((x) => x.id === 0), {named: ["image", "type", "block-size"], image: "/images/HD0_1024.hda", block_size: 1024});
  const h = page.devicePanel(schema, c, d, 8, false, null);
  const img = h.slice(h.indexOf("<h3>Image</h3>"), h.indexOf("<h3>Identity</h3>"));
  assert.match(text(img), /Image images\/HD0_1024\.hda assigned by its file name/);
  assert.match(text(img), /ID 0 from the file name/);
  assert.match(text(img), /LUN 0 from the file name/);
  assert.match(text(img), /To change the assignment, rename the file in the Images sub-tab, or convert the card to native mode/);
  assert.match(img, /href="#card\/images\/images"/);
  assert.doesNotMatch(img, /data-imgsrc|data-pick/);
  assert.match(h, /data-k="device\.0\.type">[^]*?Hard disk <span class="src">from the file name/);
  assert.match(h, /data-k="device\.0\.block-size">[^]*?1,024 <span class="unit">bytes<\/span> <span class="src">from the file name/);
  assert.doesNotMatch(h, /data-f="device\.0\.(type|block-size)"/);
  assert.match(h, /data-f="device\.0\.vendor"/);
  // Native mode: the image-source menu, the type a field.
  const n = JSON.parse(JSON.stringify(c));
  n.model.mode = "native";
  const nd = Object.assign({}, d, {state: "configured", named: []});
  const nh = page.devicePanel(schema, n, nd, 8, false, null);
  assert.match(nh, /data-imgsrc="device\.0"/);
  assert.match(nh, /data-f="device\.0\.type"/);
});

test("web_104c_luns", () => {
  const schema = data("schema.json"), c = Object.assign(data("card.json"), {text: "", readonly: false});
  c.model.set = c.model.set.concat([["device.1.lun.2", "image", '"cd/extra.iso"', 40]]);
  const d = Object.assign({}, c.model.devices.find((x) => x.id === 1), {luns: [2]});
  const row = page.lunRow(d, 0, [1]);
  assert.match(text(row), /^LUN 0LUN 1 · not servedLUN 2 · not servedAdd LUN$/);
  assert.match(row, /<a href="#card\/1" class="on">LUN 0<\/a>/);
  assert.match(row, /<a href="#card\/1\/lun\/2">/);
  assert.strictEqual(page.nextLun(d, []), 1);
  assert.strictEqual(page.nextLun(d, [1]), 3);
  assert.strictEqual(page.nextLun({luns: [1, 2, 3, 4, 5, 6, 7]}, []), null);
  const h = page.devicePanel(schema, Object.assign({}, c, {lun: 2}), d, 8, false, null);
  assert.match(text(h), /Configured, not served \(the log of the last load gives the reason\)\. The host sees no device at this LUN\. ?Remove LUN 2/);
  // A served LUN (SCF-71): its image, no "not served" mark.
  const st = {luns: [{id: 1, lun: 2, path: "/cd/extra.iso"}]};
  assert.match(text(page.lunRow(d, 0, [1], st)), /^LUN 0LUN 1 · not servedLUN 2Add LUN$/);
  const hs = page.devicePanel(schema, Object.assign({}, c, {lun: 2}), d, 8, false, st);
  assert.match(text(hs), /Served: \/?cd\/extra\.iso\. ?Remove LUN 2/);
  assert.doesNotMatch(text(hs), /not served/);
  assert.match(h, /data-droplun="1\/2"/);
  assert.match(h, /data-imgsrc="device\.1\.lun\.2"/);
  assert.match(h, /data-f="device\.1\.lun\.2\.image" value="cd\/extra\.iso"/);
  assert.doesNotMatch(h, /data-pick=/);
  assert.doesNotMatch(h, /max-sync-speed|class="quirks"/);
  const p = page.devicePanel(schema, Object.assign({}, c, {lun: 1}), d, 8, false, null);
  assert.match(text(p), /The table \[device\.1\.lun\.1\] is written with its first setting/);
});

const entries = [
  {n: "TP4.tap", d: false, s: 157286400, ro: false, h: false, prot: false, part: false, resume: false, open: 4, uses: ["ID 4 · by its name · open"]},
  {n: "images", d: true, s: 0, ro: false, h: false, prot: false, part: false, resume: false, open: null, uses: []},
  {n: "boot.rom", d: false, s: 65536, ro: false, h: false, prot: false, part: false, resume: false, open: null, uses: []},
  {n: "log.txt", d: false, s: 337, ro: false, h: false, prot: true, part: false, resume: false, open: null, uses: []},
  {n: "big.img.part", d: false, s: 1024, ro: false, h: false, prot: false, part: true, resume: false, open: null, uses: []},
  {n: "Archive", d: true, s: 0, ro: false, h: true, prot: false, part: false, resume: false, open: null, uses: ["ID 5 · image directory"]},
  {n: "a.iso", d: false, s: 629145600, ro: true, h: false, prot: false, part: false, resume: false, open: null, uses: ["ID 2 · list, 1 of 2", "ID 3 LUN 1 · not served"]},
];

test("web_104d_image_menu_marks_other_ids", () => {
  const list = [{p: "scsi1-fixed.hda", t: "fixed"}, {p: "boot.vhd", t: "fixed"}];
  const used = {"scsi1-fixed.hda": 1, "boot.vhd": 0};
  const m = page.imageMenu(list, "fixed", used, 0);
  assert.strictEqual(JSON.stringify(m.find((e) => e[0] === "scsi1-fixed.hda").slice(1)), '["scsi1-fixed.hda (in use by ID 1)",true]');
  assert.strictEqual(JSON.stringify(m.find((e) => e[0] === "boot.vhd").slice(1)), '["boot.vhd",false]');
  const model = {set: [["device.1", "image", '"/scsi1-fixed.hda"', 3]], devices: []};
  assert.strictEqual(page.usedPaths(model)["scsi1-fixed.hda"], 1);
});

test("web_103_usb_link_off_says_why", () => {
  const schema = data("schema.json"), b = data("board.json");
  const h = text(page.renderBoardForm(schema, b, {region: {now: "wifi", usb_off: "WiFi is in use"}}, "web"));
  assert.match(h, /The USB network link is off: WiFi is in use\. It starts when no WiFi network is set\./);
  assert.doesNotMatch(text(page.renderBoardForm(schema, b, {region: {now: "usb", usb_off: null}}, "web")), /is off/);
});

test("plt_001a_firmware_name", () => {
  assert.strictEqual(page.fwName({version: "0.2.0", commit: "abc"}), "firmware 0.2.0");
  assert.strictEqual(page.fwName({version: "dev-6018bda298"}), "development build 6018bda298");
  assert.strictEqual(page.fwName({version: "dev-6018bda298-dirty"}), "development build 6018bda298 with uncommitted changes");
});

// The labels of the bar's actions that are on for the entry `e` alone.
const barActs = (e, o, dir) => [...page.fileBarHtml([e], dir || "", o).matchAll(/<(?:button data-fa|a class="btn")[^>]*>([^<]*)</g)].map((m) => m[1]);
const OVL = ["Discard overlay…", "Consolidate into the image…", "Consolidate into a new file…"];

test("web_175_dsk_112_an_image_with_an_overlay_file", () => {
  const ents = [{n: "HD4.hda", s: 1 << 26, open: 4, uses: ["ID 4 · by its name · open"]}, {n: "HD4.hda.ovl", s: 2242048, open: null, uses: []},
    {n: "HD5.hda", s: 1 << 20, open: null, uses: []}, {n: "hd5.HDA.OVL", s: 1 << 20, open: null, uses: []}, {n: "HD6.hda", s: 512, open: null, uses: []}];
  const st = {overlays: [{id: 4, lun: 0, blocks: 2054}]};
  const rows = page.filesHtml({dir: "", entries: ents, size: 1 << 30, free: 1 << 29}, {mode: "compatible", status: st}).split("<tr>").slice(2);
  assert.match(words(rows[0]), /^HD4\.hda Overlay active · 2,054 blocks 64 MiB ID 4/);
  assert.match(words(rows[2]), /^HD5\.hda Overlay active · not served 1 MiB/);
  const has = (n) => ents.some((e) => e.n.toLowerCase() === (n + ".ovl").toLowerCase());
  assert.deepStrictEqual(barActs(ents[0], {mode: "compatible", ovl: has}).slice(-3), OVL);
  assert.deepStrictEqual(barActs(ents[4], {mode: "compatible", ovl: has}), ["Download", "Rename…", "Delete…", "Rename for ID…"]);
  assert.doesNotMatch(rows[1], /Overlay active/);
  assert.doesNotMatch(rows[4], /Overlay active/);
  assert.strictEqual(page.mergedName("HD4.vhd"), "merged-HD4.vhd");
  const d = text(page.fileDialogHtml({kind: "ovlcopy", p: "HD4.hda"}, {mode: "compatible"}));
  assert.match(d, /Consolidate HD4\.hda into a new file/);
  assert.match(page.fileDialogHtml({kind: "ovlcopy", p: "HD4.hda"}, {mode: "compatible"}), /value="merged-HD4\.hda"/);
});

test("cfg_091_web_164_web_104d_name_order", () => {
  const names = ["10-c.iso", "2-b.iso", "1-A.iso", "01-z.iso", "IMG10", "img2", "a1", "a01", "b"];
  assert.deepStrictEqual(names.slice().sort(page.nameCmp), ["1-A.iso", "01-z.iso", "2-b.iso", "10-c.iso", "a01", "a1", "b", "img2", "IMG10"]);
  const e = (n, d) => ({n, d});
  assert.deepStrictEqual(page.sortEntries([e("disk10.hda", false), e("CD2", true), e("disk9.hda", false), e("CD10", true)]).map((x) => x.n),
    ["CD2", "CD10", "disk9.hda", "disk10.hda"]);
});

test("web_164_web_165_folder_list", () => {
  assert.deepStrictEqual([...page.sortEntries(entries)].map((e) => e.n), ["Archive", "images", "a.iso", "big.img.part", "boot.rom", "log.txt", "TP4.tap"]);
  const v = {dir: "discs/old", hidden: true, entries, size: 31902400512, free: 29674831872};
  const h = page.filesHtml(v, {mode: "compatible", base: ""});
  const t = text(h);
  assert.match(t, /^SD card \/ discs \/ old ?27\.6 GiB free of 29\.7 GiB Upload files… New folder… Create blank image… Show hidden files/);
  assert.match(h, /<a href="#card\/images">SD card<\/a> <span class="dim">\/<\/span> <a href="#card\/images\/discs">discs<\/a> <span class="dim">\/<\/span> <b>old<\/b>/);
  assert.match(h, /id="fHidden" checked/);
  const rows = h.split("<tr>").slice(2);
  assert.match(words(rows[0]), /^Archive\/ hidden folder ID 5 · image directory$/);
  assert.match(rows[0], /href="#card\/images\/discs\/old\/Archive"/);
  assert.match(words(rows[2]), /^a\.iso read-only 600 MiB ID 2 · list, 1 of 2 ID 3 LUN 1 · not served$/);
  assert.match(words(rows[3]), /^big\.img\.part incomplete upload 1 KiB –$/);
  assert.match(words(rows[5]), /^log\.txt 337 bytes –$/);
  // WEB-171f: the bar has the actions; those that don't apply are off.
  assert.match(t, /All ?Download ?Rename… ?Delete… ?Rename for ID… ?Nothing selected/);
  assert.match(h, /<button disabled title="Choose a file first">Delete…/);
  const e = page.sortEntries(entries), compat = {mode: "compatible", base: ""}, native = {mode: "native", base: "http://10.83.0.1"};
  assert.deepStrictEqual(barActs(e[0], compat), ["Rename…", "Delete…"]);
  assert.deepStrictEqual(barActs(e[2], compat), ["Download", "Rename…", "Delete…", "Rename for ID…"]);
  assert.deepStrictEqual(barActs(e[3], compat), ["Delete…", "Upload again"]);
  assert.deepStrictEqual(barActs(e[5], compat), ["Download"]);
  assert.match(page.fileBarHtml([e[6]], "discs/old", compat), /href="\/api\/files\/download\?path=discs%2Fold%2FTP4\.tap"[^>]* data-open="4">Download<\/a>/);
  // Native mode: "Use at ID…" and the ROM drive (WEB-166).
  assert.deepStrictEqual(barActs(e[0], native), ["Rename…", "Delete…", "Use at ID…"]);
  assert.deepStrictEqual(barActs(e[4], native), ["Download", "Rename…", "Delete…", "Use at ID…", "Program into ROM drive…"]);
  assert.match(page.fileBarHtml([e[2]], "", native), /href="http:\/\/10\.83\.0\.1\/api\/files\/download/);
  assert.match(text(page.filesHtml({dir: "", entries: [], size: 1 << 30, free: null}, {})), /^SD card ?free space: counting… of 1 GiB.*This folder is empty\./);
  assert.match(text(page.filesHtml({dir: "", entries: null, error: "no such folder"}, {})), /no such folder/);
});

test("web_167_web_170_transfers_in_words", () => {
  const t = {path: "disks/HD5.img", size: 10485760, received: 2097152, b0: 0, t0: 0, state: "sending"};
  assert.match(text(page.transferText(t, 2000)), /^HD5\.img: ?20 %(100 %)? ?2\.00 of 10\.00 MiB(10\.00 of 10\.00 MiB)? ?1\.00 MiB\/s(1023\.9 KiB\/s)? ?8 s left(60 min left)?$/);
  // WEB-167: the figures keep their width while the values change.
  const amt = (r) => /<span class="xf xa"><span>([^<]*)</.exec(page.transferText(Object.assign({}, t, {received: r}), 2000))[1];
  assert.strictEqual(amt(1048576).length, amt(9 * 1048576).length);
  assert.match(text(page.transferText(Object.assign({}, t, {state: "queued"}), 0)), /HD5\.img: waiting/);
  assert.match(text(page.transferText(Object.assign({}, t, {state: "done"}), 0)), /HD5\.img: uploaded, 10 MiB/);
  assert.match(text(page.transferText(Object.assign({}, t, {state: "failed", error: "the SD card has not enough free space"}), 0)), /not enough free space/);
});

test("web_166_scf_88_names_for_an_id", () => {
  // Steps 1 and 2 of SCF-83.
  assert.strictEqual(page.nativeBase("HD10_512"), "");
  assert.strictEqual(page.nativeBase("HD1-MacOS9_512"), "MacOS9");
  assert.strictEqual(page.nativeBase("HDfoo"), "foo");
  assert.strictEqual(page.nativeBase("TP0 - tape 01"), "tape 01");
  assert.strictEqual(page.nativeBase("scratch"), "scratch");
  // The examples of SCF-88.
  assert.strictEqual(page.compatName(1, "fixed", "", "MacOS9.img"), "HD1-MacOS9.img");
  assert.strictEqual(page.compatName(1, "fixed", "", "scsi1-fixed.hda"), "HD1.hda");
  assert.strictEqual(page.compatName(10, "cdrom", 2048, "a.iso"), "CDA-a.iso");
  assert.strictEqual(page.compatName(3, "fixed", 1024, "HD1_512.hda"), "HD3_1024.hda");
  assert.strictEqual(page.compatName(2, "fixed", "", "my_disk.img"), "HD2_512-my_disk.img");
  assert.strictEqual(page.typeFor("x.iso"), "cdrom");
  assert.strictEqual(page.typeFor("x.tap"), "tape");
  assert.strictEqual(page.typeFor("x.img"), "fixed");
});

test("web_166_use_at_id", () => {
  const model = {set: [["device.2", "type", '"cdrom"', 3], ["device.2", "images", '["a.iso"]', 4], ["device.4", "image", '"x.img"', 6]]};
  assert.deepStrictEqual([...page.useOps(model, 2, 0, "discs/b.iso", "list", false)], ['set device.2 images ["a.iso", "discs/b.iso"]']);
  assert.deepStrictEqual([...page.useOps(model, 2, 0, "discs/b.iso", "image", false)], ["unset device.2 images", 'set device.2 image "discs/b.iso"']);
  assert.deepStrictEqual([...page.useOps(model, 4, 0, "cds", "dir", true)], ["unset device.4 image", 'set device.4 image-dir "cds"', 'set device.4 type "fixed"']);
  assert.deepStrictEqual([...page.useOps(model, 6, 0, "a.iso", "image", false)], ['set device.6 image "a.iso"', 'set device.6 type "cdrom"']);
  assert.deepStrictEqual([...page.useOps(model, 2, 1, "c.iso", "image", false)], ['set device.2.lun.1 image "c.iso"']);
  const d = page.fileDialogHtml({kind: "use", p: "discs/b.iso", e: {n: "b.iso", d: false}}, {mode: "native", ids: 8});
  assert.match(text(d), /Use b\.iso at an ID.*As the image Added to the list Cancel/);
  assert.match(d, /<option value="7">ID 7<\/option>/);
  assert.match(d, /<option value="1">LUN 1<\/option>/);
  const r = page.fileDialogHtml({kind: "renameid", p: "MacOS9.img", e: {n: "MacOS9.img"}, id: 1, type: "fixed"}, {mode: "compatible", ids: 8});
  assert.match(r, /id="fNew">HD1-MacOS9\.img<\/span> <span class="src">the name implies Hard disk, ID 1/);
});

test("web_162_web_171_rename_delete_and_folders", () => {
  const r = page.fileDialogHtml({kind: "rename", p: "x/HD3.img", e: entries[6]}, {mode: "compatible"});
  assert.match(r, /id="fTo" value="HD3\.img"/);
  assert.match(r, /id="fHint">the name implies Hard disk, ID 3</);
  assert.match(text(r), /The card configuration names it; its references follow the new name/);
  assert.doesNotMatch(page.fileDialogHtml({kind: "rename", p: "HD3.img", e: {n: "HD3.img", uses: []}}, {mode: "native"}), /fHint|names it/);
  assert.strictEqual(page.deleteQuestion("a.iso", entries[6], null), "Delete a.iso?\n\nIt is used: ID 2 · list, 1 of 2; ID 3 LUN 1 · not served.\n\nIts references in the card configuration are removed with it.");
  assert.strictEqual(page.deleteQuestion("Archive", {d: true, uses: []}, {files: 3, bytes: 3145728}), "Delete the folder Archive?\n\nIt holds 3 files, 3 MiB.");
  assert.match(text(page.fileDialogHtml({kind: "mkdir"}, {dir: "discs"})), /New folder in \/discs ?Name ?Make folder Cancel/);
});

test("web_165_after_save_marks", () => {
  assert.deepStrictEqual([...page.tomlPaths('["a.iso", { path = \'b\\c.bin\', block-size = 2352 }, "x\\"y.iso"]')], ["a.iso", "b\\c.bin", 'x"y.iso']);
  const saved = [["device.2", "images", '["discs/a.iso", "discs/b.iso"]', 3], ["device.3", "image", '"/HD3.img"', 5],
    ["device.4.lun.1", "image", '"discs/b.iso"', 8], ["device.5", "image-dir", '"games"', 9]];
  const work = [["device.2", "images", '["discs/c.iso", "discs/a.iso", "discs/b.iso"]', 3], ["device.6", "image", '"hd3.img"', 5],
    ["device.5", "image-dir", '"games"', 9]];
  const u = (set, p) => [...page.configUses(set, p).values()];
  assert.deepStrictEqual(u(saved, "discs/b.iso"), ["ID 2 · list, 2 of 2", "ID 4 LUN 1 · not served"]);
  assert.deepStrictEqual(u(saved, "HD3.img"), ["ID 3 · image"]);
  assert.deepStrictEqual(u(saved, "games"), ["ID 5 · image directory"]);
  const pend = (p) => ({saved: page.configUses(saved, p), work: page.configUses(work, p)});
  // A role that changes shows in its new words; a removed use is struck
  // through; an added one is marked.
  const b = page.usesHtml(["ID 2 · list, 2 of 2 · open", "ID 4 LUN 1 · not served"], pend("discs/b.iso"));
  assert.strictEqual(words(b), "<s>ID 4 LUN 1 · not served</s> removed on save ID 2 · list, 3 of 3 after save".replace(/<\/?s>/g, ""));
  assert.match(b, /<s>ID 4 LUN 1 · not served<\/s> <span class="pill">removed on save<\/span>/);
  const h = page.usesHtml(["ID 3 · image"], pend("HD3.img"));
  assert.match(h, /<s>ID 3 · image<\/s>.*ID 6 · image <span class="pill">after save<\/span>/);
  assert.strictEqual(page.usesHtml(["ID 5 · image directory"], pend("games")), '<span class="ln">ID 5 · image directory</span>');
  assert.strictEqual(page.usesHtml([], null), '<span class="dim">–</span>');
  // The folder list shows the marks the page computes.
  const row = page.fileRow({n: "c.iso", s: 1, uses: []}, "discs", {mode: "native", pend});
  assert.match(text(row), /ID 2 · list, 1 of 3 after save/);
});

test("web_104a_assign_by_its_name_in_the_picker", () => {
  const dev = {id: 3, type: "fixed", block_size: 512, mode: "compatible"};
  assert.strictEqual(page.assignName({p: "MacOS9.img"}, dev), "HD3-MacOS9.img");
  assert.strictEqual(page.assignName({p: "disks/HD1_512.hda", id: 1, t: "fixed", bs: 512}, dev), "disks/HD3.hda");
  // Already assigned to this ID, at a LUN, in native mode, in an image
  // directory and for folders it is not offered.
  assert.strictEqual(page.assignName({p: "HD3.img", id: 3, t: "fixed"}, dev), null);
  assert.strictEqual(page.assignName({p: "a.img"}, dev, {lun: 1}), null);
  assert.strictEqual(page.assignName({p: "a.img"}, Object.assign({}, dev, {mode: "native"})), null);
  assert.strictEqual(page.assignName({p: "games/a.img"}, dev, {imageDirs: ["/games"]}), null);
  assert.strictEqual(page.assignName({p: "disks", d: true}, dev), null);
  const cd = {id: 10, type: "cdrom", block_size: 2048, mode: "compatible"};
  const h = page.pickerHtml([{p: "cd/a.iso", s: 1, d: false}], cd, false, {});
  assert.match(h, /data-pname="cd\/a\.iso" data-to="cd\/CDA-a\.iso"/);
  assert.match(text(h), /assign by its name→ CDA-a\.iso/);
  assert.doesNotMatch(page.pickerHtml([{p: "cd/a.iso", s: 1, d: false}], cd, false, {}, null, {lun: 2}), /data-pname/);
});

test("web_104c_add_lun_shows_the_lun_at_once", () => {
  const d = {id: 3, luns: [2]};
  assert.strictEqual(page.nextLun(d, [1]), 3);
  assert.match(text(page.lunRow(d, 1, [1])), /LUN 0 ?LUN 1 · not served ?LUN 2 · not served ?Add LUN/);
});

test("web_163_blank_image_in_the_folder_shown", () => {
  const b = page.fileDialogHtml({kind: "blank"}, {dir: "discs", mode: "compatible", state: {free: 1 << 30}});
  assert.match(text(b), /^New blank image in \/discs ?1 GiB free/);
  assert.match(b, /id="nName" value=""/);
  assert.match(b, /id="nCreate"/);
  assert.strictEqual(page.suggestedName({id: 2, type: "cdrom", block_size: 2048}, "native"), "scsi2-cdrom.img");
  assert.match(page.blankHtml({id: 2, type: "fixed", block_size: 512}, null, {mode: "native"}), /value="scsi2-fixed\.img"[^]*id="nHint"><\/span>/);
  const done = page.blankHtml(null, {create: {path: "discs/new.img", size: 1000, done: 1000, state: "done"}}, {dir: "discs"});
  assert.match(text(done), /discs\/new\.img: written/);
  assert.doesNotMatch(done, /use for ID/);
});

test("web_104_web_104d_web_107_device_first_image_menu_derived_values", () => {
  const schema = data("schema.json"), c = Object.assign(data("card.json"), {text: "", readonly: false});
  c.images = [{p: "cd/a.iso", s: 1, d: false}, {p: "cd/b.iso", s: 1, d: false}, {p: "HD5.hda", s: 1, d: false}, {p: "x.cue", s: 1, d: false},
    {p: "games", s: 0, d: true}, {p: "games/c.iso", s: 1, d: false}];
  const d = c.model.devices.find((x) => x.id === 1);
  const h = page.devicePanel(schema, c, d, 8, false, null);
  // The Device group comes first, then the Image group (WEB-104).
  assert.ok(h.indexOf("<h3>Device</h3>") < h.indexOf("<h3>Image</h3>") && h.indexOf("<h3>Image</h3>") < h.indexOf("<h3>Identity</h3>"));
  // One image is a select of the files that fit a CD-ROM drive, a group per folder (WEB-104d).
  const menu = h.slice(h.indexOf('<select class="w-l" id="f-c1device.1-image"'));
  assert.match(menu, /^<select[^>]*data-f="device\.1\.image"><optgroup label="cd"><option selected value="cd\/a\.iso">a\.iso<\/option><option value="cd\/b\.iso">b\.iso/);
  assert.match(menu, /<optgroup label="\/"><option value="x\.cue">x\.cue<\/option><option value="games">games\/<\/option><\/optgroup><optgroup label="games"><option value="games\/c\.iso">/);
  assert.doesNotMatch(menu.slice(0, menu.indexOf("</select>")), /HD5/);
  assert.doesNotMatch(h, /data-pick=|Pick an image/);
  // Fields without a value of their own show the value in effect (WEB-107).
  assert.match(h, /data-f="device\.1\.vendor" value="" placeholder="LAB"/);
  assert.match(h, /data-f="device\.1\.product" value="" placeholder="CDROM"/);
  assert.match(h, /data-f="device\.1\.max-sync-speed" value="" placeholder="20"/);
  assert.match(h, /data-f="device\.1\.serial" value="" placeholder="none"/);
  // A hard disk lists no CD images; its geometry comes from the model.
  const d0 = Object.assign({}, c.model.devices.find((x) => x.id === 2), {state: "configured", eff: [["sectors-per-track", "32", "image"]]});
  const h0 = page.devicePanel(schema, c, d0, 8, false, null);
  assert.match(h0, /data-f="device\.2\.sectors-per-track" value="" placeholder="32"/);
  assert.match(h0, /Value from the image/);
  assert.match(h0, /data-f="device\.2\.heads-per-cylinder" value="" placeholder="by capacity"/);
});

test("scf_15_web_104f_an_id_off_the_bus", () => {
  const schema = data("schema.json"), c0 = Object.assign(data("card.json"), {text: "", readonly: false});
  const c = Object.assign({}, c0, {model: Object.assign({}, c0.model, {mode: "native"})});
  // Native mode: the switch in the status line, on for a device on the bus.
  const d = c.model.devices.find((x) => x.id === 1);
  assert.match(page.devicePanel(schema, c, d, 8, false, null), /data-dev="1" checked> Device enabled/);
  // Off: the device it would be, the switch off, its settings kept.
  const off = Object.assign({}, d, {state: "off", image: "cd/a.iso"});
  const h = page.devicePanel(schema, c, off, 8, false, null);
  assert.match(text(h), /ID 1 · off the bus · CD-ROM drive, .*a\.iso Device enabled/);
  assert.match(h, /data-dev="1"> Device enabled/);
  assert.match(h, /data-f="device\.1\.vendor"/);
  // Unused: the switch off and no device settings.
  const u = page.devicePanel(schema, c, Object.assign({}, d, {state: "unused"}), 8, false, null);
  assert.match(u, /data-dev="1"> Device enabled/);
  assert.match(text(u), /ID 1 · not used.*Check “Device enabled” to put a device at this ID/);
  assert.doesNotMatch(u, /data-f="device\.1\.(vendor|type|image)"|<h3>/);
  // Compatible mode: the file names decide, no switch; an unused ID has
  // the image menu and the name that would put a disk there.
  assert.doesNotMatch(page.devicePanel(schema, c0, d, 8, false, null), /Device enabled|data-dev=/);
  assert.doesNotMatch(page.devicePanel(schema, c0, off, 8, false, null), /Device enabled|data-dev=/);
  const uc = page.devicePanel(schema, c0, Object.assign({}, d, {state: "unused"}), 8, false, null);
  assert.doesNotMatch(uc, /Device enabled|data-f="device\.1\.(vendor|type)"|<h3>(Device|Identity)/);
  assert.match(text(uc), /Name an image for this ID to put a device here, for example “HD1-disk\.hda” in the Images sub-tab/);
  assert.match(uc, /<h3>Image<\/h3>/);
  // The status table lists it in ID order; the SCSI IDs name it.
  const s = JSON.parse(JSON.stringify(data("status.json")));
  s.load = Object.assign({}, s.load, {off: [{id: 2, device: "tape", path: "/TP2.tap"}]});
  const rows = text(page.deviceRows(s));
  assert.match(rows, / 2 Tape drive off the bus · \/TP2\.tap 3 CD-ROM/);
  assert.match(text(page.boardRows(s)), /2 off the bus/);
});

// The status of a board with the update fields (WEB-172).
function fwStatus(version, check) {
  const s = JSON.parse(JSON.stringify(data("status.json")));
  s.firmware = {version, commit: "abc"};
  s.chip = "RP2040";
  s.update = {check, feed: "https://updates.example.org/scsi-spork/releases.json", id: check ? "0123456789abcdef" : "", family: "v2", chip: "rp2040"};
  return s;
}
const FEED = {releases: [
  {version: "0.1.5", date: "2026-12-10", prerelease: false, notes: ["Log rotation"], images: {rp2040: {url: "a.bin", size: 10, sha256: "x"}}},
  {version: "0.2.0-rc1", date: "2026-12-20", prerelease: true, notes: ["New page"], images: {rp2040: {url: "b.bin", size: 10, sha256: "y"}}},
  {version: "0.1.3", date: "2026-12-01", notes: ["Older"], images: {rp2040: {url: "c.bin", size: 10, sha256: "z"}}},
  {version: "0.1.6", date: "2026-12-11", notes: ["Only the RP2350"], images: {rp2350: {url: "d.bin", size: 10, sha256: "w"}}},
]};

test("web_172_release_notes_by_group", () => {
  const r = {version: "0.2.0", summary: "Tapes get faster.", notes: ["a", "b"],
    sections: [{title: "New", notes: ["`density` sets <the> density."]}, {title: "Fixed", notes: ["Rewind works."]}]};
  const h = page.releaseNotes(r);
  assert.match(words(h), /^Tapes get faster\. New density sets &lt;the&gt; density\. Fixed Rewind works\.$/);
  assert.match(h, /<code>density<\/code> sets &lt;the&gt;/);
  // A release without groups shows its flat list.
  assert.strictEqual(page.releaseNotes({notes: ["Older"]}), "<ul><li>Older</li></ul>");
  assert.strictEqual(page.releaseNotes({}), "");
});

test("web_172k_rp2350_links_the_release_page", () => {
  const s = fwStatus("0.1.4", true);
  s.chip = "RP2350";
  s.update.chip = "rp2350"; s.update.install = false;
  const feed = {releases: [{version: "0.1.6", date: "2026-12-11", notes: ["Faster tapes"], page: "https://github.com/hanshuebner/scsi-spork/releases/tag/v0.1.6",
    images: {rp2350: {url: "d.bin", size: 10, sha256: "w"}}}]};
  const html = page.fwPanel(s, {feed, error: "", others: false, task: null});
  assert.match(html, /href="https:\/\/github\.com\/hanshuebner\/scsi-spork\/releases\/tag\/v0\.1\.6"/);
  assert.match(words(html), /installs firmware over USB: download the release's \.uf2 for the RP2350/);
  assert.doesNotMatch(html, /data-fwi|fwPick|Install from a file/);
  // The RP2040 keeps its buttons.
  assert.match(page.fwPanel(fwStatus("0.1.4", true), {feed: FEED, error: "", others: false, task: null}), /data-fwi="n0"[\s\S]*fwPick/);
});

test("web_172c_question_names_the_led_or_the_page", () => {
  assert.match(page.installQuestion("0.1.5", false, {wifi: {module: false}}), /while the status LED flashes fast\.$/);
  assert.match(page.installQuestion("0.1.5", false, {wifi: {module: true}}), /until this page reports the board back\.$/);
  assert.match(page.installQuestion("0.1.5", true, {wifi: {module: true}}), /back\. This image is not a signed release\.$/);
});

test("web_62_fallback_address_of_the_link_the_page_came_over", () => {
  const {linkIp} = page;
  assert.strictEqual(linkIp({via: "wifi", wifi: {ip: "10.99.0.2"}, network: {ip: "0.0.0.0"}}), "10.99.0.2");
  assert.strictEqual(linkIp({via: "usb", wifi: {ip: "10.99.0.2"}, network: {ip: "10.83.0.1"}}), "10.83.0.1");
  assert.strictEqual(linkIp({via: "wifi", wifi: {ip: "0.0.0.0"}, network: {ip: "10.83.0.1"}}), null);
  assert.strictEqual(linkIp({via: "usb", network: {ip: "0.0.0.0"}}), null);
});

test("web_172_releases_newer_than_the_running_one", () => {
  assert.ok(page.verCmp("0.2.0", "0.2.0-rc1") > 0 && page.verCmp("0.1.10", "0.1.9") > 0 && page.verCmp("0.1.4", "0.1.4") === 0);
  const r = page.fwReleases(FEED, fwStatus("0.1.4", true));
  assert.deepStrictEqual(r.newer.map((x) => x.version), ["0.2.0-rc1", "0.1.5"]);
  assert.deepStrictEqual(r.rest.map((x) => x.version), ["0.1.3"]);
  // A development build lists every release of its chip.
  assert.deepStrictEqual(page.fwReleases(FEED, fwStatus("dev-0123456789", true)).newer.map((x) => x.version), ["0.2.0-rc1", "0.1.5", "0.1.3"]);
  const h = page.fwPanel(fwStatus("0.1.4", true), {feed: FEED, others: false});
  const w = words(h);
  assert.match(w, /0\.2\.0-rc1 2026-12-20 prerelease Install 0\.2\.0-rc1 New page/);
  assert.match(w, /0\.1\.5 2026-12-10 Install Log rotation/);
  assert.match(w, /Show other versions/);
  assert.doesNotMatch(w, /Only the RP2350|Older/);
  assert.match(words(page.fwPanel(fwStatus("0.1.4", true), {feed: FEED, others: true})), /0\.1\.3 .*Install Older/);
  assert.match(words(page.fwPanel(fwStatus("dev-0123456789", true), {feed: FEED})), /This is a development build; any release replaces it/);
});

test("web_172a_web_172g_no_server_and_no_card", () => {
  const s = fwStatus("0.1.4", true);
  assert.match(words(page.fwPanel(s, {error: "The update server is not reachable from this computer"})),
    /The update server is not reachable from this computer\..*Install from a file/);
  s.card = {present: false};
  const h = page.fwPanel(s, {feed: FEED});
  assert.match(words(h), /The update needs an SD card with room for the image/);
  assert.match(h, /data-fwi="n0" disabled/);
});

test("web_172i_web_172j_opt_in_text_and_board_number", () => {
  const on = words(page.fwPanel(fwStatus("0.1.4", true), {feed: FEED}));
  assert.match(on, /asks the update server \(updates\.example\.org\).*without a deletion date.*Privacy statement/);
  assert.match(on, /Board number 0123456789abcdef/);
  // With the check off: the running version and the file alone.
  const off = words(page.fwPanel(fwStatus("0.1.4", false), {feed: FEED}));
  assert.doesNotMatch(off, /Board number|Releases|0\.1\.5/);
  assert.match(off, /Install from a file/);
  // The feed request carries version, chip, family and board number only.
  const u = new URL(page.feedUrl(fwStatus("0.1.4", true)));
  assert.deepStrictEqual([...u.searchParams.keys()], ["v", "chip", "board", "id"]);
  assert.strictEqual(u.searchParams.get("id"), "0123456789abcdef");
});

test("web_172b_status_names_the_newer_release", () => {
  const s = fwStatus("0.1.4", true);
  page.fw.feed = FEED;
  assert.match(text(page.fwRows(s)), /firmware 0\.1\.4 · 0\.2\.0-rc1 available/);
  page.fw.feed = null;
  assert.doesNotMatch(text(page.fwRows(s)), /available/);
});

test("web_172e_uf2_to_image_and_other_chip", () => {
  // Two blocks of 256 bytes at 0x10000000 and 0x10000200: the gap is 0xFF.
  const block = (addr, fam, fill) => {
    const b = new ArrayBuffer(512), v = new DataView(b);
    v.setUint32(0, 0x0A324655, true); v.setUint32(4, 0x9E5D5157, true); v.setUint32(8, 0x2000, true);
    v.setUint32(12, addr, true); v.setUint32(16, 256, true); v.setUint32(28, fam, true); v.setUint32(508, 0x0AB16F30, true);
    new Uint8Array(b, 32, 256).fill(fill);
    return new Uint8Array(b);
  };
  const file = (blocks) => { const u = new Uint8Array(512 * blocks.length); blocks.forEach((b, i) => u.set(b, i * 512)); return u.buffer; };
  const r = page.uf2Image(file([block(0x10000000, 0xe48bff56, 1), block(0x10000200, 0xe48bff56, 2)]), "rp2040");
  assert.strictEqual(r.image.length, 0x300);
  assert.deepStrictEqual([r.image[0], r.image[0x100], r.image[0x200]], [1, 0xff, 2]);
  assert.strictEqual(page.uf2Image(file([block(0x10000000, 0xe48bff59, 1)]), "rp2040").error, "This file is for the RP2350");
  // The image ends where its identification record says, with the
  // release signature after it when there is one (PLT-114a, PLT-114b):
  // a build's UF2 carries whole blocks and data after the image.
  const img = new Uint8Array(0x300).fill(0xee);
  const put = (at, s) => [...s].forEach((c, i) => { img[at + i] = c.charCodeAt(0); });
  put(0x40, "SPORKFW1");
  new DataView(img.buffer).setUint32(0x40 + 68, 0x1a0, true);
  assert.strictEqual(page.imageLength(img), 0x1a0);
  put(0x1a0, "SPORKSIG");
  assert.strictEqual(page.imageLength(img), 0x1a0 + 80);
  assert.strictEqual(page.imageLength(new Uint8Array(0x100)), 0x100);
});

test("web_180_help_address_from_the_board_configuration", () => {
  const b = (e) => ({model: [{k: "web.help-url", v: null, e}]});
  assert.strictEqual(page.helpAddress(b('"https://scsi-spork.classic-computing.de/"')).host, "scsi-spork.classic-computing.de");
  assert.strictEqual(page.helpAddress(data("board.json")).protocol, "https:");
  for (const bad of ['""', '"javascript:alert(1)"', '"nonsense"', null]) assert.strictEqual(page.helpAddress(b(bad)), null);
  assert.strictEqual(page.helpAddress({error: "x"}), null);
});

test("web_172_update_keys_on_the_firmware_sub_tab", () => {
  assert.ok(page.BOARD_SUBS.some(([s, l]) => s === "firmware" && l === "Firmware"));
  const schema = data("schema.json"), b = data("board.json");
  const web = page.renderBoardForm(schema, b, null, "web");
  assert.doesNotMatch(web, /update-feed|allow-unsigned-firmware|update-check/);
  assert.match(page.renderBoardForm(schema, b, null, "firmware"), /update-feed/);
});

// The imaging answer of a board at ID 7 that found a disk at 4 and a tape
// at 3 (WEB-176).
const iniView = (over) => Object.assign({active: true, auto: false, initiator_id: 7, free: 1 << 30, now_ms: 20000,
  devs: [...Array(8).keys()].map((id) => ({id, state: "none"})), job: null}, over);
const disk = {id: 4, state: "found", type: 0, vendor: "QUANTUM", product: "FIREBALL", kind: "disk", sectors: 131072, sector_size: 512, name: "HD40_imaged.hda", ext: ".hda"};
const tape = {id: 3, state: "found", type: 1, vendor: "ARCHIVE", product: "VIPER", kind: "tape", sectors: 0, sector_size: 512, name: "TP30_imaged.tap", ext: ".tap"};
const withDevs = (v) => { v.devs[3] = tape; v.devs[4] = disk; return v; };

test("web_176_imaging_shows_found_devices_free_space_and_progress", () => {
  const v = withDevs(iniView({auto: true, job: {id: 4, name: "HD40_imaged.hda", total: 131072, unit: 512, done: 65536, bad: 0, started_ms: 4000, ended_ms: 0, end: "running"}}));
  const h = page.imagingHtml(v), j = page.iniJobHtml(v);
  assert.match(h, /QUANTUM FIREBALL/);
  assert.match(h, /ARCHIVE VIPER/);
  assert.match(h, /1 GiB free on the SD card/);
  assert.match(j, /Copying SCSI ID 4 to <span class="mono">HD40_imaged.hda<\/span>/);
  assert.match(j, /<progress max="131072" value="65536">/);
  assert.match(j, /50 %<[^]*32\.0 of 64\.0 MiB/);
  assert.match(j, /2\.00 MiB\/s/);
  // The dialog has the progress, the table only leads to it.
  assert.doesNotMatch(h, /<progress|MiB\/s/);
  assert.match(h, /copying<\/td><td><button id="iniShow">/);
  assert.match(page.iniJobActs(v, {}), /id="iniHide".*id="iniStop"/);
  // INI-006: a stop asks what becomes of the image.
  assert.match(page.iniJobActs(v, {ask: true}), /id="iniKeep"> Keep the partial image.*id="iniGoOn">Continue<.*id="iniEnd">Stop copy</);
  // Automatic imaging: no start buttons.
  assert.doesNotMatch(h, /data-ini-image/);
  assert.match(h, /this board, the initiator/);
});

test("web_177_manual_start_offers_the_devices_on_the_bus", () => {
  const h = page.imagingHtml(withDevs(iniView()), null);
  assert.match(h, /data-ini-image="4"/);
  assert.match(h, /data-ini-image="3"/);
  assert.doesNotMatch(h, /data-ini-image="0"/);
  // Each state has its words and its action (WEB-177a).
  const row = (d, units) => {
    const v = withDevs(iniView());
    v.devs[4] = Object.assign({}, disk, d);
    return /<tr><td data-l="ID">4.*?<\/tr>/.exec(page.imagingHtml(v, units))[0];
  };
  assert.match(row({}), /ready<\/td>.*data-ini-image="4".*data-start="0">Stop</);
  assert.match(row({state: "stopped", sectors: 0}), /stopped<\/td>.*data-ini-image="4".*data-start="1">Start</);
  assert.match(row({state: "starting", sectors: 0}), /starting…<\/td>.*data-start="0">Stop</);
  const empty = row({state: "no-medium", kind: "removable", sectors: 0});
  assert.match(empty, /no medium<\/td>/);
  assert.doesNotMatch(empty, /<button/);
  assert.match(row({state: "no-medium", kind: "tape", sectors: 0}), />Load</);
  assert.match(row({}, {4: {start: false}}), /<button disabled>Stopping…/);
  // A stopped drive can be imaged too; the board starts it (INI-005).
  const v = withDevs(iniView());
  v.devs[4] = Object.assign({}, disk, {state: "stopped", sectors: 0});
  assert.match(page.iniFormHtml(v, {id: 4, name: "a.hda", vhd: false, names: [], msg: ""}), /starts the drive first/);
  // A device that went away can't be copied.
  assert.match(page.iniFormHtml(iniView(), {id: 4, name: "a.hda", vhd: false, names: [], msg: ""}), /no longer answers.*id="iniStart" disabled/);
  // From the start until the first sectors arrive.
  const early = withDevs(iniView({job: {id: 4, name: "a.hda", total: 0, unit: 1, done: 0, bad: 0, started_ms: 0, ended_ms: 0, end: "running"}}));
  assert.match(page.iniJobHtml(early), /Getting SCSI ID 4 ready/);
  assert.match(page.iniJobActs(early, {}), /id="iniStop"/);
  const f = {id: 4, name: "HD40_imaged-002.hda", vhd: false, names: ["HD40_imaged.hda"], msg: ""};
  const form = page.iniFormHtml(withDevs(iniView()), f);
  assert.match(form, /value="HD40_imaged-002.hda"/);
  assert.match(form, /As a VHD image/);
  assert.doesNotMatch(form, /id="iniStart" disabled/);
  // A running copy hides the start of another.
  const busy = withDevs(iniView({job: {id: 3, name: "t.tap", total: 0, unit: 1, done: 1000, bad: 0, started_ms: 0, ended_ms: 0, end: "running"}}));
  assert.doesNotMatch(page.imagingHtml(busy), /data-ini-image|data-ini-unit/);
  assert.match(page.iniJobHtml(busy), /<dt>Copied<\/dt><dd>1000 bytes</);
});

test("web_165_no_use_at_an_id_for_texts_and_the_setup_in_initiator_mode", () => {
  const ents = [["log1.txt"], ["spork-board.toml"], ["disk.hda", ["ID 4 · image"]], ["DISK"]].map(([n, uses]) => ({n, s: 1, uses: uses || []}));
  const list = (o) => page.filesHtml({dir: "", entries: ents, size: 1 << 30, free: 1 << 29}, Object.assign({mode: "native"}, o));
  assert.deepStrictEqual(ents.map((e) => barActs(e, {mode: "native"}).includes("Use at ID…")), [false, false, true, true]);
  assert.match(list({}), /<th>Used by</);
  const h = list({status: {initiator: true}});
  assert.match(h, /<th>Set up for</);
  assert.match(h, /serves no images/);
});

test("web_171f_several_entries_are_deleted_in_one_go", () => {
  const f = (n, s, o) => Object.assign({n, s, uses: []}, o);
  const log = f("log.txt", 10, {prot: true}), a = f("a.hda", 1024), b = f("b.hda", 2048, {uses: ["ID 4 · image"]}), d = f("old", 0, {d: true});
  const v = {dir: "", entries: [log, a, b, d], size: 1 << 30, free: 1 << 29, sel: new Set(["a.hda", "b.hda"])};
  const h = page.filesHtml(v, {mode: "native"});
  assert.strictEqual((h.match(/<tr class="on">/g) || []).length, 2);
  assert.match(h, /2 selected, 3 KiB/);
  // Only Delete takes several.
  assert.deepStrictEqual([...h.matchAll(/data-fa="([^"]*)"/g)].map((m) => m[1]), ["delete"]);
  assert.match(h, /<button disabled title="Choose a single file">Rename…/);
  // The board's own files alone can't be deleted.
  assert.doesNotMatch(page.fileBarHtml([log], "", {mode: "native"}), /data-fa="delete"/);
  const q = page.deleteManyQuestion([{p: "a.hda", e: a}, {p: "b.hda", e: b}, {p: "old", e: d, stats: {files: 3, bytes: 1024}}], ["log.txt"]);
  assert.match(q, /Delete these 3 entries\? They hold 5 files, 4 KiB/);
  assert.match(q, /b\.hda \(ID 4 · image\)\nold\//);
  assert.match(q, /references in the card configuration are removed/);
  assert.match(q, /Not deleted, the board needs them: log\.txt/);
});

test("web_177_file_names_are_checked_and_numbered", () => {
  assert.strictEqual(page.iniFreeName("HD40_imaged.hda", ["hd40_imaged.hda", "HD40_imaged-002.hda"]), "HD40_imaged-003.hda");
  assert.strictEqual(page.iniFreeName("TP30_imaged.tap", []), "TP30_imaged.tap");
  assert.strictEqual(page.iniNameProblem("ok.hda", disk, [], 1 << 30), "");
  assert.match(page.iniNameProblem("", disk, [], 1 << 30), /Give the file a name/);
  assert.match(page.iniNameProblem("a:b.hda", disk, [], 1 << 30), /can't hold/);
  assert.match(page.iniNameProblem("x".repeat(65), disk, [], 1 << 30), /64 bytes/);
  assert.match(page.iniNameProblem("OK.HDA", disk, ["ok.hda"], 1 << 30), /on the card/);
  assert.match(page.iniNameProblem("ok.hda", disk, [], 1 << 20), /holds 64 MiB; the card has 1 MiB free/);
  // A tape's length is not known: no fit check.
  assert.strictEqual(page.iniNameProblem("t.tap", tape, [], 1), "");
});

test("web_179_auto_image_is_on_the_board_settings_sub_tab", () => {
  const schema = data("schema.json"), b = data("board.json");
  const row = (v) => {
    const c = JSON.parse(JSON.stringify(b));
    c.model.find((m) => m.k === "initiator.auto-image").v = v;
    const h = page.renderBoardForm(schema, c, null, "settings");
    return h.slice(h.indexOf('data-k="initiator.auto-image"')).split("</select>")[0];
  };
  // Unset, the card mode decides (INI-005).
  assert.match(row(null), /<option selected value="">by card mode<\/option>/);
  assert.match(row("true"), /<option selected value="true">on<\/option>/);
  assert.match(row("false"), /<option selected value="false">off<\/option>/);
});

test("web_176_ended_copies_say_how_they_ended", () => {
  const job = (end, bad) => withDevs(iniView({job: {id: 4, name: "HD40_imaged.hda", total: 131072, unit: 512, done: 1000, bad: bad || 0, started_ms: 0, ended_ms: 1000, end}}));
  assert.match(page.iniJobHtml(job("done", 2)), /Copied SCSI ID 4 .*2 sectors unreadable/);
  assert.match(page.iniJobHtml(job("stopped")), /Stopped the copy of SCSI ID 4/);
  assert.match(page.iniJobHtml(job("failed")), /failed/);
  assert.match(page.iniJobHtml(job("deleted")), /and deleted <span class="mono">HD40_imaged.hda/);
  assert.match(page.iniJobActs(job("done"), {}), /id="iniClose"/);
  // The layout is the same from the preparation to the end.
  const shape = (v) => page.iniJobHtml(v).replace(/^<p>.*?<\/p>/, "").replace(/value="\d+"|max="\d+"|>[^<]*</g, "");
  const early = withDevs(iniView({job: {id: 4, name: "a.hda", total: 0, unit: 1, done: 0, bad: 0, started_ms: 0, ended_ms: 0, end: "running"}}));
  assert.strictEqual(shape(early), shape(job("done")));
  assert.strictEqual(page.imagingHtml(iniView({active: false}), null), "");
});

let failed = 0;
for (const [name, f] of tests) {
  try {
    f();
    console.log("ok   " + name);
  } catch (e) {
    failed++;
    console.log("FAIL " + name + "\n" + e.message);
  }
}
process.exit(failed ? 1 : 0);
