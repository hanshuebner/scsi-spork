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
const sandbox = {module: {exports: {}}, AbortController, setTimeout, Date, Promise};
vm.runInNewContext(script, sandbox);
const page = sandbox.module.exports;
const data = (name) =>
  JSON.parse(fs.readFileSync(path.join(__dirname, "../../../crates/spork-web/testdata", name), "utf8"));
const text = (h) => h.replace(/<[^>]*>/g, "").replace(/&amp;/g, "&").replace(/\s+/g, " ").trim();
const tests = [];
const test = (name, f) => tests.push([name, f]);

test("web_80_board_in_sentences", () => {
  const t = text(page.boardText(data("status.json")));
  assert.match(t, /Emulates SCSI devices\. Answers SCSI IDs 0, 3, 4, 5 and 6\./);
  assert.match(t, /Hosts seen on the bus: ID 7\./);
  assert.match(t, /2 bus resets since power-up\./);
  assert.match(t, /Card configuration: spork\.toml; 1 message at the last load/);
  assert.match(t, /Board configuration: RAM disk on at ID 5, 256 KiB, set on this board; SD card passthrough off, default\./);
  assert.match(text(page.boardText(data("status-nocard.json"))), /RAM disk off, default; SD card passthrough off, default; factory defaults\./);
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

test("web_85_unused_ids_with_hosts", () => {
  assert.strictEqual(page.unusedLine(data("status.json")), "Not used: 1, 2 (7: host)");
  assert.strictEqual(page.unusedLine(data("status-nocard.json")), "Not used: 0, 1, 2, 3, 4, 5, 6, 7");
  assert.match(text(page.noImagesPanel(data("status-noimages.json"))),
    /No images found on the SD card\. The card is not presented on the SCSI bus because SD card passthrough is off\./);
  assert.strictEqual(page.noImagesPanel(data("status.json")), "");
});

test("web_75_no_card", () => {
  const s = data("status-nocard.json");
  assert.match(text(page.cardText(s)), /^No SD card/);
  assert.match(text(page.boardText(s)), /The board answers no SCSI ID until a card is inserted\./);
  assert.match(text(page.deviceRows(s)), /The board answers no SCSI ID until a card is inserted\./);
  assert.match(text(page.deviceRows(data("status-noimages.json"))), /No devices on the SCSI bus\./);
});

test("web_86_details", () => {
  const t = text(page.diagRows(data("status.json")));
  assert.match(t, /RP2350, 150\.0 MHz/);
  assert.match(t, /core 0 14\.7 KiB, core 1 1\.76 KiB/);
  assert.match(t, /120 checks, 0 removals, 0 insertions/);
  assert.match(t, /Board configuration4 saves/);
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
