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
    }
    // Code is copied to RAM before __pre_init (memory/<chip>.x).
    println!("cargo:rustc-link-arg-bins=--wrap=__pre_init");
    println!("cargo:rustc-link-arg-bins=-Tdefmt.x");

    // The commit the firmware is built from, for the first log line;
    // "-dirty" when the work tree has uncommitted changes.
    let git = |args: &[&str]| {
        std::process::Command::new("git")
            .args(args)
            .output()
            .ok()
            .filter(|o| o.status.success())
            .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
    };
    let commit = git(&["rev-parse", "--short=10", "HEAD"]).unwrap_or_else(|| "unknown".into());
    let dirty =
        git(&["status", "--porcelain", "--untracked-files=no"]).is_some_and(|s| !s.is_empty());
    println!(
        "cargo:rustc-env=SPORK_COMMIT={commit}{}",
        if dirty { "-dirty" } else { "" }
    );
    // The date of that commit as MMDDYY: the build date in the TDC 3820
    // INQUIRY data (TAP-101).
    let date = git(&["log", "-1", "--format=%cd", "--date=format:%m%d%y"])
        .filter(|d| d.len() == 6)
        .unwrap_or_else(|| "000000".into());
    println!("cargo:rustc-env=SPORK_BUILD_DATE={date}");
    // The same date as YYMMDD: the INQUIRY firmware identification
    // (TGT-97).
    let yymmdd = format!("{}{}", &date[4..6], &date[0..4]);
    println!("cargo:rustc-env=SPORK_BUILD_YYMMDD={yymmdd}");
    println!("cargo:rerun-if-changed=../.git/HEAD");
    println!("cargo:rerun-if-changed=../.git/index");

    // The web page, gzipped, for the flash (WEB-10); both chips serve it.
    {
        use std::io::Write as _;
        let source = fs::read_to_string("src/web/index.html").unwrap();
        let mut page = String::new();
        spork_web::page::compact(&source, &mut page).unwrap();
        let mut gz = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::best());
        gz.write_all(page.as_bytes()).unwrap();
        fs::write(out.join("index.html.gz"), gz.finish().unwrap()).unwrap();
        println!("cargo:rerun-if-changed=src/web/index.html");
        // The configuration schema of the forms (WEB-100).
        let mut schema = String::new();
        spork_config::schema::write_json(&mut schema).unwrap();
        let mut gz = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::best());
        gz.write_all(schema.as_bytes()).unwrap();
        fs::write(out.join("schema.json.gz"), gz.finish().unwrap()).unwrap();
    }
}
