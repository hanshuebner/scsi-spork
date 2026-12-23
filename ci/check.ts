import { pipeline } from "https://code.netzhansa.com/pipeline.ts";
import { allChips, cargoTest, chips, firmwareVersion, manual, rust, signingPython, ssh } from "./_tools.ts";

// Host tests, lints and the firmware builds on every push, and the web page in
// a headless browser beside them.
pipeline({ on: { push: ["*"] }, cancelOlder: true }, (p) => {
  p.step("test", {}, async (c) => {
    const { $ } = c;
    await rust(c, { components: ["clippy", "rustfmt"] });
    await $`cargo fmt --all --check`;
    await $`python3 tools/check-req-ids.py`;
    await $`python3 tools/release-feed.py check`;
    await cargoTest(c);
    // The PIO programs with the Basic board's pins (SD card).
    await cargoTest(c, "-p", "spork-pio", "--features", "basic");
    // The web page's script against the recorded status JSON and against the
    // web simulator's answers (built by the tests above).
    await $`node firmware/src/web/page-test.cjs`;
    await $`node firmware/src/web/offline-test.cjs`;
    await $`node crates/spork-websim/page-sim-test.cjs`;
    await $`cargo clippy --locked --all-targets -- -D warnings`;
  });

  // The ELF files, and UF2 files to drag onto the board in BOOTSEL mode or to
  // install from the web page, named after the version and the commit that the
  // first log line reports: the release images, unsigned.
  p.step("firmware", { files: [...allChips.map((chip) => chips[chip].elf), "uf2/*.uf2"] }, async (c) => {
    const { $, temp } = c;
    await rust(c, { components: ["clippy", "llvm-tools"], targets: allChips.map((chip) => chips[chip].target) });
    for (const [target, features] of [
      ["rp2040", "rp2040"], ["rp2350", "pico2"], ["rp2040", "rp2040,profile-cache"], ["rp2350", "pico2,profile-cache"], ["rp2350", "basic"],
    ] as const) {
      await $`cargo clippy --locked -p spork-firmware --target ${chips[target].target} --no-default-features --features ${features} -- -D warnings`;
    }
    for (const chip of allChips) await $`cargo ${chips[chip].build} --locked`;
    // Its own target directory: what follows takes the Pico 2's ELF.
    await $`cargo fw-basic --locked --target-dir target/basic`;

    await $`cargo build --locked -p spork-cli --bin spork-image-check`;
    const python = await signingPython(c);
    const name = `scsi-spork-${await firmwareVersion(c)}-${p.run.commit.slice(0, 10)}`;
    await Deno.mkdir("uf2");
    for (const chip of allChips) {
      const { elf } = chips[chip];
      // The image as a release publishes it (PLT-114a, PLT-119): the
      // identification record covers the whole image, and the RP2040's
      // installer reaches nothing in the flash (PLT-115).
      await $`python3 tools/release-image.py ${chip} ${elf} ${temp}/${chip}`;
      // A key made for the run signs the image as a release does, and the
      // board's own check verifies it, the page's conversion of the signed
      // UF2 too (PLT-114b, PLT-119).
      await $`${python} tools/signing-check.py target/debug/spork-image-check ${chip} ${elf}`;
      // The deepest stack paths against their budgets (PLT-154).
      await $`python3 tools/stack-depth.py --check ${chip} ${elf}`;
      // The web page's conversion of the UF2 (WEB-172e) gives the image byte
      // for byte, so the board takes the file that the step keeps.
      const uf2 = `uf2/${name}-${chip}.uf2`;
      await Deno.copyFile(`${temp}/${chip}.uf2`, uf2);
      await $`node tools/page-uf2-image.cjs ${chip} ${uf2} ${temp}/page-${chip}.bin ${temp}/${chip}.bin`;
    }
  });

  // The web page in a headless Chromium against the web simulator (TST-8), and
  // the user manual (docs/manual): its links, the screenshots of the web page
  // taken afresh from the simulator, and the web site built from it.
  const pictures = "docs/manual/src/images";
  const browser = p.step("browser", { files: ["docs/manual/book/**", `${pictures}/**`] }, async (c) => {
    const { $ } = c, dir = "crates/spork-websim/browser";
    await rust(c);
    await $`cargo build --locked -p spork-websim`;
    await $`npm ci --no-audit --no-fund`.in(dir);
    // The step runs as root: the browser's system libraries come from apt.
    await $`npx playwright-core install --with-deps chromium-headless-shell`.in(dir);
    await $`node ${dir}/page-browser-test.cjs`;
    await $`node ${dir}/screenshots.cjs`;
    await manual(c);
    const changed = (await $`git status --porcelain -- ${pictures}`.text()).split("\n").filter(Boolean).length;
    console.log(`${changed} screenshots changed`);
    return { changed };
  });

  // On main, the screenshots that changed are committed; the release publishes
  // the site with them (release.ts).
  if (p.run.event === "push" && p.run.branch === "main") {
    p.step("screenshots", { needs: [browser], secrets: ["MANUAL_PUSH_KEY"] }, async (c) => {
      const { $, from, secrets } = c, { changed, dir } = from(browser);
      if (!changed) return console.log("screenshots unchanged");
      await $`cp -r ${dir}/${pictures}/. ${pictures}/`;
      await $`git add ${pictures}`;
      const me = ["-c", "user.name=scsi-spork CI", "-c", "user.email=ci@scsi-spork.netzhansa.com"];
      await $`git ${me} commit -q -m ${`Manual: screenshots of ${p.run.commit.slice(0, 10)} [skip ci]`}`;
      const remote = "git@code.netzhansa.com:hanshuebner/scsi-spork.git";
      const env = { GIT_SSH_COMMAND: await ssh(c, "code.netzhansa.com", secrets.MANUAL_PUSH_KEY) };
      // main may have moved on meanwhile: the pictures go on top of it, and
      // the next run takes them afresh if that fails.
      await $`git fetch -q ${remote} main`.env(env);
      if (!await $`git ${me} rebase -q FETCH_HEAD`.ok() || !await $`git push -q ${remote} HEAD:main`.env(env).ok()) {
        console.log("main has moved; the next run commits the screenshots");
      }
    });
  }
});
