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
const sandbox = {module: {exports: {}}, AbortController, setTimeout, Date, Promise, TextEncoder, TextDecoder};
vm.runInNewContext(script, sandbox);
const page = sandbox.module.exports;
const data = (name) =>
  JSON.parse(fs.readFileSync(path.join(__dirname, "../../../crates/spork-web/testdata", name), "utf8"));
const text = (h) => h.replace(/<[^>]*>/g, "").replace(/&amp;/g, "&").replace(/\s+/g, " ").trim();
const tests = [];
const test = (name, f) => tests.push([name, f]);

test("web_80_board_at_a_glance", () => {
  const t = text(page.boardRows(data("status.json")));
  assert.match(t, /SCSI IDs0, 3, 4, 5, 6/);
  assert.match(t, /Hosts seenID 7/);
  assert.match(t, /Bus resets2/);
  assert.match(t, /Card configurationspork\.toml ⚠ 1 message/);
  assert.match(t, /RAM diskon · ID 5 · 256 KiBboard/);
  assert.match(t, /Passthroughoffdefault/);
  const n = text(page.boardRows(data("status-nocard.json")));
  assert.match(n, /SCSI IDsnone/);
  assert.match(n, /Hosts seennone/);
  assert.doesNotMatch(n, /Card configuration|card/i);
  assert.match(n, /Board settingsfactory defaults/);
});

test("web_81_rows_in_id_order_with_words", () => {
  const s = data("status.json");
  s.targets.reverse();
  const raw = page.deviceRows(s).split("<tr>").slice(1);
  const rows = raw.map(text);
  assert.deepStrictEqual(rows.map((r) => r.split(" ")[0]), ["0", "3", "4", "5", "6"]);
  assert.match(rows[0], /Hard disk QUANTUM FIREBALL 1080S 1\.0/);
  // Inner runs of spaces stay as INQUIRY returns them.
  assert.match(raw[0], /QUANTUM FIREBALL {2}1080S 1\.0/);
  assert.match(rows[1], /CD-ROM drive/);
  assert.match(rows[2], /Tape drive/);
  assert.match(rows[0], /1 GiB2,097,152 blocks of 512 bytes/);
});

test("web_82_media_in_words", () => {
  const rows = page.deviceRows(data("status.json")).split("<tr>").slice(1);
  assert.match(rows[0], /<span class="dim">images\/<\/span>HD0_512\.hda/);
  assert.match(text(rows[0]), /read-only/);
  assert.match(text(rows[0]), /found by its file name/);
  assert.match(text(rows[1]), /configured in spork\.toml, image 2 of the list/);
  assert.match(text(rows[2]), /No medium \(ejected\)/);
  assert.match(text(rows[3]), /RAM disk, contents lost at power-off/);
  assert.match(text(rows[4]), /SD card sectors 2,048 to 4,095/);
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
  const rows = page.deviceRows(data("status.json")).split("<tr>").slice(1).map(text);
  assert.match(rows[0], /READ\(10\), 2 s ago1,203 commands · 50 MiB read · 0 bytes written · 1 CHECK CONDITION/);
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

test("web_86_details", () => {
  const t = text(page.diagRows(data("status.json")));
  assert.match(t, /RP2350, 150\.0 MHz/);
  assert.match(t, /core 0 14\.7 KiB, core 1 1\.76 KiB/);
  assert.match(t, /120 checks, 0 removals, 0 insertions/);
  assert.match(t, /Board configuration4 saves/);
});

test("web_100_web_150_board_form_from_schema", () => {
  const schema = data("schema.json"), b = data("board.json");
  const html = page.renderBoardForm(schema, b, data("status.json"));
  const t = text(html);
  for (const title of ["RAM disk", "SD card passthrough", "Web interface", "WiFi", "Board", "System and LED", "Import, export and reset"]) {
    assert.ok(t.includes(title), title);
  }
  // A set value is shown as set, with an action that removes it (WEB-107).
  const id = html.slice(html.indexOf('data-k="ramdisk.id"'));
  assert.match(id.slice(0, 1200), /<option selected value="3">3/);
  assert.match(id.slice(0, 1200), /data-unset="ramdisk.id"/);
  // An inherited value is a placeholder naming its source.
  assert.match(html, /placeholder="10\.83\.0\.1 \(built-in default\)"/);
  // The RAM disk switch is on; IDs the card uses are marked (WEB-150).
  assert.match(html, /data-switch="ramdisk" checked/);
  assert.match(html, /value="0">0 \(used by the SD card\)/);
  // Passwords are write-only (WEB-111): their state and actions, no value.
  const pw = html.slice(html.indexOf('data-k="web.password"'));
  assert.match(text(pw.slice(0, 900)), /Web passwordsetsetchangeclear/);
  assert.doesNotMatch(pw.slice(0, pw.indexOf("</div></div>")), /<input/);
  const editing = page.renderBoardForm(schema, Object.assign({}, b, {editing: {"web.password": true}, secrets: {"web.password": "typed"}}), null);
  assert.match(editing, /type="password" id="f-bweb-password" data-f="web.password" value="typed"/);
  assert.match(editing, /data-show="f-bweb-password"/);
  assert.match(text(editing), /new password, not saved yet/);
  // Messages sit next to their field (WEB-127).
  const host = html.slice(html.indexOf('data-k="web.hostname"'));
  assert.match(text(host.slice(0, 1500)), /hostname must be 1 to 32 letters, digits or -/);
  assert.match(html, /class="fld set err" data-k="web.hostname"/);
  // Board defaults of [system] are in Board settings.
  assert.match(html, /data-k="system.debug"/);
  // Advanced keys are collapsed (WEB-103).
  assert.match(html, /<details><summary>Advanced<\/summary><div class="fields">[^]*data-k="web.wifi-address"/);
});

test("web_150_ramdisk_off_with_wifi_on_rp2040", () => {
  const schema = data("schema.json"), b = JSON.parse(JSON.stringify(data("board.json")));
  b.hw.shared_ram = true;
  b.model.find((m) => m.k === "wifi.ssid").v = '"lab"';
  const t = page.renderBoardForm(schema, b, null);
  assert.match(t, /data-switch="ramdisk" checked disabled/);
  assert.match(text(t), /the RAM disk and WiFi share 64 KiB of RAM on the RP2040; unset wifi.ssid first/);
});

test("web_115_values_and_splices", () => {
  const f = (ty, extra) => Object.assign({ty, l: "Value"}, extra);
  assert.strictEqual(page.tomlValue(f("str"), "lab \"1\""), '"lab \\"1\\""');
  assert.strictEqual(page.tomlValue(f("size"), "64K"), '"64K"');
  assert.strictEqual(page.tomlValue(f("size"), "4096"), "4096");
  assert.strictEqual(page.tomlValue(f("name"), "Removable"), '"removable"');
  assert.strictEqual(page.tomlValue(f("bool"), "true"), "true");
  assert.strictEqual(page.plain('"a\\"b"'), 'a"b');
  assert.strictEqual(page.applySplice("id = 3\nä = 1\n", [5, 6, "12"]), "id = 12\nä = 1\n");
  assert.strictEqual(page.applySplice("ä = 1\n", [5, 6, "2"]), "ä = 2\n");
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
  assert.match(text(page.wifiState({state: 0}, {})), /no network set/);
  assert.match(text(page.wifiState({state: 0}, {"wifi.ssid": {v: '"lab"'}})), /needs a web password/);
  assert.match(text(page.wifiSetup({module: false}, {}, null)), /no WiFi chip/);
  assert.match(page.wifiSetup({module: true, ready: false}, {"ramdisk.id": {v: "3"}}, null), /id="wifiSwitch"/);
});

test("web_155_networks_by_signal", () => {
  const scan = {networks: [{ssid: "lab", rssi: -48, ch: 6, protected: true}, {ssid: "café", rssi: -80, ch: 11, protected: false}]};
  const t = text(page.wifiSetup({module: true, ready: true}, {"wifi.ssid": {v: '"lab"'}}, scan));
  assert.match(t, /lab configured ▂▄▆█protected channel 6/);
  assert.match(t, /café ▂open channel 11/);
  assert.match(t, /Other network…/);
});

test("web_156_web_157_connect", () => {
  const d = page.connectDialog({ssid: "lab", protected: true}, {});
  assert.match(d, /type="password" id="cPass"/);
  assert.match(d, /<option selected>wpa2<\/option>/);
  assert.match(text(d), /Over WiFi the web interface asks for this password; any user name works\. Over USB it needs none\./);
  assert.doesNotMatch(page.connectDialog({ssid: "lab", protected: true}, {"web.password": {v: '"[set]"'}}), /cWeb/);
  const r = page.connectOps("lab", "secret12", "wpa2", "webpw", true);
  assert.strictEqual(r.ops.join("|"), 'set wifi ssid "lab"|set wifi security "wpa2"|set wifi password "secret12"|set web password "webpw"');
  assert.match(page.connectOps("lab", "short", "wpa2", "", false).error, /8 to 63/);
  assert.match(page.connectOps("lab", "", "wpa2", "", true).error, /web password/);
  assert.match(page.connectOps("cafe", "", "wpa2", "", false).ops.join("|"), /unset wifi password/);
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
