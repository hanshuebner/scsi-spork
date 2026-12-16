#!/usr/bin/env node
// page-uf2-image.cjs CHIP UF2 OUT [BIN]: the image the web page's
// "Install from a file…" makes of a .uf2 (WEB-172e), written to OUT.
// It runs the page's own conversion (`uf2Image` in
// firmware/src/web/index.html), so CI and the hardware suite install what
// a user's browser sends. With BIN, the image must equal BIN byte for
// byte: the .bin that tools/release-image.py wrote with the .uf2.
"use strict";
const fs = require("fs");
const path = require("path");
const vm = require("vm");

const [chip, uf2, out, bin] = process.argv.slice(2);
if (!chip || !uf2 || !out) {
  console.error("usage: page-uf2-image.cjs CHIP UF2 OUT [BIN]");
  process.exit(2);
}
const html = fs.readFileSync(path.join(__dirname, "../firmware/src/web/index.html"), "utf8");
const script = html.match(/<script>([\s\S]*)<\/script>/)[1];
const sandbox = {module: {exports: {}}, AbortController, setTimeout, Date, Promise, TextEncoder, TextDecoder, URL, URLSearchParams};
vm.runInNewContext(script, sandbox);
const file = fs.readFileSync(uf2);
const r = sandbox.module.exports.uf2Image(file.buffer.slice(file.byteOffset, file.byteOffset + file.length), chip);
if (r.error) {
  console.error(`${uf2}: ${r.error}`);
  process.exit(1);
}
const img = Buffer.from(r.image);
fs.writeFileSync(out, img);
if (bin) {
  const want = fs.readFileSync(bin);
  if (!img.equals(want)) {
    const at = [...img].findIndex((b, i) => b !== want[i]);
    console.error(`${uf2}: the page's image (${img.length} bytes) differs from ${bin} (${want.length} bytes)` +
      (at >= 0 ? ` from byte ${at}` : ""));
    process.exit(1);
  }
}
console.log(`${uf2}: the page sends ${img.length} bytes${bin ? `, the same as ${path.basename(bin)}` : ""}`);
