# scsi-spork

SCSI device emulator, initiator and bus analyzer firmware in Rust for RP2040
and RP2350. First target: the BlueSCSI v2 Desktop 50-pin board (October 2023
design) with Pico, Pico W, Pico 2 or Pico 2 W. Next: the project's own board
(`docs/hardware/new-board-requirements.md`). The firmware is MIT licensed.

## Clean-room rule

This repository is a clean-room implementation. The specification is
`docs/requirements/`, the SCSI standards and device manuals in `manuals/`,
and vendor datasheets (RP2040/RP2350, SD, PSRAM).

When implementing, never read, search, or copy from GPL-licensed SCSI
emulator firmware: BlueSCSI (`~/Development/privat/BlueSCSI`,
`~/Development/privat/BlueSCSI-v2`), ZuluSCSI, SCSI2SD, or their forks,
including their git history, issues, and pull requests. When the
requirements leave a question open, record it in
`docs/requirements/open-questions.md` and resolve it from the standards,
manuals, or measurements on real hardware.

The requirement documents themselves were written from observed behavior
of the existing firmware. They contain behavior, interface formats
(configuration keys, image file names, vendor command layouts) and
hardware facts, and no source code.

## Hardware

Board designs in `hardware/` are CERN-OHL-S v2; the v2 Desktop design comes
from the BlueSCSI hardware (see `hardware/README.md`).

## Working in the code

- Layout and layering: `docs/architecture.md`.
- `cargo test`, `cargo clippy --all-targets -- -D warnings` and `cargo fmt`
  for the host crates; `cargo fw-rp2040` / `cargo fw-rp2350` for firmware
  (`cargo fw-basic` for the Basic board).
  CI (`.forgejo/workflows/ci.yml`) runs all of them.
- Web page tests, after `cargo build -p spork-websim`:
  `node firmware/src/web/page-test.cjs`,
  `node firmware/src/web/offline-test.cjs` (the launch drive's offline
  page) and `node crates/spork-websim/page-sim-test.cjs` render the page's views
  without a browser; `npm ci --prefix crates/spork-websim/browser` once,
  then `node crates/spork-websim/browser/page-browser-test.cjs` runs the
  page in a headless Chromium against the simulator
  (`docs/testing/web-simulator.md`, "Tests").
- Test names start with the requirement IDs they cover (e.g.
  `tgt_77_sense_is_per_initiator…`).
- Protocol logic goes into `no_std` crates under `crates/`, testable on the
  host; `firmware/` holds only board, PIO, DMA and peripheral code.

## Release notes

`CHANGELOG.md` holds the release notes; `docs/release-notes.md` is the
style guide, and `python3 tools/release-feed.py check` checks the format
(CI runs it).

- A commit that changes what a board owner sees adds or updates a note
  under `## Unreleased`, in its group (Action needed, New, Changed,
  Fixed). Merge it into an existing note when it extends the same
  change; tests, CI, the rig, refactoring, requirement documents and
  board designs get no note.
- A note is one or two full sentences in the owner's terms: what they
  can do now, what works now, or the symptom that is gone and when it
  happened, with the hardware it concerns. No requirement IDs, commit
  subjects or internal names.
- At release time, rewrite the `Unreleased` notes as a whole: merge,
  reorder by importance, and add the summary paragraph that says what
  the release is about.
