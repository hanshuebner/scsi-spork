// Screenshots of the web page for the README (docs/images/web-*.png),
// taken in a headless Chromium against the web simulator, which serves
// CD-ROM images as the firmware does (--all-devices).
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
const out = process.argv[2] || path.join(root, "docs/images");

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

const shots = [
  {file: "web-status.png", scenario: "spork-toml", hash: "#status"},
  {file: "web-card.png", scenario: "spork-toml", hash: "#card/0"},
  {file: "web-files.png", scenario: "spork-toml", hash: "#card/images"},
  {file: "web-wifi.png", scenario: "spork-toml", hash: "#board/wifi"},
  {file: "web-log.png", scenario: "spork-toml", hash: "#log"},
  {file: "web-phone.png", scenario: "spork-toml", hash: "#status", width: 390, height: 844},
];

(async () => {
  fs.mkdirSync(out, {recursive: true});
  const browser = await chromium.launch({executablePath: findChromium()});
  try {
    for (const s of shots) {
      const sim = await startSim(["--scenario", s.scenario, "--all-devices"]);
      try {
        const page = await browser.newPage({viewport: {width: s.width || 1200, height: s.height || 900},
          deviceScaleFactor: s.width ? 2 : 1});
        await page.goto(sim.base + "/" + s.hash, {waitUntil: "domcontentloaded"});
        await page.waitForTimeout(1500);
        await page.screenshot({path: path.join(out, s.file)});
        await page.close();
        console.log("wrote", path.join(out, s.file));
      } finally {
        sim.stop();
      }
    }
  } finally {
    await browser.close();
  }
})().catch((e) => { console.error(e); process.exit(1); });
