// Screenshots of the web page for the user manual and the README
// (docs/manual/src/images/web-*.png), taken in a headless Chromium against
// the web simulator, which serves CD-ROM images as the firmware does
// (--all-devices). CI takes them afresh on every push to main and commits
// the ones that changed, so the views that change on their own (times,
// counters) are covered by a mask before the picture is taken.
//
//   cargo build -p spork-websim
//   npm ci --prefix crates/spork-websim/browser
//   node crates/spork-websim/browser/screenshots.cjs [OUTDIR]
"use strict";
const fs = require("fs");
const os = require("os");
const path = require("path");
const {spawn} = require("child_process");
const {chromium} = require("playwright-core");

const root = path.join(__dirname, "../../..");
const bin = process.env.SPORK_WEBSIM || path.join(root, "target/debug/spork-websim");
const out = process.argv[2] || path.join(root, "docs/manual/src/images");

function findChromium() {
  if (process.env.SPORK_CHROMIUM) return process.env.SPORK_CHROMIUM;
  const c = process.env.PLAYWRIGHT_BROWSERS_PATH || path.join(os.homedir(), ".cache/ms-playwright");
  let dirs = [];
  try { dirs = fs.readdirSync(c).filter((d) => /^chromium_headless_shell-\d+$/.test(d)); } catch (e) { return undefined; }
  dirs.sort((a, b) => +b.split("-")[1] - +a.split("-")[1]);
  for (const d of dirs) {
    for (const sub of fs.readdirSync(path.join(c, d))) {
      for (const exe of ["chrome-headless-shell", "headless_shell"]) {
        const p = path.join(c, d, sub, exe);
        if (fs.existsSync(p)) return p;
      }
    }
  }
  return undefined;
}

function startSim(args) {
  return new Promise((resolve, reject) => {
    const p = spawn(bin, ["--port", "0", "--seed", "7", ...args], {stdio: ["ignore", "pipe", "pipe"]});
    let buf = "";
    p.on("error", reject);
    p.stdout.on("data", (d) => {
      buf += d;
      const m = /listening on (http:\/\/[^\s]+)/.exec(buf);
      if (m) resolve({base: m[1].replace(/\/$/, ""), stop: () => p.kill()});
    });
  });
}

// The pictures show the version of the checkout, as a release would.
const version = /^version = "([^"]+)"/m.exec(fs.readFileSync(path.join(root, "Cargo.toml"), "utf8"))[1];
const board = ["--version", version, "--update-check", "off"];
const base = [...board, "--scenario", "spork-toml", "--all-devices"];
const shots = [
  {file: "web-status.png", args: base, hash: "#status"},
  {file: "web-card.png", args: base, hash: "#card/0"},
  {file: "web-files.png", args: base, hash: "#card/images"},
  {file: "web-wifi.png", args: base, hash: "#board/wifi"},
  {file: "web-log.png", args: base, hash: "#log"},
  {file: "web-firmware.png", args: [...base, "--update-check", "on"], hash: "#board/firmware", feed: true},
  // A copy that runs, its clock stopped a third of the way through.
  {file: "web-imaging.png", args: [...board, "--scenario", "disks", "--initiator", "auto", "--initiator-at", "7000"],
    hash: "#status"},
  {file: "web-phone.png", args: base, hash: "#status", width: 390, height: 844},
];

// The update feed, answered in the browser: one release newer than the
// simulator's version, so the view shows what an update looks like
// without asking updates.netzhansa.com.
async function fakeFeed(ctx) {
  const v = version.split(".").map(Number);
  const next = `${v[0]}.${v[1]}.${v[2] + 1}`;
  const feed = {releases: [{version: next, date: "2026-12-20",
    summary: "The release's summary, from its changelog.",
    sections: [{title: "New", notes: ["A new feature."]}, {title: "Fixed", notes: ["A fixed problem."]}],
    notes: ["A new feature.", "A fixed problem."],
    images: {rp2040: {url: `images/${next}.bin`, size: 1, sha256: "00"}, rp2350: {url: `images/${next}.bin`, size: 1, sha256: "00"}}}]};
  await ctx.route(/updates\.netzhansa\.com/, (route) => route.fulfill({status: 200,
    headers: {"Access-Control-Allow-Origin": "*"}, contentType: "application/json", body: JSON.stringify(feed)}));
}

// What changes from one run to the next (the uptime, the clock, the
// simulator's port, request counters) is set to fixed values just before
// the picture is taken.
const fixed = {
  Uptime: "2h 14m",
  Time: "2026-12-15 14:30:00 UTC+0",
  Links: "USB 10.83.0.1",
  Requests: "1,204 HTTP · 12 mDNS answers",
};
async function steady(page) {
  await page.evaluate((fixed) => {
    for (const dt of document.querySelectorAll("dt")) {
      const v = fixed[dt.textContent.trim()];
      if (v !== undefined && dt.nextElementSibling) dt.nextElementSibling.textContent = v;
    }
  }, fixed);
}

// A picture whose pixels differ from the one in place by no more than
// this many is left as it was, so that CI commits only real changes.
const TOLERANCE = 100;

// The number of pixels that differ between two PNG files, compared in the
// browser; -1 when the sizes differ.
async function differing(page, a, b) {
  return page.evaluate(async ([a, b]) => {
    const load = async (d) => { const i = new Image(); i.src = "data:image/png;base64," + d; await i.decode(); return i; };
    const [x, y] = [await load(a), await load(b)];
    if (x.width !== y.width || x.height !== y.height) return -1;
    const px = (i) => { const c = new OffscreenCanvas(i.width, i.height), g = c.getContext("2d");
      g.drawImage(i, 0, 0); return g.getImageData(0, 0, i.width, i.height).data; };
    const [p, q] = [px(x), px(y)];
    let n = 0;
    for (let k = 0; k < p.length; k += 4) if (p[k] !== q[k] || p[k + 1] !== q[k + 1] || p[k + 2] !== q[k + 2]) n++;
    return n;
  }, [a.toString("base64"), b.toString("base64")]);
}

(async () => {
  fs.mkdirSync(out, {recursive: true});
  const browser = await chromium.launch({executablePath: findChromium()});
  try {
    for (const s of shots) {
      const sim = await startSim(s.args);
      try {
        const ctx = await browser.newContext({viewport: {width: s.width || 1200, height: s.height || 900},
          deviceScaleFactor: s.width ? 2 : 1, colorScheme: "light", reducedMotion: "reduce"});
        if (s.feed) await fakeFeed(ctx);
        const page = await ctx.newPage();
        await page.goto(sim.base + "/" + s.hash, {waitUntil: "domcontentloaded"});
        await page.waitForTimeout(s.wait || 1500);
        await steady(page);
        const png = await page.screenshot({animations: "disabled", caret: "hide"});
        const file = path.join(out, s.file);
        const n = fs.existsSync(file) ? await differing(page, fs.readFileSync(file), png) : -1;
        await ctx.close();
        if (n >= 0 && n <= TOLERANCE) {
          console.log("kept", file, n ? `(${n} pixels differ)` : "");
        } else {
          fs.writeFileSync(file, png);
          console.log("wrote", file, n > 0 ? `(${n} pixels differ)` : "");
        }
      } finally {
        sim.stop();
      }
    }
  } finally {
    await browser.close();
  }
})().catch((e) => { console.error(e); process.exit(1); });
