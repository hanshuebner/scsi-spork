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
const sandbox = {module: {exports: {}}, AbortController, setTimeout, Date, Promise, TextEncoder, TextDecoder};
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

// The SD card tab's working copy as loadConfig builds it.
async function cardModel(base) {
  const j = await api(base, "/api/config");
  if (j.error) return null;
  let t = j.file === "spork.toml" ? j.text : "", readonly = j.file === "bluescsi.ini";
  if (readonly) t = (await api(base, "/api/config?file=converted")).text;
  const c = await api(base, "/api/config/check", {method: "POST", body: "\n" + t});
  assert.ok(!c.error, c.error);
  return Object.assign(c, {text: t, rev: j.rev, readonly, ini: j.ini, toml: j.toml, source: j.source});
}

const tests = [];
const test = (name, args, f) => tests.push([name, args, f]);

test("web_80_web_81_disks_by_name", ["--scenario", "disks"], async (base) => {
  const s = await api(base, "/api/status");
  const t = text(page.boardRows(s));
  assert.match(t, /SCSI IDs0, 1, 2, 4/);
  assert.match(t, /Card configurationbuilt-in defaults ✓/);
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
  await api(base, `/api/board?rev=${rev}`, {method: "PUT", body: 'set ramdisk id 3\nset web password "webpw123"\n\n'});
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

test("web_104_web_140_card_forms", ["--scenario", "ini"], async (base) => {
  const schema = await api(base, "/api/config/schema"), s = await api(base, "/api/status");
  const c = await cardModel(base);
  assert.ok(c.readonly);
  const t = text(page.renderCardForm(schema, c, s));
  assert.match(t, /This configuration comes from bluescsi\.ini\. Convert it to a card configuration to edit it\./);
  assert.match(t, /ID 0/);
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

(async () => {
  let failed = 0;
  for (const [name, args, f] of tests) {
    const sim = await start(args);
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
