// The web page (firmware/src/web/index.html) in a headless Chromium
// against the web simulator (TST-8): what the browser loads, DOM events,
// timing and layout. Each test starts its own simulator; several run at
// once.
//
//   cargo build -p spork-websim
//   npm ci --prefix crates/spork-websim/browser
//   node crates/spork-websim/browser/page-browser-test.cjs [name-filter …]
//
// SPORK_WEBSIM names the simulator binary (default target/debug/spork-websim);
// SPORK_CHROMIUM a Chromium or Chrome headless shell, else the newest
// headless shell in the Playwright browser cache, else Playwright's own
// lookup. SPORK_BROWSER_JOBS sets how many tests run at once (default 4).
"use strict";
const fs = require("fs");
const os = require("os");
const path = require("path");
const assert = require("assert");
const {spawn} = require("child_process");
const {chromium} = require("playwright-core");

const root = path.join(__dirname, "../../..");
const bin = process.env.SPORK_WEBSIM || path.join(root, "target/debug/spork-websim");
const MIB = 1024 * 1024;

// The newest Chromium headless shell in Playwright's browser cache.
function findChromium() {
  if (process.env.SPORK_CHROMIUM) return process.env.SPORK_CHROMIUM;
  const caches = [process.env.PLAYWRIGHT_BROWSERS_PATH, path.join(os.homedir(), "Library/Caches/ms-playwright"),
    path.join(os.homedir(), ".cache/ms-playwright")].filter(Boolean);
  for (const c of caches) {
    let dirs;
    try { dirs = fs.readdirSync(c).filter((d) => /^chromium_headless_shell-\d+$/.test(d)); } catch (e) { continue; }
    dirs.sort((a, b) => +b.split("-")[1] - +a.split("-")[1]);
    for (const d of dirs) {
      for (const sub of fs.readdirSync(path.join(c, d))) {
        for (const exe of ["chrome-headless-shell", "headless_shell"]) {
          const p = path.join(c, d, sub, exe);
          if (fs.existsSync(p)) return p;
        }
      }
    }
  }
  return undefined;
}

function startSim(args) {
  return new Promise((resolve, reject) => {
    const page = process.env.SPORK_PAGE ? ["--page", process.env.SPORK_PAGE] : [];
    // The update question (WEB-172i) is answered "off" unless a test asks for it.
    const upd = args.includes("--update-check") ? [] : ["--update-check", "off"];
    const p = spawn(bin, ["--port", "0", "--seed", "7", ...page, ...upd, ...args], {stdio: ["ignore", "pipe", "pipe"]});
    let out = "", err = "";
    p.on("error", reject);
    p.on("exit", (code) => reject(new Error(`spork-websim ended (${code}): ${err}`)));
    p.stderr.on("data", (d) => { err += d; });
    p.stdout.on("data", (d) => {
      out += d;
      const m = /listening on (http:\/\/[^\s]+)/.exec(out);
      if (m) resolve({base: m[1].replace(/\/$/, ""), stop: () => p.kill()});
    });
  });
}

// A simulator control (docs/testing/web-simulator.md).
async function sim(base, route) {
  const r = await fetch(base + route, {method: "POST"});
  assert.ok(r.ok, `${route}: HTTP ${r.status}`);
  return r.json();
}
// A read of the API. The board closes a connection without an answer
// while all its workers are taken (WEB-16), some of them by the page
// under test: the read is repeated, as the page repeats a refused one.
async function api(base, route) {
  for (let i = 0; ; i++) {
    try {
      const r = await fetch(base + route, {cache: "no-store"});
      return await r.json();
    } catch (e) {
      if (i >= 4) throw e;
      await new Promise((r) => setTimeout(r, 200));
    }
  }
}
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
// The problems without those `re` matches, the browser's console line
// for each among them.
const except = (problems, re) => problems.filter((p) => !re.test(p));

const tests = [];
// `opts.args`: simulator options; `opts.problems: false` for a test that
// makes requests fail on purpose; `opts.viewport`; `opts.timezone`, the
// browser's IANA time zone.
const test = (name, opts, f) => tests.push({name, opts, f});

// Opens the page at `hash`; `problems` collects console errors, page
// errors, failed requests and error answers.
async function open(ctx, base, hash) {
  const page = await ctx.newPage();
  const problems = [];
  page.on("console", (m) => { if (m.type() === "error") problems.push(`console: ${m.text()}`); });
  page.on("pageerror", (e) => problems.push(`page error: ${e.message}`));
  // A request the page ends itself (the event request when the watched
  // view changes, those of a page that reloads) is aborted, not failed.
  page.on("requestfailed", (r) => {
    const why = r.failure() && r.failure().errorText;
    if (why !== "net::ERR_ABORTED") problems.push(`request failed: ${r.method()} ${r.url()} ${why}`);
  });
  page.on("response", (r) => { if (r.status() >= 400) problems.push(`HTTP ${r.status()}: ${r.request().method()} ${r.url()}`); });
  await page.goto(base + "/" + (hash ? "#" + hash : ""));
  return {page, problems};
}
const waitFor = (page, f, arg, ms = 10000) => page.waitForFunction(f, arg, {timeout: ms, polling: 50});
const connected = (page) => waitFor(page, () => document.getElementById("conn").textContent === "connected");
const text = (page, sel) => page.locator(sel).first().textContent();
// The SD card tab with its form loaded: the ID sub-tabs are there.
const cardLoaded = (page) => waitFor(page, () => document.querySelectorAll("#cSubs a.id").length > 0);
// The Images sub-tab with its list.
const filesLoaded = (page) => waitFor(page, () => !!document.querySelector("#cFiles table.files"));
const box = (page, sel) => page.locator(sel).first().evaluate((e) => { const r = e.getBoundingClientRect(); return {x: r.x, y: r.y, w: r.width, h: r.height}; });

// ---- Page load ----

const CHIPS = ["rp2040", "rp2350"];
const SCENARIOS = ["disks", "spork-toml", "ini", "both", "errors", "empty", "many", "native", "unformatted", "no-card"];

for (const chip of CHIPS) {
  for (const sc of SCENARIOS) {
    // The page loads without a console error or a failed request (no
    // favicon request, no refused heartbeat) and stays connected over
    // two heartbeats and an activity refresh.
    test(`tst_8_web_55_web_62_clean_load_${chip}_${sc}`, {args: ["--chip", chip, "--scenario", sc]}, async ({base, ctx}) => {
      const {page, problems} = await open(ctx, base, "");
      await connected(page);
      await waitFor(page, () => document.getElementById("devs").children.length > 0);
      await page.waitForTimeout(2500);
      assert.strictEqual(await text(page, "#conn"), "connected");
      // The headless shell fetches no icon; a desktop browser fetches the
      // page's icon, else /favicon.ico, and logs an error when that fails.
      const icon = await page.evaluate(async () => {
        const l = document.querySelector('link[rel~="icon"]');
        const url = l ? l.href : new URL("/favicon.ico", location.href).href;
        const r = await fetch(url).catch((e) => ({ok: false, status: String(e)}));
        return {url: url.slice(0, 60), ok: r.ok, status: r.status};
      });
      assert.ok(icon.ok, `the icon ${icon.url} does not load: ${icon.status}`);
      return problems;
    });
  }
}

// Every tab loads cleanly on the RP2040's two workers.
test("tst_8_web_16_web_62_every_tab_rp2040", {args: ["--chip", "rp2040", "--scenario", "spork-toml"]}, async ({base, ctx}) => {
  const {page, problems} = await open(ctx, base, "board");
  await waitFor(page, () => !!document.querySelector("#bForm .grp"));
  await page.goto(base + "/#card/0");
  await cardLoaded(page);
  await page.goto(base + "/#card/images");
  await filesLoaded(page);
  await page.goto(base + "/#log/ram");
  await waitFor(page, () => document.getElementById("logText").textContent.length > 0);
  await page.waitForTimeout(2200);
  assert.strictEqual(await text(page, "#conn"), "connected");
  return problems;
});

// ---- Initiator mode (WEB-176 to WEB-179) ----

// Manual imaging: the scan's devices, a copy started under a name of the
// user's, its progress, Stop, and no configuration tabs while it runs.
test("web_176_web_177_web_178_manual_imaging_rp2040", {args: ["--chip", "rp2040", "--scenario", "disks", "--initiator", "manual"]}, async ({base, ctx}) => {
  const {page, problems} = await open(ctx, base, "");
  await connected(page);
  await waitFor(page, () => !document.getElementById("imaging").hidden && document.getElementById("devsGrp").hidden);
  await waitFor(page, () => !!document.querySelector('[data-ini-image="4"]'));
  assert.match(await text(page, "#imaging"), /QUANTUM FIREBALL1080S/);
  // WEB-80: the board says it is the initiator and serves no ID.
  assert.match(await page.locator("body").innerText(), /Role\s+initiator, copies the devices on the bus/);
  assert.doesNotMatch(await page.locator("body").innerText(), /SCSI IDs\s/);
  await page.click('[data-ini-image="4"]');
  await waitFor(page, () => !!document.getElementById("iniName"));
  assert.strictEqual(await page.inputValue("#iniName"), "HD40_imaged.hda");
  // A name the card can't take keeps Start off.
  await page.fill("#iniName", "bad:name.hda");
  assert.ok(await page.isDisabled("#iniStart"));
  await page.fill("#iniName", "My disk.hda");
  // The view's updates leave the cursor in the field.
  await page.waitForTimeout(1500);
  assert.strictEqual(await page.evaluate(() => document.activeElement.id), "iniName");
  assert.ok(!(await page.isDisabled("#iniStart")));
  await page.click("#iniStart");
  await waitFor(page, () => /Copying SCSI ID 4 to My disk\.hda/.test(document.getElementById("iniDlg").textContent));
  await waitFor(page, () => document.querySelector("#iniDlg progress") && document.querySelector("#iniDlg progress").value > 0);
  // WEB-176: the figures change, the layout stays.
  const boxes = () => page.evaluate(() => JSON.stringify([...document.querySelectorAll("#iniDlg > div, #iniDlg progress, #iniDlg dt, #iniDlg button")].map((e) => {
    const r = e.getBoundingClientRect();
    return [r.left, r.top, e.tagName === "DT" ? 0 : r.width, r.height].map(Math.round);
  })));
  for (const width of [1000, 390]) {
    const was = page.viewportSize();
    await page.setViewportSize({width, height: 800});
    const first = await boxes(), said = await text(page, "#iniDlg");
    await waitFor(page, (t) => document.getElementById("iniDlg").innerText !== t, said);
    assert.strictEqual(await boxes(), first);
    assert.ok(await page.evaluate(() => [...document.querySelectorAll("#iniDlg dd")].every((e) => e.scrollWidth <= e.clientWidth)), `figures fit at ${width}`);
    if (process.env.SHOTS) await page.screenshot({path: `${process.env.SHOTS}/copy-${width}.png`});
    await page.setViewportSize(was);
  }
  // WEB-178: no configuration while the copy runs.
  assert.ok(await page.locator('nav.tabs a[data-tab="board"]').isHidden());
  assert.ok(await page.locator('nav.tabs a[data-tab="card"]').isHidden());
  assert.strictEqual(await page.locator("[data-ini-image]").count(), 0);
  // Hidden, the dialog leaves the page usable; the row brings it back.
  await page.click("#iniHide");
  assert.ok(await page.locator("#iniDlg").isHidden());
  await page.click("#iniShow");
  // INI-006: Stop asks; the copy goes on until the answer.
  await page.click("#iniStop");
  await page.click("#iniGoOn");
  await page.click("#iniStop");
  assert.ok(!(await page.isChecked("#iniKeep")));
  // The choice stays through the view's updates.
  await page.check("#iniKeep");
  await page.waitForTimeout(1500);
  assert.ok(await page.isChecked("#iniKeep"));
  await page.uncheck("#iniKeep");
  await page.click("#iniEnd");
  await waitFor(page, () => /Stopped the copy of SCSI ID 4 and deleted My disk\.hda/.test(document.getElementById("iniDlg").textContent));
  assert.ok(await page.locator('nav.tabs a[data-tab="board"]').isVisible());
  await page.click("#iniClose");
  assert.ok(!!(await page.$('[data-ini-image="3"]')));
  // WEB-177a: the unit stops and starts.
  await page.click('[data-ini-unit="4"][data-start="0"]');
  await waitFor(page, () => /FIREBALL1080S.*stopped/.test(document.getElementById("imaging").textContent));
  await page.click('[data-ini-unit="4"][data-start="1"]');
  await waitFor(page, () => !!document.querySelector('[data-ini-unit="4"][data-start="0"]'));
  // WEB-165a: the file list says that no image is served.
  await page.evaluate(() => { location.hash = "#card/images"; });
  await waitFor(page, () => /serves no images[^]*Set up for/.test(document.getElementById("card-tab").textContent));
  return problems;
});

// Automatic imaging: the copy runs on its own, with no start buttons.
test("web_176_automatic_imaging_rp2350", {args: ["--chip", "rp2350", "--scenario", "disks", "--initiator", "auto"]}, async ({base, ctx}) => {
  const {page, problems} = await open(ctx, base, "");
  await connected(page);
  await waitFor(page, () => /Copying SCSI ID 4 to HD40_imaged\.hda/.test(document.getElementById("iniDlg").textContent));
  assert.strictEqual(await page.locator("[data-ini-image]").count(), 0);
  assert.match(await text(page, "#imaging"), /every device it finds/);
  return problems;
});

// ---- Uploads (WEB-170, WEB-167) ----

async function uploadThroughPage(page, name, size) {
  const buf = Buffer.alloc(size);
  for (let i = 0; i < size; i += 4096) buf.writeUInt32LE(i, i);
  await page.setInputFiles("#fUpload", {name, mimeType: "application/octet-stream", buffer: buf});
}

for (const chip of CHIPS) {
  // A file of several MiB uploads through the Images sub-tab and appears
  // with its size.
  test(`web_170_upload_of_megabytes_${chip}`, {args: ["--chip", chip, "--scenario", "disks"]}, async ({base, ctx}) => {
    const {page, problems} = await open(ctx, base, "card/images");
    await filesLoaded(page);
    const size = 5 * MIB + 12345;
    await uploadThroughPage(page, "Big.hda", size);
    // The transfer ends as uploaded, failed or cancelled.
    await waitFor(page, () => !!document.querySelector("#fXfer li .ok, #fXfer li .bad") || /cancelled/.test(document.getElementById("fXfer").textContent), null, 60000);
    assert.match(await text(page, "#fXfer"), /Big\.hda: uploaded, 5\.01 MiB/);
    await waitFor(page, () => [...document.querySelectorAll("#cFiles table.files tr")].some((r) => /Big\.hda/.test(r.textContent)));
    const row = await page.locator("#cFiles table.files tr", {hasText: "Big.hda"}).textContent();
    assert.match(row, /5\.01 MiB/);
    const j = await api(base, "/api/files?dir=&from=0");
    const e = j.entries.find((x) => x.n === "Big.hda");
    assert.ok(e, "Big.hda is on the card");
    assert.strictEqual(e.s, size);
    assert.ok(!j.entries.some((x) => x.n === "Big.hda.part"));
    return problems;
  });
}

// While an upload runs, the row's bar and fields keep their places and
// widths, and each figure its right edge, as the numbers change (WEB-167).
test("web_167_upload_row_keeps_its_layout", {args: ["--chip", "rp2040", "--scenario", "disks"]}, async ({base, ctx}) => {
  const {page, problems} = await open(ctx, base, "card/images");
  await filesLoaded(page);
  // Each piece waits for the bus, so the upload takes a few seconds.
  await sim(base, "/sim/link?busy=4");
  await page.evaluate(() => {
    window.rowSamples = [];
    const r1 = (v) => Math.round(v * 10) / 10;
    // The right edge of an element's visible text; null without text.
    const textRight = (c) => {
      const shown = c.querySelector(":scope > span:not(.xg)") || c;
      if (!shown.textContent.trim()) return null;
      const range = document.createRange();
      range.selectNodeContents(shown);
      return r1(range.getBoundingClientRect().right);
    };
    const take = () => {
      const li = document.querySelector("#fXfer li");
      if (li && li.querySelector("progress")) {
        window.rowSamples.push({text: li.textContent, fields: [...li.children].map((c) => {
          const r = c.getBoundingClientRect();
          return {el: c.tagName + "." + c.className, left: r1(r.left), width: r1(r.width), textRight: c.tagName === "PROGRESS" ? null : textRight(c)};
        })});
      }
      if (!li || li.querySelector("progress") || window.rowSamples.length === 0) requestAnimationFrame(take);
    };
    requestAnimationFrame(take);
  });
  await uploadThroughPage(page, "Slow.hda", 3 * MIB);
  await waitFor(page, () => /Slow\.hda: uploaded/.test(document.getElementById("fXfer").textContent), null, 60000);
  const samples = await page.evaluate(() => window.rowSamples);
  const texts = new Set(samples.map((s) => s.text));
  assert.ok(texts.size >= 4, `the row showed ${texts.size} different values: ${[...texts].join(" | ")}`);
  const first = samples[0].fields;
  // A figure's right edge, from the first sample that shows it.
  const rights = {};
  for (const s of samples) {
    assert.deepStrictEqual(s.fields.map(({el, left, width}) => ({el, left, width})), first.map(({el, left, width}) => ({el, left, width})),
      `"${s.text}" moved the row's fields from "${samples[0].text}"`);
    s.fields.forEach((f, i) => {
      if (f.textRight == null) return;
      if (!(i in rights)) rights[i] = [f.textRight, s.text];
      assert.strictEqual(f.textRight, rights[i][0], `${f.el}: its figure ends at ${f.textRight} in "${s.text}", at ${rights[i][0]} in "${rights[i][1]}"`);
    });
  }
  return problems;
});

// ---- Reloads on a link that is briefly gone (WEB-62) ----

for (const chip of CHIPS) {
  // Reloaded while the device does not answer for 2.5 s, the SD card
  // tab's file list and form load once it answers again.
  test(`web_62_reload_while_unreachable_${chip}`, {args: ["--chip", chip, "--scenario", "spork-toml"], problems: false}, async ({base, ctx}) => {
    const {page} = await open(ctx, base, "card/images");
    await filesLoaded(page);
    await sim(base, "/sim/link?outage=2500");
    await page.reload();
    await filesLoaded(page);
    await cardLoaded(page);
    assert.doesNotMatch(await text(page, "#cFiles"), /Not connected/);
    await page.evaluate(() => { location.hash = "#card/1"; });
    await waitFor(page, () => document.querySelectorAll("#cForm .grp").length > 0);
    assert.doesNotMatch(await text(page, "#cState"), /Not connected/);
    await connected(page);
  });
}

// Reloaded while every answer takes 0.7 s, the SD card tab loads on the
// RP2040's two workers (WEB-16). Until the board notices that the old
// page's connections ended, the new page may find both workers taken and
// a connection refused, which the page repeats.
test("web_16_web_62_reload_while_slow_rp2040", {args: ["--chip", "rp2040", "--scenario", "spork-toml"]}, async ({base, ctx}) => {
  const {page, problems} = await open(ctx, base, "card/images");
  await filesLoaded(page);
  await sim(base, "/sim/link?slow=700");
  await page.reload();
  await waitFor(page, () => !!document.querySelector("#cFiles table.files"), null, 20000);
  await cardLoaded(page);
  assert.doesNotMatch(await text(page, "#cFiles"), /Not connected/);
  return except(problems, /ERR_EMPTY_RESPONSE/);
});

// The header says "reconnecting…" within 3 s of the link going away,
// dims the content, and is connected again when the link returns.
test("web_62_reconnecting_within_3_s", {args: ["--scenario", "disks"], problems: false}, async ({base, ctx}) => {
  const {page} = await open(ctx, base, "");
  await connected(page);
  await sim(base, "/sim/link?unplugged=1");
  const t0 = Date.now();
  await waitFor(page, () => /^reconnecting…/.test(document.getElementById("conn").textContent), null, 5000);
  assert.ok(Date.now() - t0 <= 3500, `reconnecting… after ${Date.now() - t0} ms`);
  assert.ok(await page.evaluate(() => document.body.classList.contains("offline")));
  await sim(base, "/sim/link?unplugged=0");
  await connected(page);
  assert.ok(!(await page.evaluate(() => document.body.classList.contains("offline"))));
});

// ---- Rename for ID (WEB-166, WEB-104, WEB-165) ----

// In compatible mode "Rename for ID…" gives a file the name of a free ID:
// that ID's tab is no longer dimmed and its page shows the image.
test("web_166_web_104_web_165_rename_for_id", {args: ["--scenario", "disks"]}, async ({base, ctx}) => {
  const {page, problems} = await open(ctx, base, "card/images");
  await filesLoaded(page);
  await cardLoaded(page);
  assert.ok(await page.locator('#cSubs a[data-sub="5"]').evaluate((a) => a.classList.contains("dim")), "ID 5 starts unused");
  await page.check('[data-pick="HD1_512.hda"]');
  await page.click('button[data-fa="renameid"]');
  await page.selectOption("#fId", "5");
  await waitFor(page, () => document.getElementById("fNew") && document.getElementById("fNew").textContent === "HD5.hda");
  await page.click('button[data-fd="renameid-go"]');
  await waitFor(page, () => /Renamed HD1_512\.hda to HD5\.hda/.test(document.getElementById("fMsg").textContent));
  await waitFor(page, () => {
    const a = document.querySelector('#cSubs a[data-sub="5"]');
    return a && !a.classList.contains("dim");
  });
  await waitFor(page, () => [...document.querySelectorAll("#cFiles tr")].some((r) => /HD5\.hda/.test(r.textContent) && /ID 5/.test(r.textContent)));
  await page.click('#cSubs a[data-sub="5"]');
  await waitFor(page, () => /HD5\.hda/.test(document.getElementById("cForm").textContent));
  assert.doesNotMatch(await text(page, "#cForm"), /not used/);
  assert.ok(await page.locator('#cSubs a[data-sub="1"]').evaluate((a) => a.classList.contains("dim")), "ID 1 is unused now");
  return problems;
});

// ---- Conversion to native mode (WEB-145, WEB-102) ----

for (const sc of ["disks", "spork-toml"]) {
  // Converted to native mode on the RP2040, the SD card tab shows its
  // form with the ID tabs and no error line. The plan and the run each
  // restart the device (SCF-81, SCF-85, PLT-057b), so requests fail
  // while it is away: the problems are not counted.
  test(`web_145_web_102_convert_to_native_rp2040_${sc}`, {args: ["--chip", "rp2040", "--scenario", sc], problems: false}, async ({base, ctx}) => {
    const {page, problems} = await open(ctx, base, "card/system");
    await cardLoaded(page);
    await page.click('button[data-convert="native"]');
    await waitFor(page, () => !!document.querySelector('#cConv button[data-cv="run"]:not([disabled])'), null, 15000);
    await page.click('#cConv button[data-cv="run"]');
    await waitFor(page, () => /Converted/.test(document.getElementById("cConv").textContent), null, 20000);
    // The form in native mode, or the line that says why it is missing.
    await waitFor(page, () => (/Native mode/.test(document.getElementById("cForm").textContent) && document.querySelectorAll("#cSubs a.id").length > 0) ||
      /HTTP|error|fit|Not connected/i.test(document.getElementById("cState").textContent), null, 10000);
    const state = await text(page, "#cState");
    assert.doesNotMatch(state, /HTTP|error|fit|Not connected/i, state);
    assert.match(await text(page, "#cForm"), /The card configuration assigns every device/);
    assert.strictEqual(await page.locator("#cSubs a.id").count(), 8);
    // Each ID's page loads.
    await page.click('#cSubs a[data-sub="0"]');
    await waitFor(page, () => /ID 0/.test(document.getElementById("cForm").textContent));
    assert.doesNotMatch(await text(page, "#cState"), /HTTP|error/i);
    return problems;
  });
}

// ---- Text view (WEB-120, WEB-115) ----

// "Edit as text" and back changes nothing; an edit in the text saves the
// file as typed, byte for byte, its first line a comment as in a
// converted bluescsi.ini.
test("web_120_web_115_text_view_keeps_the_file", {args: ["--scenario", "spork-toml"]}, async ({base, ctx}) => {
  const before = (await api(base, "/api/config")).text;
  assert.match(before, /^# /);
  const {page, problems} = await open(ctx, base, "card/system");
  await cardLoaded(page);
  const settled = () => waitFor(page, () => !/checking/.test(document.getElementById("cState").textContent));
  await page.click("#cText");
  await waitFor(page, (t) => document.getElementById("cTextArea").value === t, before);
  await page.waitForTimeout(600);
  await settled();
  await page.click("#cText");
  await page.waitForTimeout(600);
  await settled();
  assert.doesNotMatch(await text(page, "#cState"), /change/);
  assert.strictEqual(await page.evaluate("card.text"), before);
  // An edit in the text, saved.
  await page.click("#cText");
  const edited = before.replace("debug = false", "debug = true");
  assert.notStrictEqual(edited, before);
  await page.fill("#cTextArea", edited);
  await waitFor(page, () => /1 change/.test(document.getElementById("cState").textContent));
  await page.click("#cSave");
  await waitFor(page, () => /Saved the card configuration|Not saved/.test(document.getElementById("cResult").textContent) ||
    !document.getElementById("ask").hidden, null, 10000);
  if (await page.locator("#ask").isVisible()) await page.click('#ask button:has-text("Save")');
  await waitFor(page, () => /Saved the card configuration/.test(document.getElementById("cResult").textContent), null, 10000);
  assert.strictEqual((await api(base, "/api/config")).text, edited);
  return problems;
});

// The board configuration's text view: there and back changes nothing;
// an edit in the text saves as typed (WEB-120, WEB-115).
test("web_120_web_115_board_text_view_keeps_the_text", {args: ["--scenario", "disks"]}, async ({base, ctx}) => {
  await sim(base, "/sim/board?key=time.from-browser&value=false");
  const before = (await api(base, "/api/board")).text;
  const {page, problems} = await open(ctx, base, "board/settings");
  await waitFor(page, () => !!document.querySelector('#bForm [data-f]'));
  await page.click("#bText");
  await waitFor(page, (t) => document.getElementById("bTextArea").value === t, before);
  await page.waitForTimeout(600);
  await page.click("#bText");
  await page.waitForTimeout(600);
  assert.ok(await page.locator("#bSave").isDisabled(), "nothing to save");
  await page.click("#bText");
  const edited = before.replace("from-browser = false", "from-browser = true");
  assert.notStrictEqual(edited, before);
  await page.fill("#bTextArea", edited);
  await waitFor(page, () => !document.getElementById("bSave").disabled);
  await page.click("#bSave");
  await waitFor(page, () => /Saved the board configuration/.test(document.getElementById("bResult").textContent), null, 10000);
  assert.strictEqual((await api(base, "/api/board")).text, edited);
  return problems;
});

// A downloaded board configuration imports: the report first, kept while
// status changes draw the tab anew, then Import saves it (WEB-152).
test("web_152_board_import", {args: ["--scenario", "disks"]}, async ({base, ctx}) => {
  await sim(base, "/sim/board?key=time.from-browser&value=false");
  const exported = (await api(base, "/api/board")).text;
  await sim(base, "/sim/board?key=time.from-browser");
  assert.doesNotMatch((await api(base, "/api/board")).text, /from-browser/);
  const {page, problems} = await open(ctx, base, "board/backup");
  // The form is drawn anew with each status change: a file set on an
  // input that is replaced before its change event lands is set again.
  for (let i = 0; ; i++) {
    await page.locator("#bImportFile").waitFor({state: "attached"});
    await page.setInputFiles("#bImportFile", {name: "board.toml", mimeType: "text/plain", buffer: Buffer.from(exported)});
    try { await page.locator("#bImportGo").waitFor({state: "visible", timeout: 3000}); break; } catch (e) {
      if (i >= 2 || await page.evaluate(() => !!document.getElementById("bImport").textContent)) throw e;
    }
  }
  await sim(base, "/sim/activity?on=1");
  await page.waitForTimeout(3000);
  await page.click("#bImportGo");
  await waitFor(page, () => /Imported and saved/.test(document.getElementById("bImport").textContent), null, 10000);
  assert.match((await api(base, "/api/board")).text, /from-browser = false/);
  return problems;
});

// A bluescsi.ini converts into spork.toml, the form then editable (WEB-140).
test("web_140_convert_bluescsi_ini", {args: ["--scenario", "ini"]}, async ({base, ctx}) => {
  assert.strictEqual((await api(base, "/api/config")).file, "bluescsi.ini");
  const {page, problems} = await open(ctx, base, "card/system");
  await page.locator("#cConvert").waitFor({state: "visible", timeout: 10000});
  await page.click("#cConvert");
  await page.click('#ask button:has-text("Convert")');
  await waitFor(page, () => /Card configuration written/.test(document.getElementById("cResult").textContent), null, 10000);
  const j = await api(base, "/api/config");
  assert.strictEqual(j.file, "spork.toml");
  assert.match(j.text, /QUANTUM/);
  await waitFor(page, () => !document.getElementById("cConvert"), null, 10000);
  return problems;
});

// A blank image is created from the Images sub-tab with its size, then
// deleted (WEB-163, WEB-171).
test("web_163_web_171_blank_image_created_and_deleted", {args: ["--scenario", "disks"]}, async ({base, ctx}) => {
  const {page, problems} = await open(ctx, base, "card/images");
  await filesLoaded(page);
  await page.click('button[data-fd="blank"]');
  await page.locator("#nName").waitFor({state: "visible"});
  await page.fill("#nName", "Blank.hda");
  await page.fill("#nSize", "2");
  await page.selectOption("#nUnit", "M");
  await page.click("#nCreate");
  await waitFor(page, () => /Blank\.hda: written/.test((document.getElementById("fDlg") || {}).textContent || ""), null, 20000);
  let e = (await api(base, "/api/files?dir=&from=0")).entries.find((x) => x.n === "Blank.hda");
  assert.ok(e, "Blank.hda is on the card");
  assert.strictEqual(e.s, 2 * MIB);
  await page.click('button[data-fd="close"]');
  await waitFor(page, () => [...document.querySelectorAll("#cFiles table.files tr")].some((r) => /Blank\.hda/.test(r.textContent)));
  await page.check('[data-pick="Blank.hda"]');
  await page.click('button[data-fa="delete"]');
  await page.click('#ask button:has-text("Delete")');
  await waitFor(page, () => /Deleted Blank\.hda/.test(document.getElementById("cFiles").textContent), null, 10000);
  e = (await api(base, "/api/files?dir=&from=0")).entries.find((x) => x.n === "Blank.hda");
  assert.ok(!e, "Blank.hda is gone");
  return problems;
});

// Several files go in one deletion; one a target has open stays and is
// named, and the board's own files are left out (WEB-171f).
test("web_171f_several_files_deleted_at_once", {args: ["--scenario", "disks"]}, async ({base, ctx}) => {
  for (const n of ["one.img", "two.img"]) await fetch(`${base}/api/files/upload?path=${n}&offset=0&size=3`, {method: "POST", body: "abc"});
  const {page, problems} = await open(ctx, base, "card/images");
  await filesLoaded(page);
  assert.ok(await page.isDisabled('#fBar button:has-text("Delete")'));
  for (const n of ["one.img", "two.img", "HD0_512.hda", "log.txt"]) await page.check(`[data-pick="${n}"]`);
  assert.strictEqual(await page.evaluate(() => document.activeElement.dataset.pick), "log.txt");
  assert.match(await text(page, "#fBar"), /4 selected/);
  await page.click('button[data-fa="delete"]');
  assert.match(await text(page, "#ask"), /Delete these 3 entries\?[^]*the board needs them: log\.txt/);
  await page.click('#ask button:has-text("Delete")');
  await waitFor(page, () => /Deleted 2 of 3 entries[^]*HD0_512\.hda: .*ID 0 has it open/.test(document.getElementById("fMsg").textContent), null, 10000);
  const names = (await api(base, "/api/files?dir=&from=0")).entries.map((e) => e.n);
  assert.ok(!names.includes("one.img") && !names.includes("two.img"));
  assert.ok(names.includes("HD0_512.hda") && names.includes("log.txt"));
  // All, then none.
  await page.check("#fAll");
  assert.strictEqual(await page.locator("[data-pick]:not(:checked)").count(), 0);
  await page.uncheck("#fAll");
  assert.strictEqual(await page.locator("[data-pick]:checked").count(), 0);
  // The bar stays below the header while the list scrolls, and a phone
  // shows the checkboxes.
  for (const width of [1000, 390]) {
    await page.setViewportSize({width, height: 420});
    await page.locator("[data-pick]").first().scrollIntoViewIfNeeded();
    assert.ok(await page.locator("[data-pick]").first().isVisible(), `checkbox at ${width}`);
    await page.evaluate(() => scrollTo(0, document.body.scrollHeight));
    await page.waitForTimeout(200);
    const at = await page.evaluate(() => {
      const y = (id) => document.getElementById(id).getBoundingClientRect();
      return {bar: y("fBar").top, subs: y("cSubs").bottom};
    });
    assert.ok(at.bar >= at.subs - 1, `${width}: ${JSON.stringify(at)}`);
  }
  // The browser logs the refusal of the open image.
  return except(problems, /409/);
});

// A state answer that comes while the form is filled leaves its input, the
// focus and a click under way (WEB-163), and updates what surrounds it.
test("web_163_state_answer_leaves_the_blank_image_form", {args: ["--scenario", "disks"]}, async ({base, ctx}) => {
  const {page, problems} = await open(ctx, base, "card/images");
  await filesLoaded(page);
  await page.click('button[data-fd="blank"]');
  const name = await page.waitForSelector("#nName"), create = await page.waitForSelector("#nCreate");
  const answer = (free) => page.evaluate(async (free) => {
    const real = api;
    api = async (...a) => a[0] === "/api/images/state" ? {free, counting: false, create: null} : real(...a);
    try { await filesState(); } finally { api = real; }
  }, free);
  await name.fill("Blank.hda");
  await answer(5 * MIB);
  assert.match(await page.textContent("#fDlg"), /5(\.0)? MiB free/);
  await page.keyboard.type("x");
  assert.strictEqual(await page.inputValue("#nName"), "Blank.hdax");
  await page.fill("#nSize", "");
  await create.hover();
  await page.mouse.down();
  await answer(6 * MIB);
  await page.mouse.up();
  assert.match(await page.textContent("#nMsg"), /Enter a size/);
  assert.match(await page.textContent("#fDlg"), /6(\.0)? MiB free/);
  assert.strictEqual(await page.locator("#fDlg button[data-fd=close]").count(), 1);
  return problems;
});

// ---- Page notice (WEB-62a, WEB-75) ----

// The restart notice floats at the top right under the tabs; the content
// stays where it is when the notice comes and goes; × closes it.
test("web_62a_notice_floats_and_closes", {args: ["--scenario", "disks"], problems: false}, async ({base, ctx}) => {
  const {page} = await open(ctx, base, "");
  await connected(page);
  await waitFor(page, () => document.getElementById("devs").children.length > 0);
  const before = await box(page, "#status .cols");
  await sim(base, "/sim/restart");
  await waitFor(page, () => !document.getElementById("notice").hidden, null, 15000);
  assert.match(await text(page, "#notice"), /The device restarted/);
  await connected(page);
  const during = await box(page, "#status .cols");
  assert.deepStrictEqual(during, before, "the content moved when the notice appeared");
  const n = await box(page, "#notice"), tabs = await box(page, ".top");
  const vw = page.viewportSize().width;
  assert.ok(n.y >= tabs.y + tabs.h, `the notice (top ${n.y}) is under the tabs (bottom ${tabs.y + tabs.h})`);
  assert.ok(n.y - (tabs.y + tabs.h) <= 24, `the notice sits right under the tabs (${n.y - (tabs.y + tabs.h)} px)`);
  assert.ok(vw - (n.x + n.w) <= 32 && n.x > vw / 2, `the notice is at the right: ${JSON.stringify(n)} in ${vw}`);
  const style = await page.locator("#notice").evaluate((e) => getComputedStyle(e).position);
  assert.strictEqual(style, "fixed");
  await page.getByRole("button", {name: "Close"}).click();
  await waitFor(page, () => document.getElementById("notice").hidden);
  assert.deepStrictEqual(await box(page, "#status .cols"), before, "the content moved when the notice went");
});

// "SD card removed" shows on the SD card tab when the card goes, and goes
// when a card is inserted again. A list of images asked for while no card
// is in the slot is answered 503.
test("web_62a_web_75_card_removed_notice_goes_on_insert", {args: ["--scenario", "spork-toml"]}, async ({base, ctx}) => {
  const {page, problems} = await open(ctx, base, "card/1");
  await cardLoaded(page);
  await sim(base, "/sim/card?present=0");
  await waitFor(page, () => !document.getElementById("notice").hidden && /SD card removed/.test(document.getElementById("notice").textContent));
  await waitFor(page, () => /No SD card/.test(document.getElementById("cState").textContent));
  await sim(base, "/sim/card?present=1");
  await waitFor(page, () => document.getElementById("notice").hidden);
  await cardLoaded(page);
  await waitFor(page, () => !/No SD card/.test(document.getElementById("cState").textContent));
  return except(problems, /HTTP 503: POST \S+\/api\/images\?|status of 503/);
});

// ---- Layout and navigation ----

// At 360 px the page needs no horizontal scrolling on any tab (WEB-63).
test("web_63_no_horizontal_scrolling_at_360_px", {args: ["--scenario", "spork-toml"], viewport: {width: 360, height: 740}}, async ({base, ctx}) => {
  const {page, problems} = await open(ctx, base, "");
  await waitFor(page, () => document.getElementById("devs").children.length > 0);
  const wide = () => page.evaluate(() => document.documentElement.scrollWidth - document.documentElement.clientWidth);
  const views = [["status", null], ["board/passthrough", "#bForm .grp"], ["board/wifi", "#bForm .grp"], ["card/1", "#cForm .grp"],
    ["card/system", "#cForm .grp"], ["card/images", "#cFiles table.files"], ["log/ram", null]];
  for (const [hash, sel] of views) {
    await page.evaluate((h) => { location.hash = "#" + h; }, hash);
    if (sel) await page.waitForSelector(sel);
    await page.waitForTimeout(100);
    assert.ok(await wide() <= 0, `#${hash} scrolls ${await wide()} px sideways`);
  }
  return problems;
});

// A reload keeps the tab and sub-tab of the URL fragment (WEB-61, WEB-64).
test("web_61_web_64_reload_keeps_the_sub_tab", {args: ["--scenario", "spork-toml"]}, async ({base, ctx}) => {
  const {page, problems} = await open(ctx, base, "card/system");
  await cardLoaded(page);
  await page.reload();
  await cardLoaded(page);
  assert.strictEqual(await text(page, "#cSubs a.on"), "System");
  assert.ok(await page.locator("#card-tab").evaluate((e) => e.classList.contains("on")));
  await page.goto(base + "/#board/wifi");
  await page.reload();
  await waitFor(page, () => !!document.querySelector("#bSubs a.on"));
  assert.strictEqual(await page.locator("#bSubs a.on").getAttribute("data-sub"), "wifi");
  return problems;
});

// A status change while the board check is under way leaves the choice
// in the form: the LED radio stays "inverted" (WEB-108a, WEB-115a).
test("web_115a_web_108a_status_change_during_a_check_keeps_the_choice", {args: ["--scenario", "native"]}, async ({base, ctx}) => {
  await sim(base, "/sim/board?key=system.disable-status-led&value=true");
  const {page, problems} = await open(ctx, base, "board/settings");
  await page.route("**/api/board/check", async (r) => { await sleep(1500); r.continue(); });
  await waitFor(page, () => !!document.querySelector('input[data-led][value="off"]:checked'));
  await page.click('input[data-led][value="inverted"]');
  await sleep(200);
  await sim(base, "/sim/passthrough?on=1");
  await sleep(3000);
  assert.strictEqual(await page.locator("input[data-led]:checked").getAttribute("value"), "inverted");
  return problems;
});

// The ID page: Device, then Image with the menu of the files that fit
// the type; choosing one writes `image` (WEB-104, WEB-104d).
test("web_104_web_104d_image_menu", {args: ["--scenario", "native"]}, async ({base, ctx}) => {
  const {page, problems} = await open(ctx, base, "card/0");
  await cardLoaded(page);
  const menu = 'select[data-f="device.0.image"]';
  await waitFor(page, (s) => { const m = document.querySelector(s); return !!m && m.querySelectorAll("optgroup").length > 0; }, menu);
  const heads = await page.locator("#cForm h3").allTextContents();
  assert.deepStrictEqual(heads.slice(0, 3), ["Device", "Image", "Identity"]);
  const options = await page.locator(menu + " option").allTextContents();
  assert.ok(options.includes("HD6.img") && !options.some((o) => /\.iso$/.test(o)), options.join(", "));
  await page.selectOption(menu, "HD6.img");
  await waitFor(page, () => /1 change/.test(document.getElementById("cState").textContent));
  assert.strictEqual(await page.locator(menu).inputValue(), "HD6.img");
  return problems;
});

// Native mode: an unused ID shows only its switch; switched on, the
// device table is added and its settings appear; off again before
// saving, the table goes and nothing is left to save (WEB-104f).
test("web_104f_device_switch_in_native_mode", {args: ["--scenario", "native"]}, async ({base, ctx}) => {
  const {page, problems} = await open(ctx, base, "card/7");
  await cardLoaded(page);
  const sw = 'input[data-dev="7"]';
  await page.waitForSelector(sw);
  assert.strictEqual(await page.locator(sw).isChecked(), false);
  assert.strictEqual(await page.locator('#cForm [data-f="device.7.vendor"]').count(), 0);
  await page.check(sw);
  await page.waitForSelector('#cForm [data-f="device.7.vendor"]');
  assert.strictEqual(await page.locator(sw).isChecked(), true);
  await waitFor(page, () => /1 change/.test(document.getElementById("cState").textContent));
  await page.uncheck(sw);
  await waitFor(page, (s) => !document.querySelector('#cForm [data-f="device.7.vendor"]') && !document.querySelector(s).checked, sw);
  return problems;
});

// The in-page requester asks before Discard: Escape keeps the changes,
// the focus starts on Cancel, the verb discards (WEB-63e).
test("web_63e_requester_asks_before_discard", {args: ["--scenario", "native"]}, async ({base, ctx}) => {
  const {page, problems} = await open(ctx, base, "card/0");
  page.on("dialog", (d) => { problems.push("browser dialog: " + d.message()); d.dismiss(); });
  await cardLoaded(page);
  await page.fill('input[data-f="device.0.vendor"]', "LAB");
  await waitFor(page, () => /1 change/.test(document.getElementById("cState").textContent));
  await page.click("#cDiscard");
  await waitFor(page, () => !document.getElementById("ask").hidden);
  assert.match(await text(page, "#ask p"), /Discard your changes on this tab\?/);
  assert.strictEqual(await page.evaluate(() => document.activeElement.textContent), "Cancel");
  await page.keyboard.press("Escape");
  assert.ok(await page.locator("#ask").evaluate((e) => e.hidden));
  assert.match(await text(page, "#cState"), /1 change/);
  await page.click("#cDiscard");
  await page.click('#ask button:has-text("Discard")');
  await waitFor(page, () => /Saved/.test(document.getElementById("cState").textContent));
  return problems;
});

// The Initiator sub-tab (WEB-106c): the mode checkbox writes
// `[initiator] mode = true` into the working copy.
test("web_106c_initiator_mode_from_the_card_form", {args: ["--scenario", "native"]}, async ({base, ctx}) => {
  const {page, problems} = await open(ctx, base, "card/initiator");
  await cardLoaded(page);
  const box = 'input[data-f="initiator.mode"]';
  await waitFor(page, (s) => !!document.querySelector(s), box);
  assert.strictEqual(await page.locator('[data-k="initiator.bus-width"], [data-k="initiator.msc"]').count(), 0);
  await page.click(box);
  await waitFor(page, () => /1 change/.test(document.getElementById("cState").textContent));
  await page.click("#cText");
  await waitFor(page, () => /\[initiator\][^[]*mode = true/.test(document.getElementById("cTextArea").value));
  await page.click("#cText");
  await page.click("#cDiscard");
  await page.click('#ask button:has-text("Discard")');
  await waitFor(page, () => /Saved/.test(document.getElementById("cState").textContent));
  return problems;
});

// A device quirk: a grey checkbox clicked writes the opposite state,
// clicked back removes it (WEB-110); the form leaves file-only keys out
// (WEB-100a).
test("web_110_web_100a_quirk_checkbox_and_file_only_keys", {args: ["--scenario", "native"]}, async ({base, ctx}) => {
  const {page, problems} = await open(ctx, base, "card/0");
  await cardLoaded(page);
  const box = 'input[data-quirk="inquiry-254"]';
  await waitFor(page, (s) => !!document.querySelector(s), box);
  assert.strictEqual(await page.locator(box).evaluate((e) => e.closest("label").className), "q chk inh");
  await page.click(box);
  await waitFor(page, (s) => document.querySelector(s).closest("label").classList.contains("set"), box);
  await page.click(box);
  await waitFor(page, (s) => document.querySelector(s).closest("label").classList.contains("inh"), box);
  assert.strictEqual(await page.locator('[data-k$=".sector-sd-begin"], [data-k$=".disable-mac-sanity-check"]').count(), 0);
  assert.strictEqual(await page.locator('[data-k$=".initiator-start-sector"]').count(), 1);
  await page.goto(base + "/#card/system");
  await waitFor(page, () => !!document.querySelector('[data-k="system.debug"]'));
  assert.strictEqual(await page.locator('[data-k="system.speed-grade"], [data-k="system.max-volume"]').count(), 0);
  assert.strictEqual(await page.locator('[data-k="system.map-luns-to-ids"], [data-k="system.enable-usb-mass-storage"]').count(), 2);
  assert.strictEqual(await page.locator('#cSubs a[data-sub="wifi"], #cSubs a[data-sub="timing"]').count(), 0);
  return problems;
});

// ---- Firmware update (WEB-172) ----

// A feed on updates.netzhansa.com, answered by the browser context: two
// releases, the newer with an unsigned image of the simulator.
async function fakeFeed(ctx, base, seen) {
  const img = Buffer.from(await (await fetch(base + "/sim/firmware-image?version=0.2.0")).arrayBuffer());
  const sha256 = require("crypto").createHash("sha256").update(img).digest("hex");
  const feed = {releases: [
    {version: "0.2.0", date: "2026-12-09", notes: ["Tapes rewind faster"], images: {rp2040: {url: "images/0.2.0.bin", size: img.length, sha256}}},
    {version: "0.1.9", date: "2026-11-30", notes: ["Older"], images: {rp2040: {url: "images/0.1.9.bin", size: 1, sha256: "00"}}},
  ]};
  const cors = {"Access-Control-Allow-Origin": "*"};
  await ctx.route(/updates\.netzhansa\.com/, (route) => {
    const u = new URL(route.request().url());
    seen.push(u);
    if (u.pathname.endsWith("/releases.json")) return route.fulfill({status: 200, headers: cors, contentType: "application/json", body: JSON.stringify(feed)});
    if (u.pathname.endsWith("/images/0.2.0.bin")) return route.fulfill({status: 200, headers: cors, contentType: "application/octet-stream", body: img});
    return route.fulfill({status: 404, headers: cors, body: ""});
  });
}

function unsignedBoard() {
  const f = require("path").join(require("os").tmpdir(), `spork-board-${process.pid}.toml`);
  require("fs").writeFileSync(f, "[web]\nallow-unsigned-firmware = true\n");
  return f;
}

// WEB-172i, WEB-172j, WEB-172c, WEB-172d: the question comes first and
// Escape leaves it open; yes stores the check with a board number, the
// feed request carries version, chip, family and number; a release
// installs after a confirmation and the board returns with it.
test("web_172i_web_172j_web_172c_web_172d_opt_in_and_install_from_the_feed",
  {args: ["--chip", "rp2040", "--scenario", "disks", "--update-check", "ask", "--board", unsignedBoard()], problems: false},
  async ({base, ctx}) => {
    const seen = [];
    await fakeFeed(ctx, base, seen);
    const {page, problems} = await open(ctx, base, "board/firmware");
    await waitFor(page, () => !!document.getElementById("fwOptIn"));
    assert.match(await text(page, "#fwOptIn p"), /random board number/);
    assert.strictEqual(await page.locator('#fwOptIn a[href="https://updates.netzhansa.com/datenschutz.html"]').count(), 1);
    await page.keyboard.press("Escape");
    assert.ok(!await page.locator("#ask").evaluate((e) => e.hidden));
    assert.strictEqual(seen.length, 0, "no request to the update server before the answer");
    await page.click('#fwOptIn button:has-text("Check for updates")');
    await waitFor(page, () => document.getElementById("ask").hidden);
    let st;
    for (let i = 0; i < 20 && !(st && st.update.check !== null); i++) { if (st) await sleep(100); st = await api(base, "/api/status"); }
    assert.strictEqual(st.update.check, true);
    assert.match(st.update.id, /^[0-9a-f]{16}$/);
    await waitFor(page, () => !!document.querySelector('#b-firmware button[data-fwi="n0"]'));
    const q = seen.find((u) => u.pathname.endsWith("/releases.json")).searchParams;
    assert.deepStrictEqual([...q.keys()].sort(), ["board", "chip", "id", "v"]);
    assert.strictEqual(q.get("id"), st.update.id);
    assert.strictEqual(q.get("chip"), "rp2040");
    assert.match(await text(page, "#b-firmware .rel"), /0\.2\.0[\s\S]*Tapes rewind faster/);
    await page.click('#b-firmware button[data-fwi="n0"]');
    await waitFor(page, () => /Install firmware 0\.2\.0\?/.test(document.querySelector("#ask p").textContent));
    await page.click('#ask button:has-text("Install")');
    await waitFor(page, () => /Firmware 0\.2\.0 installed/.test(document.getElementById("b-firmware").textContent), null, 40000);
    assert.strictEqual((await api(base, "/api/status")).firmware.version, "0.2.0");
    await waitFor(page, () => /This is the newest release/.test(document.getElementById("b-firmware").textContent));
    return problems.filter((p) => p.startsWith("page error"));
  });

// WEB-172e, WEB-172d: a file from the computer is sent and checked, the
// question names its version and that it is not signed; the restart the
// installation expects brings no restart notice. A feed without a list
// says so (WEB-172a).
test("web_172e_web_172d_web_172a_install_from_a_file",
  {args: ["--chip", "rp2040", "--scenario", "disks", "--update-check", "on", "--board", unsignedBoard()], problems: false},
  async ({base, ctx}) => {
    const seen = [];
    await ctx.route(/updates\.netzhansa\.com/, (route) => { seen.push(route.request().url()); route.fulfill({status: 404, headers: {"Access-Control-Allow-Origin": "*"}, body: ""}); });
    const img = Buffer.from(await (await fetch(base + "/sim/firmware-image?version=0.3.0")).arrayBuffer());
    const {page, problems} = await open(ctx, base, "board/firmware");
    await waitFor(page, () => /has no list of releases \(HTTP 404\)/.test((document.getElementById("b-firmware") || {}).textContent || ""));
    const chooser = page.waitForEvent("filechooser");
    await page.click("#fwPick");
    await (await chooser).setFiles({name: "spork-0.3.0.bin", mimeType: "application/octet-stream", buffer: img});
    await waitFor(page, () => /Install firmware 0\.3\.0\?.*not a signed release/.test((document.querySelector("#ask p") || {}).textContent || ""), null, 20000);
    assert.doesNotMatch(await text(page, ".fwtask"), /<b>/);
    assert.strictEqual(await page.locator(".fwtask b").count(), 0, "no step is current while the question is open");
    await page.click('#ask button:has-text("Install")');
    await waitFor(page, () => /Firmware 0\.3\.0 installed/.test(document.getElementById("b-firmware").textContent), null, 40000);
    assert.doesNotMatch(await page.locator("#notice").textContent(), /restarted at about/);
    assert.ok(seen.length > 0);
    return problems.filter((p) => p.startsWith("page error"));
  });

// A UF2 file of `img` as tools/elf2uf2.py writes one for the RP2040:
// 256-byte blocks from the start of the flash, the last one padded.
function uf2Of(img) {
  const n = Math.ceil(img.length / 256), out = Buffer.alloc(512 * n);
  for (let i = 0; i < n; i++) {
    const o = 512 * i;
    out.writeUInt32LE(0x0A324655, o); out.writeUInt32LE(0x9E5D5157, o + 4); out.writeUInt32LE(0x2000, o + 8);
    out.writeUInt32LE(0x10000000 + 256 * i, o + 12); out.writeUInt32LE(256, o + 16);
    out.writeUInt32LE(i, o + 20); out.writeUInt32LE(n, o + 24); out.writeUInt32LE(0xE48BFF56, o + 28);
    img.copy(out, o + 32, 256 * i, Math.min(img.length, 256 * (i + 1)));
    out.writeUInt32LE(0x0AB16F30, o + 508);
  }
  return out;
}

// WEB-172e: a build's .uf2 installs from a file. Its image has a length
// that is no multiple of 256, so the file's last block carries padding
// the board's size check does not take.
test("web_172e_install_a_build_uf2_from_a_file",
  {args: ["--chip", "rp2040", "--scenario", "disks", "--update-check", "off", "--board", unsignedBoard()], problems: false},
  async ({base, ctx}) => {
    const img = Buffer.from(await (await fetch(base + "/sim/firmware-image?version=0.3.1&len=16300")).arrayBuffer());
    assert.strictEqual(img.length, 16300);
    const {page, problems} = await open(ctx, base, "board/firmware");
    await page.locator("#fwPick").waitFor({state: "visible"});
    const chooser = page.waitForEvent("filechooser");
    await page.click("#fwPick");
    await (await chooser).setFiles({name: "scsi-spork-0.3.1-rp2040.uf2", mimeType: "application/octet-stream", buffer: uf2Of(img)});
    await waitFor(page, () => /Install firmware 0\.3\.1\?/.test((document.querySelector("#ask p") || {}).textContent || ""), null, 20000);
    await page.click('#ask button:has-text("Install")');
    await waitFor(page, () => /Firmware 0\.3\.1 installed/.test(document.getElementById("b-firmware").textContent), null, 40000);
    assert.strictEqual((await api(base, "/api/status")).firmware.version, "0.3.1");
    return problems.filter((p) => p.startsWith("page error"));
  });

// WEB-172e: Cancel while the image is sent ends the upload on the board
// and leaves the firmware as it was.
test("web_172e_cancel_while_sending", {args: ["--chip", "rp2040", "--scenario", "disks", "--update-check", "off", "--board", unsignedBoard()], problems: false},
  async ({base, ctx}) => {
    const img = Buffer.from(await (await fetch(base + "/sim/firmware-image?version=0.3.2&len=65536")).arrayBuffer());
    const running = (await api(base, "/api/status")).firmware.version;
    const {page, problems} = await open(ctx, base, "board/firmware");
    await page.locator("#fwPick").waitFor({state: "visible"});
    await sim(base, "/sim/link?slow=700");
    const chooser = page.waitForEvent("filechooser");
    await page.click("#fwPick");
    await (await chooser).setFiles({name: "spork-0.3.2.bin", mimeType: "application/octet-stream", buffer: img});
    await page.locator("#fwCancel").waitFor({state: "visible", timeout: 10000});
    await page.click("#fwCancel");
    await waitFor(page, () => !document.getElementById("fwCancel") && !document.querySelector(".fwtask"), null, 15000);
    await sim(base, "/sim/link?slow=0");
    // The page's slowed requests hold the board's connections a moment
    // longer (WEB-16); the check answers once one is free.
    let chk;
    for (let i = 0; i < 50 && !chk; i++) chk = await api(base, "/api/firmware/check").catch(() => sleep(100).then(() => null));
    assert.strictEqual(chk.state, "none", JSON.stringify(chk));
    assert.strictEqual((await api(base, "/api/status")).firmware.version, running);
    return problems.filter((p) => p.startsWith("page error"));
  });

// WEB-172i: no asks nothing of the update server and stores no number.
test("web_172i_no_keeps_the_page_off_the_update_server", {args: ["--scenario", "disks", "--update-check", "ask"]}, async ({base, ctx}) => {
  const seen = [];
  await fakeFeed(ctx, base, seen);
  const {page, problems} = await open(ctx, base, "");
  await waitFor(page, () => !!document.getElementById("fwOptIn"));
  await page.click('#fwOptIn button:has-text("Don\'t check")');
  await waitFor(page, () => document.getElementById("ask").hidden);
  let st;
  for (let i = 0; i < 20 && !(st && st.update.check !== null); i++) { if (st) await sleep(100); st = await api(base, "/api/status"); }
  assert.strictEqual(st.update.check, false);
  assert.strictEqual(st.update.id, "");
  await page.reload();
  await connected(page);
  await sleep(500);
  assert.ok(await page.locator("#ask").evaluate((e) => e.hidden));
  assert.strictEqual(seen.length, 0);
  return problems;
});

// WEB-180, WEB-181: "Get help" asks first, opens the service and hands
// its window the report; the service's page gets no password and the board
// setting hides the button.
test("web_180_web_181_get_help_hands_over_the_report", {args: ["--scenario", "spork-toml", "--update-check", "off"], problems: false}, async ({base, ctx}) => {
  const urls = [];
  await ctx.route(/scsi-spork\.classic-computing\.de/, (route) => {
    urls.push(route.request().url());
    route.fulfill({contentType: "text/html", body: `<script>
      addEventListener("message", (e) => { window.got = e.data; });
      opener.postMessage({type: "spork-help-ready"}, "*");</script>`});
  });
  const {page, problems} = await open(ctx, base, "log/ram");
  await page.locator("#help").waitFor({state: "visible"});
  await page.click("#help");
  const asked = await text(page, "#ask p");
  for (const part of [/scsi-spork\.classic-computing\.de/, /account/, /don't have to be a member/, /Anthropic/]) assert.match(asked, part);
  await page.click('#ask button:has-text("Cancel")');
  assert.strictEqual(urls.length, 0);
  await page.click("#help");
  const popup = page.waitForEvent("popup");
  await page.click('#ask button:has-text("Open the form")');
  const service = await popup;
  await service.waitForFunction(() => window.got);
  const {type, report} = await service.evaluate(() => window.got);
  assert.strictEqual(type, "spork-report");
  assert.deepStrictEqual(Object.keys(report).sort(), ["board", "config", "firmware", "lastlog", "log", "module", "settings"]);
  assert.strictEqual(report.module, "Pico 2 W");
  assert.match(report.log, /^scsi-spork /);
  assert.match(report.config, /\[device\.0\]/);

  const b = await api(base, "/api/board");
  const r = await fetch(`${base}/api/board?rev=${b.rev}`, {method: "PUT", body: 'set web help-url ""\n\n' + b.text});
  assert.ok(r.ok);
  await page.reload();
  await connected(page);
  await sleep(1000);
  assert.ok(await page.locator("#help").isHidden());
  return problems.filter((p) => p.startsWith("page error"));
});

// WEB-158, WEB-158a, PLT-197b: the browser's zone is offered under the
// Time zone field; "Use it" sets it, Save stores it, and the status
// page's time shows its offset.
test("web_158_web_158a_plt_197b_time_zone_from_the_browser", {args: ["--scenario", "disks"], timezone: "America/New_York"}, async ({base, ctx}) => {
  const {page, problems} = await open(ctx, base, "board/settings");
  await waitFor(page, () => !!document.querySelector("#tzHint button[data-tz]"));
  assert.match(await text(page, "#tzHint"), /This computer's time zone is America\/New_York: EST5EDT,M3\.2\.0,M11\.1\.0/);
  await page.click("#tzHint button");
  await waitFor(page, () => document.querySelector('input[data-f="time.timezone"]').value === "EST5EDT,M3.2.0,M11.1.0" &&
    !document.getElementById("bSave").disabled);
  assert.strictEqual(await page.locator("#tzHint").count(), 0);
  await page.click("#bSave");
  await waitFor(page, () => /^Saved/.test(document.getElementById("bState").textContent));
  assert.match((await api(base, "/api/board")).text, /\[time\]\s*timezone = "EST5EDT,M3\.2\.0,M11\.1\.0"/);
  // The page sent its time when it loaded (PLT-191a).
  const st = await api(base, "/api/status");
  assert.ok(st.time && [-18000, -14400].includes(st.time.offset), JSON.stringify(st.time));
  const s = await open(ctx, base, "");
  await waitFor(s.page, () => /UTC−[45]\s*from the browser/.test(document.body.textContent));
  return problems.concat(s.problems);
});

// USB-12: the launch drive's offline page, with the simulator's schema:
// the form holds the board export, a value out of range is refused, and
// Save downloads spork-board-import.toml with the keys that have a value.
test("usb_12_offline_page_writes_the_import_file", {}, async ({base, ctx}) => {
  const offline = require(path.join(root, "firmware/src/web/offline-test.cjs"));
  const schema = await api(base, "/api/config/schema");
  const page = await ctx.newPage();
  const problems = [];
  page.on("pageerror", (e) => problems.push(`page error: ${e.message}`));
  page.on("console", (m) => { if (m.type() === "error") problems.push(`console: ${m.text()}`); });
  await page.setContent(offline.buildPage(schema, offline.BOARD));
  assert.strictEqual(await page.textContent("#title"), "scsi-spork spork-1a2b");
  assert.strictEqual(await page.inputValue('[name="ramdisk.id"]'), "5");
  assert.strictEqual(await page.inputValue('[name="wifi.ssid"]'), "</script>");
  assert.strictEqual(await page.inputValue('[name="web.password"]'), "");
  assert.strictEqual(await page.getAttribute('[name="web.password"]', "placeholder"), "set; empty keeps it");
  assert.strictEqual(await page.getAttribute('[name="ramdisk.size"]', "placeholder"), "default 256K");
  await page.fill('[name="log.keep"]', "30");
  await page.click("#save");
  assert.match(await page.textContent("#errors"), /Older logs kept: from 1 to 20/);
  await page.fill('[name="log.keep"]', "7");
  await page.fill('[name="wifi.ssid"]', "");
  const [download] = await Promise.all([page.waitForEvent("download"), page.click("#save")]);
  assert.strictEqual(download.suggestedFilename(), "spork-board-import.toml");
  const text = fs.readFileSync(await download.path(), "utf8");
  assert.match(text, /\[ramdisk\]\nid = 5\n/);
  assert.match(text, /\[log\]\nkeep = 7\n/);
  assert.match(text, /hostname = "lab-spork"/);
  assert.doesNotMatch(text, /ssid|password/);
  return problems;
});

// ---- Runner ----

async function run(browser, t) {
  const s = await startSim(t.opts.args || []);
  const ctx = await browser.newContext(Object.assign({viewport: t.opts.viewport || {width: 1200, height: 900}},
    t.opts.timezone ? {timezoneId: t.opts.timezone} : {}));
  const started = Date.now();
  try {
    const problems = await t.f({base: s.base, ctx});
    if (t.opts.problems !== false && problems && problems.length) throw new Error("problems:\n  " + problems.join("\n  "));
    return `ok   ${t.name} (${Date.now() - started} ms)`;
  } catch (e) {
    t.failed = true;
    return `FAIL ${t.name}\n${e.stack || e}${e.cause ? "\ncause: " + (e.cause.stack || e.cause) : ""}`;
  } finally {
    await ctx.close().catch(() => {});
    s.stop();
  }
}

async function main() {
  const filters = process.argv.slice(2);
  const chosen = tests.filter((t) => !filters.length || filters.some((f) => t.name.includes(f)));
  const browser = await chromium.launch({headless: true, executablePath: findChromium()});
  const t0 = Date.now();
  const queue = chosen.slice();
  const jobs = Math.max(1, +process.env.SPORK_BROWSER_JOBS || 4);
  await Promise.all([...Array(jobs)].map(async () => {
    for (let t; (t = queue.shift());) console.log(await run(browser, t));
  }));
  await browser.close();
  const failed = chosen.filter((t) => t.failed).length;
  console.log(`${chosen.length - failed} of ${chosen.length} passed in ${((Date.now() - t0) / 1000).toFixed(1)} s`);
  process.exit(failed ? 1 : 0);
}
main().catch((e) => { console.error(e); process.exit(1); });
