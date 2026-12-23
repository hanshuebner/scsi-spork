import { type Context, pipeline } from "https://code.netzhansa.com/pipeline.ts";
import { allChips, chips, rust } from "./_tools.ts";

// Hardware-in-the-loop suites: every push to main builds the firmware of both
// chips, flashes it into the rig's two v2 boards on the lab PC (a Pico W and a
// Pico 2 W, each on its own SCSI adapter) and runs the suites on each
// (docs/testing/hil-runner.md, "Boards").

/** The lab PC. It takes two steps at once, one per board. */
const lab = { runner: ["hil-scsi"], inTurn: true, timeout: 90, files: ["hil-out/**"] };

/** How long a suite waits for a board while someone works on the rig by hand. */
const patience = { HIL_LOCK_WAIT: "2700" };

const kept = "/var/lib/spork-hil/results";

/** Records the rows of the suites' tables as tests: | check | result | detail | */
async function record({ glob, test }: Context, prefix: string): Promise<void> {
  for (const file of glob("hil-out/**/summary.md")) {
    for (const line of (await Deno.readTextFile(file)).split("\n")) {
      const [, name, result, ...detail] = line.split("|").map((x) => x.trim());
      const outcome = /^\**(FAIL|BOARD FAILURE|RIG FAILURE)/.test(result ?? "") ? "failed" : result === "PASS" ? "passed" : /^SKIP/.test(result ?? "") ? "skipped" : undefined;
      if (outcome) test(`${prefix} ${name}`, outcome, { message: outcome === "passed" ? undefined : `${result.replaceAll("*", "")}: ${detail.join("|").trim()}` });
    }
  }
}

/**
 * Keeps the results on the lab PC too, readable by the operators (group spork):
 * <run>-<commit>/<board>, of the newest 100 runs. The numbers continue above
 * those of the runs on Forgejo.
 */
async function keep({ $, run }: Context, board: string): Promise<void> {
  const dir = `${kept}/${10000 + run.number}-${run.commit.slice(0, 7)}${board && "/" + board}`;
  await $`mkdir -p ${dir}`;
  await $`cp -r hil-out/. ${dir}/`;
  await $`chmod -R g+rX ${dir}`;
  const number = (name: string) => parseInt(name);
  const runs = [...Deno.readDirSync(kept)].map((e) => e.name).filter((n) => /^\d+-/.test(n)).sort((a, b) => number(b) - number(a));
  for (const old of runs.slice(100)) await $`rm -rf ${kept}/${old}`.ok();
}

pipeline({ on: { push: ["main"] } }, (p) => {
  // Both chips: the smoke suite flashes the one on the board, after the board
  // configuration region image of hil/board.toml (TST-7).
  const build = p.step("build", {
    files: [...allChips.map((c) => chips[c].elf), "target/audio-loop/thumbv8m.main-none-eabihf/release/spork", "target/board-config.bin", "target/spork-board"],
  }, async (c) => {
    const { $ } = c, musl = "x86_64-unknown-linux-musl";
    await rust(c, { targets: [...allChips.map((chip) => chips[chip].target), musl] });
    for (const chip of allChips) await $`cargo ${chips[chip].build} --locked`;
    // The CD audio suite's loopback build (hil/audio.sh).
    await $`cargo fw-rp2350 --locked --target-dir target/audio-loop`.env({ SPORK_AUDIO_LOOPBACK: "1" });
    await $`cargo run --locked -p spork-cli --bin spork-board -- image hil/board.toml target/board-config.bin`;
    // The lab PC makes the lab configuration's image (hil/lib.sh, lab_board)
    // with this one, static: it has no Rust.
    await $`cargo build --locked --release -p spork-cli --bin spork-board --target ${musl}`;
    await Deno.copyFile(`target/${musl}/release/spork-board`, "target/spork-board");
  });

  const suites = allChips.map((board) =>
    p.step(board, { ...lab, needs: [build], env: { ...patience, HIL_BOARD: board } }, async (c) => {
      const { $, from } = c, failed: string[] = [];
      await $`cp -r ${from(build).dir}/target fw`;
      for (const [suite, args] of Object.entries({
        smoke: ["fw", "hil-out"],
        // CD images through the web interface, read by the host at SCSI ID 5
        // (TST-10); skipped when the board is not on the lab network.
        cdrom: ["hil-out/cdrom"],
        // The DaynaPORT at SCSI ID 6 against the lab network (NET-, TST-9);
        // the RP2040 skips (NET-54).
        dayna: ["hil-out/dayna"],
        debug: ["hil-out/debug"],
        // The card converted to native mode and back twice, through the web
        // interface and the console, each mode checked from the host (TST-12).
        modes: ["hil-out/modes"],
        // The build installed again through the web interface's API, as the
        // page does (TST-13); the board ends with the same firmware.
        install: ["fw", "hil-out/install"],
        // CD audio over I2S, read back by the loopback build (PLT-140 to
        // PLT-143); the RP2040 skips. Flashes the build back at its end.
        audio: ["fw", "hil-out/audio"],
        // The host's kernel log over the board's whole run: no USB reset or
        // enumeration error on its port (PLT-100).
        usbcheck: ["hil-out"],
      })) {
        // Every suite runs, whatever became of the one before.
        if (!await $`hil/${suite}.sh ${args}`.ok()) failed.push(suite);
      }
      await record(c, board);
      await keep(c, board);
      if (failed.length) throw new Error(`failed on the ${board}: ${failed.join(", ")}`);
    })
  );

  // The boards' WiFi client against test networks on the lab access point
  // (TST-9), both boards in every case at once, with the firmware that the
  // steps above left on them, each started from the lab configuration. It takes
  // the access point alone.
  p.step("wifi", { ...lab, needs: [build, ...suites], always: true, env: { ...patience, WIFI_BOARDS: allChips.join(" ") } }, async (c) => {
    const { $, from, glob } = c, { dir } = from(build);
    if (!glob(`${dir}/target/*`).length) throw new Error("there is no firmware to test");
    await $`cp -r ${dir}/target fw`;
    const passed = await $`hil/wifi.sh hil-out/wifi`.ok();
    await record(c, "wifi");
    await keep(c, "");
    if (!passed) throw new Error("the WiFi suite failed");
  });
});
