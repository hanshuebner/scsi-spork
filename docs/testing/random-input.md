# Random-input tests

The host tests include seeded random-input tests (`tests/fuzz.rs` in
`spork-config`, `spork-cdrom`, `spork-tape`, `spork-disk` and `spork-fs`)
for the code that handles untrusted input: the `spork.toml` and
`bluescsi.ini` readers and the converter, cue sheets, SIMH TAP and TPC
images, FAT and exFAT card images, and random CDBs with random DATA OUT
through the engine against disk, CD-ROM and tape targets. Each input must
end in a value or an error, each command in one status byte with
consistent sense data; a panic, an access outside an image and a hang fail
the test.

`crates/spork-fuzz` holds the PRNG, the byte mutators and the driver;
`scsi_target::mock::fuzz` holds the random CDBs, the PHY that serves them
and the checks of each command's outcome.

| Variable | Meaning |
|---|---|
| `SPORK_FUZZ_ITERS` | Iterations per test; unset, each test runs a few hundred to a few thousand so `cargo test` stays fast |
| `SPORK_FUZZ_SEED` | Base seed |
| `SPORK_FUZZ_REPLAY` | Runs the one iteration with this seed (a failure prints it) |
| `SPORK_FUZZ_HANG_SECS` | Seconds an iteration may take before the run aborts as hung (default 60) |
| `SPORK_FUZZ_KEEP_GOING` | Collects every distinct panic location and reports them at the end |
| `SPORK_FUZZ_TRACE` | Prints each command the engine tests send |

A long run with overflow checks in an optimized build:

```
CARGO_PROFILE_RELEASE_OVERFLOW_CHECKS=true \
CARGO_PROFILE_RELEASE_DEBUG_ASSERTIONS=true \
SPORK_FUZZ_ITERS=1000000 SPORK_FUZZ_SEED=$RANDOM SPORK_FUZZ_KEEP_GOING=1 \
cargo test --release -p spork-cdrom --test fuzz -- --nocapture
```

A failure found this way gets a regression test of its own, named after
the requirement it breaks.
