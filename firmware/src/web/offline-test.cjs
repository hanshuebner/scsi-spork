// Checks the launch drive's offline page (USB-12, offline.html): the
// board export read into the form, the checks of each key's type and
// range, and the import file it writes. Run with
// `node firmware/src/web/offline-test.cjs`; the browser test
// (crates/spork-websim/browser) loads the page built by `buildPage`.
"use strict";
const fs = require("fs");
const path = require("path");
const vm = require("vm");
const assert = require("assert");

// The key list as build.rs makes it from the schema: the board's keys
// the forms show (WEB-100a).
const LEFT_OUT = ["speed-grade", "enable-front-panel", "update-id"];
function keysOf(schema) {
  return schema.fields.filter((f) => (f.s === "b" || f.s === "bd") && !LEFT_OUT.includes(f.k)).map((f) => [
    f.s === "bd" ? "system" : f.t, f.k, f.l, f.ty,
    f.max > f.min ? f.min : null, f.max > f.min ? f.max : null,
    f.n ? schema.lists[f.n] || null : null, f.sec ? 1 : 0]);
}
// The page as the firmware writes it: the key list and the board export
// as a JavaScript string.
function buildPage(schema, board) {
  const html = fs.readFileSync(path.join(__dirname, "offline.html"), "utf8");
  return html.replace('"@@KEYS@@"', JSON.stringify(keysOf(schema)))
    .replace('"@@BOARD@@"', JSON.stringify(board).replace(/</g, "\\x3c"));
}
const BOARD = `# spork-board.toml: board configuration of spork-1a2b
# firmware 0.1.8, save 3
# Copy to spork-board-import.toml to load it into a board.

[ramdisk]
id = 5
# size = "256K"
# type = "fixed"

[web]
hostname = "lab-spork"
# password = (set, not exported)
# usb-address = "10.83.0.1"

[wifi]
ssid = "</script>"
# password = (not set)
# security = "wpa2"

[time]
ntp-servers = ["pool.ntp.org", "10.0.0.1"]

[log]
keep = 5
`;
module.exports = {buildPage, keysOf, BOARD};

if (require.main === module) {
  const schema = JSON.parse(fs.readFileSync(path.join(__dirname, "../../../crates/spork-web/testdata/schema.json"), "utf8"));
  const html = buildPage(schema, BOARD);
  const script = html.match(/<script>([\s\S]*)<\/script>/)[1];
  assert.ok(!/<\/script>/i.test(script), "the export cannot close the script");
  const sandbox = {module: {exports: {}}, TextEncoder};
  vm.runInNewContext(script, sandbox);
  const p = sandbox.module.exports;
  const keys = keysOf(schema);
  const key = (id) => keys.find((k) => k[0] + "." + k[1] === id);
  const tests = [];
  const test = (name, f) => tests.push([name, f]);
  // Values from the page's context compare by their JSON.
  const same = (a, b) => assert.strictEqual(JSON.stringify(a), JSON.stringify(b));

  test("usb_12_reads_the_board_export", () => {
    const {set, def} = p.parseExport(BOARD);
    assert.strictEqual(set["ramdisk.id"], "5");
    assert.strictEqual(set["web.hostname"], '"lab-spork"');
    assert.strictEqual(def["web.password"], "(set, not exported)");
    assert.strictEqual(def["ramdisk.size"], '"256K"');
    assert.strictEqual(p.shown(set["wifi.ssid"]), "</script>");
    assert.strictEqual(p.shown(set["time.ntp-servers"]), "pool.ntp.org, 10.0.0.1");
    assert.strictEqual(p.shown(def["wifi.password"]), "");
  });

  test("usb_12_checks_type_and_range", () => {
    same(p.toml(key("log.keep"), "5"), {v: "5"});
    assert.match(p.toml(key("log.keep"), "21").error, /from 1 to 20/);
    assert.match(p.toml(key("ramdisk.id"), "x").error, /whole number/);
    same(p.toml(key("ramdisk.size"), "512K"), {v: '"512K"'});
    assert.match(p.toml(key("ramdisk.size"), "lots").error, /size/);
    assert.match(p.toml(key("web.usb-address"), "10.83.0.256").error, /IPv4/);
    assert.match(p.toml(key("web.hostname"), "a b").error, /letters, digits/);
    assert.match(p.toml(key("wifi.security"), "wep").error, /one of wpa2/);
    same(p.toml(key("time.ntp-servers"), "a.org, 10.0.0.1"), {v: '["a.org", "10.0.0.1"]'});
    same(p.toml(key("wifi.ssid"), 'my "lab"'), {v: '"my \\"lab\\""'});
  });

  test("usb_12_writes_the_import_file_without_empty_keys", () => {
    const {errors, text} = p.importText({"ramdisk.id": "3", "web.hostname": "", "wifi.password": "secret", "log.keep": "2"});
    same(errors, []);
    assert.strictEqual(text, '# spork-board-import.toml, written by OPEN-SPORK.html\n\n[ramdisk]\nid = 3\n\n[wifi]\npassword = "secret"\n\n[log]\nkeep = 2\n');
    same(p.importText({"log.keep": "0"}).errors, ["Older logs kept: from 1 to 20"]);
  });

  test("usb_12_has_no_external_references", () => {
    assert.doesNotMatch(html, /(src|href)\s*=\s*"(https?:)?\/\//);
    assert.ok(Buffer.byteLength(html) <= 16 * 1024, `${Buffer.byteLength(html)} bytes`);
  });

  let failed = 0;
  for (const [name, f] of tests) {
    try { f(); console.log("ok  ", name); } catch (e) { failed++; console.log("FAIL", name, "\n", e.stack); }
  }
  process.exit(failed ? 1 : 0);
}
