import { pipeline, type Release } from "https://code.netzhansa.com/pipeline.ts";
import { allChips, chips, firmwareVersion, manual, rust, signingPython, ssh } from "./_tools.ts";

// A release for every pushed tag v<version> (PLT-001a): both firmware builds,
// their UF2 files, signed images and SHA-256 sums as a release here and on
// GitHub, with the version's CHANGELOG.md section as notes
// (docs/release-notes.md); the images and the update feed on
// updates.netzhansa.com (PLT-119); the manual on scsi-spork.netzhansa.com.
//
// A prerelease, a version with a suffix (v0.2.0-rc1), gets its release pages
// only: the update feed and the manual's site stay at the last release.
//
// Started by hand for a branch, it builds what a release would hold, unsigned.
pipeline({ on: { tags: ["v*"] } }, (p) => {
  const { tag } = p.run;
  const real = p.run.event === "tag";
  const pre = !!tag?.includes("-");

  const build = p.step("build", { files: ["dist/*", "notes.md"], secrets: real ? ["RELEASE_SIGNING_KEY_1"] : [] }, async (c) => {
    const { $, temp, secrets } = c;
    await rust(c, { targets: allChips.map((chip) => chips[chip].target) });
    // The tag names the workspace version; the firmware then calls itself by
    // that version in its first log line and on the web page.
    const version = await firmwareVersion(c);
    if (real && tag !== `v${version}`) throw new Error(`tag ${tag} does not match the workspace version ${version}`);
    for (const chip of allChips) await $`cargo ${chips[chip].build} --locked`;
    await $`cargo build --locked -p spork-cli --bin spork-image-check`;

    // The main firmware region of each chip, signed with release key 1
    // (PLT-114b, PLT-119, OQ-PLT-21).
    const python = await signingPython(c), sign: string[] = [];
    if (real) {
      await Deno.writeTextFile(`${temp}/key`, secrets.RELEASE_SIGNING_KEY_1.trimEnd() + "\n", { mode: 0o600 });
      sign.push("--key", `${temp}/key`, "--key-number", "1");
    }
    await Deno.mkdir("dist");
    for (const chip of allChips) {
      const { elf } = chips[chip], name = `dist/scsi-spork-${version}-${chip}`;
      if (real && /dev-[0-9a-f]{10}/.test(new TextDecoder("latin1").decode(await Deno.readFile(elf)))) {
        throw new Error(`${elf} calls itself a development build, not ${version}`);
      }
      await Deno.copyFile(elf, `${name}.elf`);
      await $`${python} tools/release-image.py ${chip} ${elf} ${name} ${sign}`;
      // Each published file passes the board's own check with the release keys
      // that the firmware embeds, the .uf2 as the web page converts it
      // (WEB-172e).
      if (real) await $`target/debug/spork-image-check ${chip} ${name}.bin`;
      await $`node tools/page-uf2-image.cjs ${chip} ${name}.uf2 ${temp}/page-${chip}.bin ${name}.bin`;
    }
    const names = [...Deno.readDirSync("dist")].map((e) => e.name).sort();
    await Deno.writeTextFile("dist/SHA256SUMS", await $`sha256sum ${names}`.in("dist").text() + "\n");

    // The version's CHANGELOG.md section, how to install it, where to get help
    // and the link to all changes since the previous release.
    const before = (await $`git tag --list v* --sort=-v:refname`.text()).split("\n").find((t) => t && t !== tag && !t.includes("-"));
    const notes = await $`python3 tools/release-feed.py markdown ${version} ${p.run.commit.slice(0, 10)} ${before ? ["--prev", before] : []} ${real ? ["--signed"] : []}`.text();
    await Deno.writeTextFile("notes.md", notes + "\n");
    console.log(notes);
    // The tag's message names the release: "scsi-spork <version>", with a
    // title after it when it has one.
    const plain = `scsi-spork ${version}`;
    const subject = real ? (await $`git for-each-ref --format=${"%(contents:subject)"} refs/tags/${tag!}`.text()).trim() : "";
    const name = subject.startsWith(`${plain}: `) ? subject : plain;
    console.log(`name: ${name}`);
    return { version, name };
  });
  if (!real) return;

  const about = (version: string, name: string, body: string): Release => ({ tag: tag!, name, body, prerelease: version.startsWith("0.") });

  p.step("publish", { needs: [build], publish: true }, async ({ from, glob, release }) => {
    const { version, name, dir } = from(build);
    const descriptions = {
      "Pico, Pico W": {
        "*-rp2040.uf2": "Install over USB",
        "*-rp2040.bin": "Install from the web interface",
        "*-rp2040.elf": "Load with a debug probe",
      },
      "Pico 2, Pico 2 W": {
        "*-rp2350.uf2": "Install over USB",
        "*-rp2350.bin": "Install from the web interface",
        "*-rp2350.elf": "Load with a debug probe",
      },
      "All boards": {
        "SHA256SUMS": "Checksums, to verify the downloads",
      },
    };
    await release({ ...about(version, name, await Deno.readTextFile(`${dir}/notes.md`)), files: glob(`${dir}/dist/*`), descriptions, replace: true });
  });

  // The same release on GitHub, once the commits and the tag are there.
  p.step("github", { needs: [build], secrets: ["GH_RELEASE_TOKEN"] }, async ({ from, glob, secrets }) => {
    const { version, name: title, dir } = from(build), api = "https://api.github.com/repos/hanshuebner/scsi-spork";
    const call = (method: string, address: string, body?: BodyInit, type = "application/json") =>
      fetch(address, { method, body, headers: { Authorization: `Bearer ${secrets.GH_RELEASE_TOKEN}`, Accept: "application/vnd.github+json", "Content-Type": type } });
    const must = async (what: string, r: Response) => {
      if (!r.ok) throw new Error(`${what}: GitHub answers ${r.status} ${(await r.text()).slice(0, 300)}`);
      return r;
    };
    // Without the tag, GitHub would make one of its own.
    for (let n = 1; !(await call("GET", `${api}/git/ref/tags/${tag}`)).ok; n++) {
      if (n === 60) throw new Error(`tag ${tag} is not on GitHub`);
      await new Promise((r) => setTimeout(r, 10_000));
    }
    const old = await call("GET", `${api}/releases/tags/${tag}`);
    if (old.ok) await must("delete the old release", await call("DELETE", `${api}/releases/${(await old.json()).id}`));
    const { tag: tag_name, name, body, prerelease } = about(version, title, await Deno.readTextFile(`${dir}/notes.md`));
    const made = await must("release", await call("POST", `${api}/releases`, JSON.stringify({ tag_name, name, body, prerelease })));
    const { id } = await made.json();
    for (const f of glob(`${dir}/dist/*`)) {
      const file = f.slice(f.lastIndexOf("/") + 1);
      await must(file, await call("POST", `https://uploads.github.com/repos/hanshuebner/scsi-spork/releases/${id}/assets?name=${encodeURIComponent(file)}`, await Deno.readFile(f), "application/octet-stream"));
      console.log(`attached ${file} on GitHub`);
    }
  });

  if (pre) return;

  // The update feed (PLT-119): the images, then releases.json with this release
  // added to the published one.
  p.step("update feed", { needs: [build], secrets: ["UPDATES_DEPLOY_KEY"], exclusive: "feed" }, async (c) => {
    const { $, from, glob, secrets, temp } = c, { version, dir } = from(build);
    const feed = "https://updates.netzhansa.com/scsi-spork/releases.json";
    // A missing feed is the first; any other failure stops here rather than
    // dropping the earlier releases.
    const live = await fetch(feed);
    if (!live.ok && live.status !== 404) throw new Error(`reading ${feed}: ${live.status}`);
    await Deno.writeTextFile(`${temp}/live.json`, live.ok ? await live.text() : "");
    await $`python3 tools/release-feed.py feed ${version} ${new Date().toISOString().slice(0, 10)} updates --feed ${temp}/live.json --images ${dir}/dist`;
    const by = await ssh(c, "outpost.netzhansa.com", secrets.UPDATES_DEPLOY_KEY);
    // Images first: the feed never names one that is not there yet.
    await $`rsync -t -e ${by} ${glob("updates/*.bin")} scsi-spork@outpost.netzhansa.com:/`;
    await $`rsync -t -e ${by} updates/releases.json scsi-spork@outpost.netzhansa.com:/`;
    const { releases } = await (await fetch(feed)).json();
    if (!releases.some((r: { version: string }) => r.version === version)) throw new Error(`${version} is not in the feed`);
    console.log(`feed: ${releases.length} releases, ${version} published`);
  });

  // The user manual, built from the release's checkout with the screenshots
  // that check.ts keeps current.
  p.step("manual", { needs: [build], secrets: ["MANUAL_SITE_KEY"] }, async (c) => {
    const { $, secrets } = c;
    await rust(c);
    await manual(c);
    const by = await ssh(c, "outpost.netzhansa.com", secrets.MANUAL_SITE_KEY);
    // -O: the site's root belongs to outpost, so its time stays as it is.
    await $`rsync -rltO --delete --itemize-changes -e ${by} docs/manual/book/ scsi-spork-site@outpost.netzhansa.com:/`;
    const page = await fetch("https://scsi-spork.netzhansa.com/");
    if (!page.ok || !(await page.text()).includes("<title>")) throw new Error("the manual's site does not answer");
  });
});
