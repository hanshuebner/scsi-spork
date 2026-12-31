// Renders the web page's views from the simulator's answers: for each
// scenario the status, Board and SD card views as the page builds them
// (firmware/src/web/index.html), with the expectations of
// firmware/src/web/page-test.cjs applied to live JSON. Starts the
// simulator itself.
//
//   cargo build -p spork-websim && node crates/spork-websim/page-sim-test.cjs [path/to/spork-websim]
"use strict";
const fs = require("fs");
const path = require("path");
const vm = require("vm");
const assert = require("assert");
const {spawn} = require("child_process");

const root = path.join(__dirname, "../..");
const bin = process.argv[2] || path.join(root, "target/debug/spork-websim");
const html = fs.readFileSync(path.join(root, "firmware/src/web/index.html"), "utf8");
const script = html.match(/<script>([\s\S]*)<\/script>/)[1];
// The page's own requests (`page.api`) go to the running simulator.
let simBase = "";
const sandbox = {module: {exports: {}}, AbortController, setTimeout, clearTimeout, Date, Promise, TextEncoder, TextDecoder, JSON,
  fetch: (p, opts) => fetch(simBase + p, opts)};
vm.runInNewContext(script, sandbox);
const page = sandbox.module.exports;
const text = (h) => h.replace(/<[^>]*>/g, "").replace(/&amp;/g, "&").replace(/\s+/g, " ").trim();

function start(args) {
  return new Promise((resolve, reject) => {
    const p = spawn(bin, ["--port", "0", "--seed", "7", ...args], {stdio: ["ignore", "pipe", "inherit"]});
    let out = "";
    p.on("error", reject);
    p.stdout.on("data", (d) => {
      out += d;
      const m = /listening on (http:\/\/[^\s]+)/.exec(out);
      if (m) resolve({base: m[1].replace(/\/$/, ""), stop: () => p.kill()});
    });
  });
}

async function api(base, p, opts) {
  const r = await fetch(base + p, Object.assign({cache: "no-store"}, opts));
  const t = await r.text();
  return t ? JSON.parse(t) : {};
}

// The SD card tab's working copy, read by the page's own code; null
// without a card.
async function cardModel(base) {
  const c = await page.readCard((p, opts) => api(base, p, opts || undefined));
  return c.error ? null : c;
}

const tests = [];
const test = (name, args, f) => tests.push([name, args, f]);

test("web_115_text_without_edits_comes_back_unchanged", ["--scenario", "spork-toml"], async (base) => {
  // A file that starts with a comment, as a converted bluescsi.ini does:
  // a check without operations leaves every byte of it.
  const c = await cardModel(base);
  const t = "# converted from bluescsi.ini\n" + c.text;
  const j = await api(base, "/api/config/check", {method: "POST", body: page.opsRequest([], t)});
  assert.ok(!j.error, j.error);
  assert.strictEqual(page.applySplice(t, j.splice), t);
  assert.strictEqual(j.errors, 0);
});

test("web_80_web_81_disks_by_name", ["--scenario", "disks"], async (base) => {
  const s = await api(base, "/api/status");
  const t = text(page.boardRows(s));
  assert.match(t, /SCSI IDs0, 1, 2, 4/);
  assert.match(t, /Card configurationbuilt-in defaults · compatible mode ✓/);
  const raw = page.deviceRows(s).split("<tr>").slice(1), rows = raw.map(text);
  assert.deepStrictEqual(rows.map((r) => r.split(" ")[0]), ["0", "1", "2", "4"]);
  assert.match(rows[0], /Hard disk/);
  assert.match(raw[0], /title="found by its file name"/);
  assert.match(rows[2], /read-only/);
  assert.match(rows[3], /Tape drive/);
  assert.match(text(page.cardText(s)), /SC32G/);
  assert.match(text(page.hwRows(s)), /RP2350, 150\.0 MHz/);
  assert.match(text(page.hwRows(s)), /SCA connectornone/);
});

test("web_82_web_84_configured_media_and_activity", ["--scenario", "spork-toml"], async (base) => {
  await api(base, "/sim/activity?on=1", {method: "POST"});
  await new Promise((r) => setTimeout(r, 1500));
  const s = await api(base, "/api/status");
  const raw = page.deviceRows(s).split("<tr>").slice(1);
  assert.match(raw[0], /title="configured in the card configuration/);
  assert.ok(raw.some((r) => /title="[^"]*commands/.test(r)), raw.join("\n"));
  assert.match(text(page.boardRows(s)), /Hosts seenID 7/);
});

test("web_85_no_images_panel", ["--scenario", "empty"], async (base) => {
  const s = await api(base, "/api/status");
  assert.match(text(page.noImagesPanel(s)), /No images found on the SD card/);
  assert.strictEqual(text(page.deviceRows(s)), "No devices");
});

test("web_75_no_card", ["--scenario", "no-card"], async (base) => {
  const s = await api(base, "/api/status");
  assert.match(text(page.cardText(s)), /^No SD card/);
  assert.strictEqual(text(page.deviceRows(s)), "No devices");
  assert.strictEqual(await cardModel(base), null);
});

test("web_100_web_150_board_form", ["--scenario", "disks"], async (base) => {
  const schema = await api(base, "/api/config/schema"), s = await api(base, "/api/status");
  const rev = (await api(base, "/api/board")).rev;
  await api(base, `/api/board?rev=${rev}`, {method: "PUT", body: page.opsRequest(["set ramdisk id 3", 'set web password "webpw123"'], "")});
  const b = await api(base, "/api/board");
  const h = page.renderBoardForm(schema, b, await api(base, "/api/status"));
  const t = text(h);
  for (const title of ["SD card passthrough", "Web interface", "Connection", "Board", "LED", "Import", "Reset"]) {
    assert.ok(t.includes(title), title);
  }
  const ram = page.ramdiskSection(schema, b, await api(base, "/api/status"));
  assert.match(ram, /data-switch="ramdisk" checked/);
  assert.match(ram, /data-unset="ramdisk.id"/);
  assert.match(ram, /value="0">0 \(used by the SD card\)/);
  assert.match(h, /placeholder="10\.83\.0\.1"/);
  assert.doesNotMatch(h, /sca-model-led-enable/);
  const pw = h.slice(h.indexOf('data-k="web.password"'));
  assert.doesNotMatch(pw.slice(0, pw.indexOf("</div></div>")), /<input/);
  assert.ok(s.wifi.module);
});

test("plt_191a_plt_197b_web_158_status_time_in_the_board_zone", ["--scenario", "disks"], async (base) => {
  assert.strictEqual((await api(base, "/api/status")).time, null);
  assert.match(text(page.fwRows(await api(base, "/api/status"))), /Timenot set/);
  const ms = Date.UTC(2026, 6, 1, 12, 0, 0);
  assert.deepStrictEqual(await api(base, `/api/time?ms=${ms}`, {method: "POST"}), {taken: true});
  let s = await api(base, "/api/status");
  assert.strictEqual(s.time.offset, 0);
  assert.match(s.time.local, /^2026-07-01 12:00:/);
  const rev = (await api(base, "/api/board")).rev;
  await api(base, `/api/board?rev=${rev}`, {method: "PUT", body: page.opsRequest(['set time timezone "CET-1CEST,M3.5.0,M10.5.0/3"'], "")});
  s = await api(base, "/api/status");
  assert.strictEqual(s.time.offset, 7200);
  assert.match(s.time.local, /^2026-07-01 14:00:/);
  assert.match(text(page.fwRows(s)), /Time2026-07-01 14:00:\d\d UTC\+2from the browser/);
  // [time] from-browser = false: the browser's time is not taken.
  const rev2 = (await api(base, "/api/board")).rev;
  await api(base, `/api/board?rev=${rev2}`, {method: "PUT", body: page.opsRequest(["set time from-browser false"], "")});
  assert.deepStrictEqual(await api(base, `/api/time?ms=${ms}`, {method: "POST"}), {taken: false});
});

test("web_104_web_140_card_forms", ["--scenario", "ini"], async (base) => {
  const schema = await api(base, "/api/config/schema"), s = await api(base, "/api/status");
  const c = await cardModel(base);
  assert.ok(c.readonly);
  const t = text(page.renderCardForm(schema, c, s));
  assert.match(t, /This configuration comes from bluescsi\.ini\. Convert it to a card configuration to edit it\./);
  assert.match(t, /ID 0/);
});

test("scf_95_scf_96_scf_97_sector_format_card", ["--scenario", "sector-format"], async (base) => {
  const schema = await api(base, "/api/config/schema"), s = await api(base, "/api/status");
  assert.strictEqual(s.config.mode, "sector format");
  const c = await cardModel(base);
  assert.ok(c.readonly);
  const t = text(page.renderCardForm(schema, c, s, "system"));
  assert.match(t, /Sector format\. Devices lie on ranges of card sectors/);
  assert.doesNotMatch(t, /Convert to/);
  const d = text(page.renderCardForm(schema, c, s, "6"));
  assert.match(d, /8600000/);
  assert.match(d, /RANGE6/);
});

test("cfg_110_web_104_passthrough_panel", ["--scenario", "empty"], async (base) => {
  await api(base, "/sim/passthrough?on=1", {method: "POST"});
  await api(base, "/api/reload", {method: "POST"});
  const schema = await api(base, "/api/config/schema"), s = await api(base, "/api/status");
  const t = text(page.renderCardForm(schema, await cardModel(base), s));
  assert.match(t, /ID 1 · defined on the board \(passthrough\) · Hard disk/);
  assert.match(t, /Image source: whole SD card \(passthrough, no image files found\)/);
  assert.doesNotMatch(t, /RAW:0:0xFFFFFFFF/);
  assert.match(text(page.passthroughView(s)), /the whole card, 29\.7 GiB, appears as a hard disk at ID 1/);
});

test("web_153a_passthrough_unformatted", ["--scenario", "unformatted"], async (base) => {
  await api(base, "/sim/passthrough?on=1", {method: "POST"});
  await api(base, "/api/reload", {method: "POST"});
  const s = await api(base, "/api/status");
  assert.match(text(page.passthroughView(s)), /appears as a hard disk at ID 1\. The card has no file system the board can read\./);
});

test("dsk_123_web_82a_web_104g_image_switch", ["--scenario", "switch"], async (base) => {
  const post = (p) => api(base, p, {method: "POST"});
  const image = async () => { const s = await api(base, "/api/status"); return [s.targets[0].medium.path, text(page.deviceRows(s))]; };
  const schema = await api(base, "/api/config/schema"), c = await cardModel(base);
  const h = page.renderCardForm(schema, c, await api(base, "/api/status"), "0");
  assert.match(h, /<option selected value="switch">/);
  assert.match(h, /data-k="device\.0\.switch-on-reset"/);
  let [p, row] = await image();
  assert.strictEqual(p, "cpm.img");
  // Without switch-on-reset a bus reset keeps the image.
  await post("/sim/switch?closed=1");
  await post("/sim/bus-reset");
  [p, row] = await image();
  assert.strictEqual(p, "cpm.img");
  assert.match(row, /cpm\.img switch now closed: the other image comes with the next restart of the board/);
  // With it, the reset after the next load follows the switch.
  await post("/sim/switch?closed=0");
  const saved = await api(base, `/api/config?rev=${c.rev}&apply=1`, {method: "PUT", body: page.opsRequest(["set device.0 switch-on-reset true"], c.text)});
  assert.ok(!saved.error, saved.error);
  let s;
  for (let i = 0; i < 40; i++) {
    s = await api(base, "/api/status").catch(() => null);
    if (s && s.load && s.load.switch.reset === 1) break;
    await new Promise((r) => setTimeout(r, 250));
  }
  assert.strictEqual(s.load.switch.reset, 1);
  await post("/sim/switch?closed=1");
  await post("/sim/bus-reset");
  [p, row] = await image();
  assert.strictEqual(p, "dos.img");
  assert.match(row, /dos\.img switch closed/);
});

test("dsk_120_board_without_the_switch_input", ["--scenario", "switch", "--switch", "none"], async (base) => {
  const s = await api(base, "/api/status");
  assert.strictEqual(s.load.switch, null);
  assert.strictEqual(s.targets[0].medium.path, "cpm.img");
});

test("dsk_121_closed_switch_at_start", ["--scenario", "switch", "--switch", "closed"], async (base) => {
  const s = await api(base, "/api/status");
  assert.strictEqual(s.targets[0].medium.path, "dos.img");
  assert.deepStrictEqual([s.load.switch.ids, s.load.switch.used], [1, 1]);
});

test("web_108b_sca_board", ["--scenario", "disks", "--sca"], async (base) => {
  const schema = await api(base, "/api/config/schema"), s = await api(base, "/api/status");
  assert.strictEqual(s.board.sca, true);
  assert.match(page.renderBoardForm(schema, await api(base, "/api/board"), s, "settings"), /data-k="system\.sca-model-led-enable"/);
  assert.match(page.renderCardForm(schema, await cardModel(base), s, "system"), /data-k="system\.sca-model-led-enable"/);
});

test("web_126_web_127_messages_next_to_fields", ["--scenario", "errors"], async (base) => {
  const schema = await api(base, "/api/config/schema"), s = await api(base, "/api/status");
  const c = await cardModel(base);
  assert.ok(c.errors >= 1);
  const h = page.renderCardForm(schema, c, s);
  assert.match(text(h), /disks\/missing\.hda is not on the SD card/);
  assert.match(page.messageList(c.messages, false, true), /rename to selection-delay/);
});

test("web_127_every_message_shown_on_the_card_tab", ["--scenario", "spork-toml"], async (base) => {
  const schema = await api(base, "/api/config/schema"), s = await api(base, "/api/status");
  const c = await cardModel(base);
  const at = {sev: "w", line: 3, col: 1, t: "system", k: "selection-delay", m: "at its field"};
  const quirk = {sev: "w", line: 3, col: 1, t: "system", k: "quirks", m: "about the quirks"};
  const board = {sev: "w", line: 4, col: 1, t: "web", k: "hostname", m: "a board setting"};
  const loose = {sev: "e", line: 2, col: 1, t: "", k: "", m: "syntax"};
  const m = Object.assign({}, c, {messages: [at, quirk, board, loose]});
  const sys = page.cardFormWithMessages(schema, m, s, "system");
  assert.match(text(sys.html), /at its field/);
  assert.deepStrictEqual(sys.loose.map((x) => x.m), ["about the quirks", "a board setting", "syntax"]);
  const dev = page.cardFormWithMessages(schema, m, s, "0");
  assert.deepStrictEqual(dev.loose.map((x) => x.m), ["a board setting", "syntax"]);
});

test("web_154_web_155_wifi_setup", ["--scenario", "disks"], async (base) => {
  const scan = await api(base, "/api/wifi/scan");
  const b = await api(base, "/api/board");
  const model = Object.fromEntries(b.model.map((m) => [m.k, m]));
  const s = await api(base, "/api/status");
  const t = text(page.wifiSetup(s.wifi, model, scan, s.region));
  assert.match(t, /lab/);
  assert.match(t, /Other network…/);
  await api(base, "/sim/wifi?do=fail&why=1", {method: "POST"});
  const w = (await api(base, "/api/status")).wifi;
  assert.match(text(page.wifiState(w, {"wifi.ssid": {v: '"lab"'}})), /wrong password/);
});

test("web_155a_start_up_scan_rp2040", ["--chip", "rp2040", "--scenario", "disks"], async (base) => {
  const s = await api(base, "/api/status");
  assert.strictEqual(s.region.now, "usb");
  assert.ok(!s.wifi.ready);
  assert.ok(page.bootScanDue(s, null));
  const scan = await api(base, "/api/wifi/scan");
  assert.strictEqual(scan.boot, true);
  assert.strictEqual(scan.networks[0].ssid, "lab");
  const b = await api(base, "/api/board");
  const model = Object.fromEntries(b.model.map((m) => [m.k, m]));
  const t = text(page.wifiSetup(s.wifi, model, scan, s.region));
  assert.match(t, /^Found at start-up · restart the board to look again Other network… lab ▂▄▆█WPA2 channel 6/);
  assert.match(text(page.wifiState(s.wifi, model, s.region)), /runs either WiFi or the USB link/);
});

test("bcf_48_rp2040_region", ["--chip", "rp2040", "--scenario", "disks"], async (base) => {
  const s = await api(base, "/api/status");
  assert.strictEqual(s.region.now, "usb");
  const b = await api(base, "/api/board");
  assert.ok(b.hw.shared_ram);
  if (page.networkText) assert.match(text(page.networkText(s)), /USB/);
});

test("web_161_web_163_picker", ["--scenario", "spork-toml"], async (base) => {
  const list = await api(base, "/api/images", {method: "POST", body: "/\ndisks\ncd\ntapes"});
  const c = await cardModel(base);
  const used = page.usedPaths(c.model);
  const h = text(page.pickerHtml(list.images, {id: 1, type: "fixed", block_size: 512}, true, used, {free: 1 << 30}));
  assert.match(h, /System7\.hda/);
  assert.match(h, /1 GiB free/);
});

const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
// Text with a space after each cell, button, link and line.
const words = (h) => text(h.replace(/<\/(td|th|button|a|span|li|p|h3|h4|b)>/g, "</$1> "));
// Sends a request whose answer restarts the device and waits until it is
// back (PLT-057b); the answer.
async function restarting(base, path, opts) {
  const boot = (await api(base, "/api/ping")).boot;
  const j = await api(base, path, opts);
  if (!j.restarting) return j;
  for (let i = 0; i < 200; i++) {
    await sleep(100);
    try { if ((await api(base, "/api/ping")).boot !== boot) return j; } catch (e) { /* away */ }
  }
  throw new Error("no restart");
}
// A plan, computed in the start-up after a restart, and its first page
// (SCF-81, WEB-145).
async function planned(base, q) {
  const j = await restarting(base, "/api/convert/plan?" + q, {method: "POST"});
  if (j.error) return j;
  return api(base, `/api/convert/plan?${q}&from=0`);
}

test("web_80_web_104a_web_144_compatible_card", ["--scenario", "disks"], async (base) => {
  const schema = await api(base, "/api/config/schema"), s = await api(base, "/api/status");
  assert.match(text(page.boardRows(s)), /Card configurationbuilt-in defaults · compatible mode ✓/);
  const c = await cardModel(base);
  assert.strictEqual(c.model.mode, "compatible");
  const d0 = page.renderCardForm(schema, c, s, "0");
  assert.match(text(d0), /HD0_512\.hda assigned by its file name/);
  assert.match(d0, /data-k="device\.0\.type">[^]*?Hard disk <span class="src">from the file name/);
  assert.doesNotMatch(d0, /data-imgsrc="device\.0"/);
  assert.match(page.renderCardForm(schema, c, s, "3"), /data-imgsrc="device\.3"/);
  assert.match(text(page.renderCardForm(schema, c, s, "system")), /^Card mode ?Compatible mode\. File names assign images/);
});

test("web_145_convert_to_native", ["--scenario", "disks"], async (base) => {
  const plan = await planned(base, page.convertQuery({to: "native"}));
  const h = words(page.convertDialogHtml({to: "native", phase: "plan", plan}));
  assert.match(h, /Renames ID Name now New name 0 HD0_512\.hda scsi0-fixed\.hda/);
  assert.match(h, /Quirks written into the card configuration System: apple/);
  const run = await restarting(base, `/api/convert/run?${page.convertQuery({to: "native"})}&fingerprint=${plan.fingerprint}`, {method: "POST"});
  assert.strictEqual(run.restarting, true);
  const s = await api(base, "/api/status");
  const done = page.convertDialogHtml({to: "native", phase: "done", outcome: s.config.convert.outcome});
  assert.match(done, /<p class="ok">Converted to native mode: 5 files renamed/);
  assert.match(text(page.boardRows(s)), /on the SD card · native mode/);
  const c = await cardModel(base);
  assert.strictEqual(c.model.mode, "native");
  const schema = await api(base, "/api/config/schema");
  assert.deepStrictEqual([...page.cardSubList(schema, c).map(([x]) => x)].includes("defaults"), false);
  assert.match(page.renderCardForm(schema, c, s, "0"), /data-f="device\.0\.image" value="\/scsi0-fixed\.hda"/);
  // A stale plan is refused (SCF-81).
  await restarting(base, "/api/convert/run?to=compatible&fingerprint=1", {method: "POST"});
  assert.match((await api(base, "/api/status")).config.convert.outcome, /plan differs/);
});

test("web_104c_web_145_native_card", ["--scenario", "native"], async (base) => {
  const schema = await api(base, "/api/config/schema"), s = await api(base, "/api/status");
  const c = await cardModel(base);
  assert.strictEqual(c.model.mode, "native");
  const d2 = c.model.devices.find((d) => d.id === 2);
  assert.deepStrictEqual([...d2.luns], [1]);
  assert.match(page.renderCardForm(schema, c, s, "2"), /<a href="#card\/2\/lun\/1">LUN 1/);
  const l1 = page.renderCardForm(schema, Object.assign({}, c, {lun: 1}), s, "2");
  assert.match(text(l1), /Configured, not served \(the log of the last load gives the reason\)/);
  assert.match(l1, /data-f="device\.2\.lun\.1\.image" value="discs\/extra\.iso"/);
  // An image without type: the warning of SCF-61 at its ID.
  assert.match(text(page.renderCardForm(schema, c, s, "5")), /an image without type is a fixed disk; set type/);
  // To compatible: what stays configured, the file that gets "_" with its switch, the quirks.
  const cv = {to: "compatible", keep: [], keepProtocol: false};
  const plan = await planned(base, page.convertQuery(cv));
  const h = page.convertDialogHtml(Object.assign({phase: "plan", plan}, cv));
  assert.match(words(h), /Stays in the card configuration, file names cannot express it ID 2/);
  assert.match(h, /data-keep="\/HD6\.img">/);
  assert.match(words(h), /keep the current protocol behaviour/);
  cv.keep = ["/HD6.img"];
  const kept = await planned(base, page.convertQuery(cv));
  assert.match(page.convertDialogHtml(Object.assign({phase: "plan", plan: kept}, cv)), /data-keep="\/HD6\.img" checked/);
  // Use at ID (WEB-166) as edits of the working copy.
  const ops = page.useOps(c.model, 3, 0, "HD6.img", "image", false);
  const j = await api(base, "/api/config/check", {method: "POST", body: page.opsRequest(ops, c.text)});
  assert.ok(j.model.set.some(([t, k, v]) => t === "device.3" && k === "image" && v === '"HD6.img"'), JSON.stringify(j.model.set));
  // The ROM drive's answer is shown as it comes (WEB-166).
  assert.match((await api(base, "/api/rom?path=HD6.img", {method: "POST"})).error, /ROM drive/);
});

test("dsk_44_dsk_45_plt_122_rom_drive_native", ["--scenario", "native"], async (base) => {
  const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
  let s = await api(base, "/api/status");
  assert.deepStrictEqual(s.rom, {capacity: 1016 * 1024 - 4096, content: null, active: null, programming: null});
  assert.match(text(page.boardRows(s)), /ROM driveempty · holds up to 1012 KiB/);
  // A .rom file on the card, programmed by the explicit action (SCF-63).
  const body = "r".repeat(10000);
  assert.strictEqual((await api(base, `/api/files/upload?path=boot.rom&offset=0&size=${body.length}`, {method: "POST", body})).done, true);
  const j = await api(base, "/api/rom?path=boot.rom", {method: "POST"});
  assert.deepStrictEqual(j, {started: true, bytes: 10000, id: -1, block_size: 512, device: "fixed", renamed: false});
  for (let i = 0; i < 30 && (s = await api(base, "/api/status")).rom.programming; i++) await sleep(100);
  assert.deepStrictEqual(s.rom.content, {id: null, bytes: 10000, block_size: 512, device: "fixed"});
  // Native mode: the file keeps its name, and no table names ROM: yet.
  assert.strictEqual(s.rom.active, null);
  const list = await api(base, "/api/files?dir=&from=0");
  assert.ok(list.entries.some((e) => e.n === "boot.rom"), JSON.stringify(list.entries.map((e) => e.n)));
  // image = "ROM:" at ID 6 presents it there, read-only (DSK-45, WEB-82).
  const c = await cardModel(base);
  const saved = await api(base, `/api/config?rev=${c.rev}&apply=1`, {method: "PUT", body: page.opsRequest(['set device.6 image "ROM:"'], c.text)});
  assert.ok(!saved.error, saved.error);
  await sleep(300);
  s = await api(base, "/api/status");
  assert.strictEqual(s.rom.active, 6);
  const row = page.deviceRows(s).split("<tr>").slice(1).map(text).find((r) => r.startsWith("6 "));
  assert.match(row, /Hard disk .*ROM drive in the board's flash read-only/);
  assert.match(row, /9\.50 KiB/);
  // A file larger than the drive is refused with both sizes.
  assert.match((await api(base, "/api/rom?path=HD6.img", {method: "POST"})).error, /20971520 bytes, the ROM drive holds at most 1036288 bytes/);
});

test("dsk_44_cfg_077_cfg_071_rom_drive_by_name", ["--chip", "rp2040", "--scenario", "disks"], async (base) => {
  const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
  const body = "r".repeat(8192);
  const up = (o, b) => api(base, `/api/files/upload?path=HD5_1024.rom&offset=${o}&size=${body.length}`, {method: "POST", body: b});
  // WEB-170: requests larger than a piece go through the mailbox in pieces.
  assert.strictEqual((await up(0, body.slice(0, 8192 - 512))).received, 8192 - 512);
  assert.strictEqual((await up(8192 - 512, body.slice(8192 - 512))).done, true);
  await api(base, "/api/reload", {method: "POST"});
  let s;
  for (let i = 0; i < 30 && ((s = await api(base, "/api/status")).rom.programming || !s.rom.content); i++) await sleep(100);
  assert.strictEqual(s.rom.capacity, 372 * 1024);
  assert.deepStrictEqual(s.rom.content, {id: 5, bytes: 8192, block_size: 1024, device: "fixed"});
  assert.strictEqual(s.rom.active, 5);
  const list = await api(base, "/api/files?dir=&from=0");
  assert.ok(list.entries.some((e) => e.n === "HD5_1024.rom_loaded"), JSON.stringify(list.entries.map((e) => e.n)));
  const row = page.deviceRows(s).split("<tr>").slice(1).map(text).find((r) => r.startsWith("5 "));
  assert.match(row, /ROM drive in the board's flash/);
  // CLEAR_ROM erases it (CFG-071).
  assert.strictEqual((await api(base, "/api/files/upload?path=CLEAR_ROM&offset=0&size=1", {method: "POST", body: "x"})).done, true);
  await api(base, "/api/reload", {method: "POST"});
  s = await api(base, "/api/status");
  assert.strictEqual(s.rom.content, null);
  assert.strictEqual(s.rom.active, null);
  assert.ok(!(await api(base, "/api/files?dir=&from=0")).entries.some((e) => e.n === "CLEAR_ROM"));
});

test("web_164_web_170_web_171_images_sub_tab", ["--scenario", "disks"], async (base) => {
  const list = await api(base, "/api/files?dir=&from=0");
  const h = page.filesHtml(Object.assign({}, list, {dir: ""}), {mode: "compatible", base: ""});
  assert.match(words(h), /HD0_512\.hda 1 GiB ID 0 · by its name · open/);
  assert.match(page.filesHtml(Object.assign({}, list, {dir: "", sel: new Set(["HD0_512.hda"])}), {mode: "compatible", base: ""}), /data-open="0">Download/);
  assert.match(words(h), /^SD card 27\.6 GiB free of 29\.7 GiB/);
  assert.match(words(h), /log\.txt \d+ bytes – notes\.txt/);
  // Upload in pieces; a name that exists asks to replace it.
  const body = "x".repeat(10000), q = (o, extra) => `/api/files/upload?path=images/up.img&offset=${o}&size=${body.length}${extra || ""}`;
  let j = await api(base, q(0), {method: "POST", body: body.slice(0, 8192)});
  assert.strictEqual(j.received, 8192);
  assert.deepStrictEqual(await api(base, "/api/files/upload?path=images/up.img"), {received: 8192, size: 10000});
  j = await api(base, q(8192), {method: "POST", body: body.slice(8192)});
  assert.strictEqual(j.done, true);
  assert.strictEqual((await api(base, q(0), {method: "POST", body: body.slice(0, 8192)})).error, "exists");
  // Rename for ID 3 by the name rule of SCF-88: discovery assigns it.
  const to = page.compatName(3, "fixed", "", "up.img");
  assert.strictEqual(to, "HD3-up.img");
  assert.ok(!(await api(base, `/api/files/rename?path=images/up.img&to=${to}`, {method: "POST"})).error);
  const imgs = await api(base, "/api/files?dir=images&from=0");
  const row = page.filesHtml(Object.assign({}, imgs, {dir: "images"}), {mode: "compatible"});
  assert.match(row, /HD3-up\.img/);
  assert.match(words(page.filesHtml({dir: "images", entries: imgs.entries}, {})), /SD card \/ images/);
  // A folder, then its deletion; a file a target has open is refused (WEB-168).
  assert.ok(!(await api(base, "/api/files/mkdir?path=images/new", {method: "POST"})).error);
  assert.ok((await api(base, "/api/files?dir=images&from=0")).entries.some((e) => e.n === "new" && e.d));
  assert.ok(!(await api(base, "/api/files/delete?path=images/new", {method: "POST"})).error);
  assert.match((await api(base, "/api/files/delete?path=HD0_512.hda", {method: "POST"})).error, /ID 0 has it open/);
});

test("web_104c_web_165_web_171_luns_marks_and_deletion", ["--scenario", "native"], async (base) => {
  const c = await cardModel(base);
  // Add LUN writes the empty table; the model lists the LUN.
  const added = await api(base, "/api/config/check", {method: "POST", body: page.opsRequest(["add device.2.lun.3"], c.text)});
  assert.deepStrictEqual([...added.model.devices.find((d) => d.id === 2).luns], [1, 3]);
  const text = page.applySplice(c.text, added.splice);
  assert.match(text, /\[device\.2\.lun\.1\]\nimage = "discs\/extra\.iso"\n\n\[device\.2\.lun\.3\]\n/);
  // A use the working copy adds shows "after save" in the mapping column.
  const ops = page.useOps(c.model, 6, 0, "discs/extra.iso", "image", false);
  const w = await api(base, "/api/config/check", {method: "POST", body: page.opsRequest(ops, c.text)});
  const list = await api(base, "/api/files?dir=discs&from=0");
  const pend = (p) => ({saved: page.configUses(c.model.set, p), work: page.configUses(w.model.set, p)});
  const h = words(page.filesHtml(Object.assign({}, list, {dir: "discs"}), {mode: "native", pend}));
  assert.match(h, /extra\.iso read-only \S+ MiB ID 2 LUN 1 · not served ID 6 · image after save/);
  // Deleting a folder with the images of ID 2 in it: the references go
  // in the first request, the requests repeat until the folder is gone.
  for (let i = 0; i < 20; i++) {
    const j = await api(base, `/api/files/upload?path=discs/more/f${i}.img&offset=0&size=1`, {method: "POST", body: "x"});
    assert.ok(!j.error, j.error);
  }
  let n = 0, files = 0, refs = 0, j;
  do {
    j = await api(base, "/api/files/delete?path=discs", {method: "POST"});
    assert.ok(!j.error, j.error);
    files += j.deleted; refs += j.refs; n++;
  } while (!j.done);
  assert.ok(n > 1);
  assert.deepStrictEqual([files, refs], [23, 3]);
  const t = (await api(base, "/api/config?file=spork.toml")).text;
  assert.doesNotMatch(t, /discs/);
  assert.match(t, /\[device\.2\]\ntype = "cdrom"\n\n\[device\.2\.lun\.1\]\n/);
  assert.ok(!(await api(base, "/api/files?dir=&from=0")).entries.some((e) => e.n === "discs"));
});

// Sends the header of an upload request of `len` bytes and only the
// bytes of `sent`, then closes the connection.
function cutRequest(base, p, len, sent) {
  const net = require("net");
  const u = new URL(base);
  return new Promise((resolve) => {
    const c = net.connect(+u.port, u.hostname, () => {
      c.write(`POST ${p} HTTP/1.1\r\nHost: sim\r\nContent-Length: ${len}\r\n\r\n`);
      c.write(sent, () => { c.destroy(); resolve(); });
    });
  });
}

test("web_170_web_56_upload_streams_the_page_requests_through_the_rp2040_mailbox", ["--chip", "rp2040", "--scenario", "disks"], async (base) => {
  const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
  const size = 2 * page.UPLOAD_REQUEST + 4321, pieceLen = 3584;
  const data = Buffer.alloc(size);
  for (let i = 0; i < size; i++) data[i] = (i * 7) % 251;
  const q = (o) => `/api/files/upload?path=big.img&offset=${o}&size=${size}`;
  const send = (o) => api(base, q(o), {method: "POST", body: data.subarray(o, o + page.uploadLen(o, size, pieceLen))});
  // The first request carries one piece, so a name that exists is refused
  // before the file is sent.
  assert.strictEqual(page.uploadLen(0, size, pieceLen), pieceLen);
  assert.strictEqual((await send(0)).received, pieceLen);
  // A request cut short keeps the pieces written before the cut.
  const len = page.uploadLen(pieceLen, size, pieceLen);
  assert.strictEqual(len, page.UPLOAD_REQUEST);
  await cutRequest(base, q(pieceLen), len, data.subarray(pieceLen, pieceLen + 100000));
  const kept = pieceLen + Math.floor(100000 / pieceLen) * pieceLen;
  let st;
  for (let i = 0; i < 50 && (st = await api(base, "/api/files/upload?path=big.img")).received !== kept; i++) await sleep(100);
  assert.deepStrictEqual(st, {received: kept, size});
  // The page resumes from the received length, in requests of 1 MiB.
  let off = st.received, j, requests = 0;
  do {
    j = await send(off);
    assert.ok(!j.error, j.error);
    off = j.received; requests++;
  } while (!j.done);
  assert.strictEqual(requests, Math.ceil((size - kept) / page.UPLOAD_REQUEST));
  const r = await fetch(base + "/api/files/download?path=big.img");
  assert.ok(Buffer.from(await r.arrayBuffer()).equals(data));
  assert.match((await api(base, "/api/log?from=0")).text, new RegExp(`Uploaded /big\\.img, ${size} bytes in \\d+ ms, \\d+ KiB/s`));
});

test("web_56_web_102_the_page_joins_a_model_longer_than_the_rp2040_mailbox", ["--chip", "rp2040", "--scenario", "spork-toml"], async (base) => {
  // A device at each of the 8 IDs with identity, quirks and LUNs 1 to 7.
  let t = "[system]\nselection-delay = 255\n";
  for (let id = 0; id < 8; id++) {
    t += `\n[device.${id}]\ntype = "disk"\nimage = "disks/missing-${id}.hda"\nvendor = "VENDOR${id}"\n` +
      `product = "PRODUCT NAME ${id}"\nrevision = "1.${id}"\nblock-size = 512\nquirks = ["apple", "vms"]\n`;
    for (let lun = 1; lun < 8; lun++) t += `\n[device.${id}.lun.${lun}]\nimage = "disks/lun-${id}-${lun}.hda"\n`;
  }
  assert.ok(t.length <= 4096, t.length);
  const body = "\n" + t;
  const first = await api(base, "/api/config/check", {method: "POST", body});
  assert.ok(Array.isArray(first.part) && first.part[1] > 2 * 8192, JSON.stringify(first.part));
  const c = await page.api("/api/config/check", {method: "POST", body}, 10000);
  assert.ok(!c.error, c.error);
  assert.strictEqual(c.model.devices.length, 8);
  const schema = await api(base, "/api/config/schema"), s = await api(base, "/api/status");
  const h = text(page.renderCardForm(schema, Object.assign(c, {text: t}), s));
  assert.match(h, /disks\/missing-7\.hda is not on the SD card/);
});

(async () => {
  let failed = 0;
  for (const [name, args, f] of tests) {
    const sim = await start(args);
    simBase = sim.base;
    try {
      await f(sim.base);
      console.log("ok   " + name);
    } catch (e) {
      failed++;
      console.log("FAIL " + name + "\n" + (e.stack || e.message));
    } finally {
      sim.stop();
    }
  }
  process.exit(failed ? 1 : 0);
})();
