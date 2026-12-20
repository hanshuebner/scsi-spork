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
    // The RP2350's package comes with the board.
    assert!(
        chip != "rp2350"
            || (env::var_os("CARGO_FEATURE_PICO2").is_some()
                != env::var_os("CARGO_FEATURE_BASIC").is_some()),
        "the RP2350 builds for one board: enable the feature pico2 or basic"
    );
    let out = PathBuf::from(env::var_os("OUT_DIR").unwrap());
    let mut memory = fs::read_to_string(format!("memory/{chip}.x")).unwrap();
    // `SPORK_CODE_IN_FLASH` builds an RP2350 firmware whose code runs
    // from the flash through the XIP cache, for comparing its
    // performance with the code in RAM (TST-14); never a release.
    println!("cargo:rerun-if-env-changed=SPORK_CODE_IN_FLASH");
    if chip == "rp2350" && env::var_os("SPORK_CODE_IN_FLASH").is_some() {
        let end = "    } > RAM_TEXT_LOAD\n} INSERT BEFORE .ram_text;";
        assert!(
            memory.contains(end),
            "memory/rp2350.x: no end of .flash_text"
        );
        memory = memory.replace(
            end,
            &format!("        *(.text .text.*);\n        *(.rodata .rodata.*);\n{end}"),
        );
    }
    fs::write(out.join("memory.x"), memory).unwrap();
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
    let suffix = if dirty { "-dirty" } else { "" };
    println!("cargo:rustc-env=SPORK_COMMIT={commit}{suffix}");
    // The firmware's name (PLT-001a): the crate version for a clean build
    // of its `v<version>` tag, else a development build named by commit.
    let pkg = env::var("CARGO_PKG_VERSION").unwrap();
    let tagged = git(&["tag", "--points-at", "HEAD"])
        .is_some_and(|t| t.lines().any(|l| l == format!("v{pkg}")));
    // `SPORK_VERSION` in the environment names it instead, for tests of
    // the firmware update (a second image with another version).
    println!("cargo:rerun-if-env-changed=SPORK_VERSION");
    let version = if let Ok(v) = env::var("SPORK_VERSION") {
        v
    } else if tagged && !dirty {
        pkg
    } else {
        format!("dev-{commit}{suffix}")
    };
    println!("cargo:rustc-env=SPORK_VERSION={version}");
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
    // The commit's time in seconds since 1970: the floor of the start-up
    // time estimate (PLT-191b).
    let commit_time = git(&["log", "-1", "--format=%ct"])
        .filter(|t| t.parse::<u64>().is_ok())
        .unwrap_or_else(|| "0".into());
    println!("cargo:rustc-env=SPORK_COMMIT_TIME={commit_time}");
    println!("cargo:rerun-if-changed=../.git/HEAD");
    println!("cargo:rerun-if-changed=../.git/index");
    println!("cargo:rerun-if-changed=../.git/refs");
    // Edits make the tree dirty without touching the index.
    println!("cargo:rerun-if-changed=src");
    println!("cargo:rerun-if-changed=../crates");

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

        // The launch drive's offline page (USB-12): the board keys from
        // the schema, then two halves around the board export that the
        // firmware puts in when the host reads the page.
        let source = fs::read_to_string("src/web/offline.html").unwrap();
        let page = source.replace("\"@@KEYS@@\"", &offline_keys(&schema));
        let mut compact = String::new();
        spork_web::page::compact(&page, &mut compact).unwrap();
        let (head, tail) = compact
            .split_once("\"@@BOARD@@\"")
            .expect("the board marker of offline.html");
        let head = format!("{head}\"");
        let tail = format!("\"{tail}");
        // USB-12: at most 16 KiB with the board export.
        assert!(
            head.len() + tail.len() <= 13 * 1024,
            "offline.html takes {} bytes",
            head.len() + tail.len()
        );
        fs::write(out.join("offline-head.html"), head).unwrap();
        fs::write(out.join("offline-tail.html"), tail).unwrap();
        println!("cargo:rerun-if-changed=src/web/offline.html");
    }

    // The WiFi chip's firmware, packed in blocks (PLT-120): 231 KB raw,
    // about 153 KB packed; src/wifi/link.rs unpacks it a block at a time.
    {
        use std::io::Write as _;
        let fw = fs::read("cyw43/43439A0.bin").unwrap();
        let packed = spork_inflate::pack(&fw, |block| {
            let mut z = flate2::write::DeflateEncoder::new(Vec::new(), flate2::Compression::best());
            z.write_all(block).unwrap();
            z.finish().unwrap()
        });
        fs::write(out.join("43439A0.pack"), packed).unwrap();
        println!("cargo:rerun-if-changed=cyw43/43439A0.bin");
    }
}

/// The board keys of the offline page (USB-12) as a JavaScript array:
/// `[table, key, label, type, min, max, names, secret]` for each key of
/// the board configuration the forms show (WEB-100a).
fn offline_keys(schema: &str) -> String {
    use spork_config::schema::{FIELDS, Store, board_table};
    // Set in the text view alone, or kept by the board itself (BCF-62a).
    const LEFT_OUT: [&str; 3] = ["speed-grade", "enable-front-panel", "update-id"];
    let list = |name: &str| -> Option<&str> {
        let at = schema.find(&format!("\"{name}\":["))? + name.len() + 3;
        let end = schema[at..].find(']')? + at;
        Some(&schema[at..=end])
    };
    let mut out = String::from("[");
    for f in FIELDS
        .iter()
        .filter(|f| matches!(f.store, Store::Board | Store::BoardDefault))
        .filter(|f| !LEFT_OUT.contains(&f.key))
    {
        if out.len() > 1 {
            out.push(',');
        }
        let ty = format!("{:?}", f.ty).to_lowercase();
        let (min, max) = if f.max > f.min {
            (f.min.to_string(), f.max.to_string())
        } else {
            ("null".into(), "null".into())
        };
        let names = if f.list.is_empty() {
            "null"
        } else {
            list(f.list).unwrap_or("null")
        };
        out += &format!(
            "[\"{}\",\"{}\",\"{}\",\"{ty}\",{min},{max},{names},{}]",
            board_table(f).unwrap_or(f.table),
            f.key,
            f.label.replace('"', "\\\""),
            u8::from(f.secret)
        );
    }
    out.push(']');
    out
}
