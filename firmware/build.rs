//! Selects the memory layout for the chip and passes the linker scripts.

use std::{env, fs, path::PathBuf};

fn main() {
    let chip = match (
        env::var_os("CARGO_FEATURE_RP2040").is_some(),
        env::var_os("CARGO_FEATURE_RP2350").is_some(),
    ) {
        (true, false) => "rp2040",
        (false, true) => "rp2350",
        _ => panic!("enable exactly one of the features rp2040, rp2350"),
    };
    let out = PathBuf::from(env::var_os("OUT_DIR").unwrap());
    fs::copy(format!("memory/{chip}.x"), out.join("memory.x")).unwrap();
    println!("cargo:rustc-link-search={}", out.display());
    println!("cargo:rerun-if-changed=memory");
    println!("cargo:rustc-link-arg-bins=--nmagic");
    println!("cargo:rustc-link-arg-bins=-Tlink.x");
    if chip == "rp2040" {
        println!("cargo:rustc-link-arg-bins=-Tlink-rp.x");
    } else {
        // The code is copied to RAM before __pre_init (memory/rp2350.x).
        println!("cargo:rustc-link-arg-bins=--wrap=__pre_init");
    }
    println!("cargo:rustc-link-arg-bins=-Tdefmt.x");
}
