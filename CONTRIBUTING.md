# Contributing

Issues and pull requests go to
[GitHub](https://github.com/hanshuebner/scsi-spork). The repository there
is a mirror: development and CI, including the tests on real hardware,
run at [code.netzhansa.com](https://code.netzhansa.com/hanshuebner/scsi-spork),
and every push there replaces GitHub's branches. A pull request is
therefore not merged on GitHub: its commits are taken into the main
repository, keeping their author, and reach GitHub with the next push,
which closes the pull request.

## Clean room

The firmware is written clean-room. Its specification is
`docs/requirements/`, the SCSI standards and device manuals listed in
`manuals/catalog.md`, and the vendor datasheets.

A contribution must not come from the source code of GPL-licensed SCSI
emulator firmware (BlueSCSI, ZuluSCSI, SCSI2SD or their forks), their git
history, issues or pull requests. Behavior observed on such firmware, or
on real devices, is welcome as a description: what a host sent and what
came back. Where the requirements leave a question open, it goes to
`docs/requirements/open-questions.md` and is answered from the standards,
the manuals or measurements.

## Changes

- Requirements come first: a change in behavior names or adds the
  requirement IDs it follows, in `docs/requirements/`.
- Test names start with the requirement IDs they cover.
- A change a board owner notices gets a note under `## Unreleased` in
  `CHANGELOG.md`, written as `docs/release-notes.md` describes.
- Protocol logic goes into the `no_std` crates under `crates/`, testable
  on the host; `firmware/` holds board, PIO, DMA and peripheral code
  (`docs/architecture.md`).
- Before sending: `cargo fmt`, `cargo clippy --all-targets -- -D warnings`,
  `cargo test`, and the firmware builds `cargo fw-rp2040` and
  `cargo fw-rp2350`.

## Licenses

Contributions to the firmware are under the MIT license; changes to the
board designs in `hardware/` are under CERN-OHL-S v2.
