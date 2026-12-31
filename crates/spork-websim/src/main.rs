//! `spork-websim`: serves the web page and its API from a simulated
//! board (`docs/testing/web-simulator.md`).

use std::path::PathBuf;
use std::process::ExitCode;

use spork_websim::{Chip, Link, Options, card, http};

const USAGE: &str = "\
usage: spork-websim [options]

  --chip rp2040|rp2350   chip profile (default rp2350)
  --scenario NAME        the SD card to start with (default disks)
  --list-scenarios       lists the scenarios
  --port N               port (default 8080; 0 picks a free one)
  --bind ADDR            address to listen on (default 127.0.0.1)
  --no-wifi-chip         a module without WiFi (Pico, Pico 2)
  --sca                  a board with an SCA connector
  --switch open|closed|none
                         the image switch at start (default open), none
                         for a board without its input
  --link usb|wifi        the link the page comes over (default usb);
                         wifi asks for the board's [web] password
  --board FILE           board configuration text the board starts with
  --state DIR            writes the card to DIR/card and the board
                         configuration to DIR/board.toml, and reads them
                         back at the next start
  --page FILE            the page to serve (default the checkout's
                         firmware/src/web/index.html, read on every request)
  --workers N            HTTP workers (default the chip's: 4 or 2; 0 for the
                         default)
  --all-devices          serves CD-ROM images too
  --seed N               seed of the simulated randomness
  --initiator auto|manual
                         initiator mode with a disk at ID 4 and a tape at
                         ID 3, imaged automatically or from the page
  --version V            the firmware version the board reports (default a
                         development build)
  --initiator-at MS      initiator mode's clock stands still at MS
  --update-check on|off|ask
                         answers the update question at start (default
                         ask: the stored configuration decides)
";

fn main() -> ExitCode {
    let mut opts = Options::default();
    let mut bind = "127.0.0.1".to_string();
    let mut port = 8080u16;
    let mut args = std::env::args().skip(1);
    while let Some(a) = args.next() {
        let mut value = |name: &str| args.next().ok_or_else(|| format!("{name} needs a value"));
        let r: Result<(), String> = (|| {
            match a.as_str() {
                "--chip" => {
                    opts.chip = match value("--chip")?.to_ascii_lowercase().as_str() {
                        "rp2040" => Chip::Rp2040,
                        "rp2350" => Chip::Rp2350,
                        c => return Err(format!("unknown chip {c}")),
                    }
                }
                "--scenario" => {
                    let s = value("--scenario")?;
                    if card::scenario(&s).is_none() {
                        return Err(format!("unknown scenario {s}; --list-scenarios lists them"));
                    }
                    opts.scenario = s;
                }
                "--list-scenarios" => {
                    for (name, what) in card::SCENARIOS {
                        println!("{name:12} {what}");
                    }
                    std::process::exit(0);
                }
                "--port" => {
                    port = value("--port")?
                        .parse()
                        .map_err(|_| "--port takes a number".to_string())?
                }
                "--bind" => bind = value("--bind")?,
                "--no-wifi-chip" => opts.wifi_chip = false,
                "--sca" => opts.sca = true,
                "--switch" => {
                    opts.switch = match value("--switch")?.as_str() {
                        "open" => Some(false),
                        "closed" => Some(true),
                        "none" => None,
                        _ => return Err("--switch takes open, closed or none".into()),
                    }
                }
                "--link" => {
                    opts.link = match value("--link")?.as_str() {
                        "usb" => Link::Usb,
                        "wifi" => Link::Wifi,
                        l => return Err(format!("unknown link {l}")),
                    }
                }
                "--board" => {
                    let f = value("--board")?;
                    opts.board = Some(std::fs::read(&f).map_err(|e| format!("reading {f}: {e}"))?);
                }
                "--state" => opts.state = Some(PathBuf::from(value("--state")?)),
                "--page" => opts.page = PathBuf::from(value("--page")?),
                "--workers" => {
                    opts.workers = value("--workers")?
                        .parse()
                        .map_err(|_| "--workers takes a number".to_string())?
                }
                "--all-devices" => opts.all_devices = true,
                "--initiator" => {
                    opts.initiator = match value("--initiator")?.as_str() {
                        "auto" => Some(true),
                        "manual" => Some(false),
                        _ => return Err("--initiator takes auto or manual".into()),
                    }
                }
                "--version" => opts.version = Some(value("--version")?),
                "--initiator-at" => {
                    opts.initiator_at = Some(
                        value("--initiator-at")?
                            .parse()
                            .map_err(|_| "--initiator-at takes milliseconds".to_string())?,
                    )
                }
                "--seed" => {
                    opts.seed = value("--seed")?
                        .parse()
                        .map_err(|_| "--seed takes a number".to_string())?
                }
                "--update-check" => {
                    opts.update_check = match value("--update-check")?.as_str() {
                        "on" => Some(true),
                        "off" => Some(false),
                        "ask" => None,
                        _ => return Err("--update-check takes on, off or ask".into()),
                    }
                }
                "-h" | "--help" => {
                    print!("{USAGE}");
                    std::process::exit(0);
                }
                other => return Err(format!("unknown option {other}")),
            }
            Ok(())
        })();
        if let Err(e) = r {
            eprintln!("spork-websim: {e}\n\n{USAGE}");
            return ExitCode::from(2);
        }
    }
    if !opts.page.exists() {
        eprintln!(
            "spork-websim: the page {} is missing; pass --page",
            opts.page.display()
        );
        return ExitCode::from(2);
    }
    let server = match http::start(opts, &bind, port) {
        Ok(s) => s,
        Err(e) => {
            eprintln!("spork-websim: listening on {bind}:{port}: {e}");
            return ExitCode::FAILURE;
        }
    };
    let a = server.addr;
    let host = if a.ip().is_unspecified() {
        "127.0.0.1".to_string()
    } else {
        a.ip().to_string()
    };
    println!("listening on http://{host}:{}/", a.port());
    println!("control page http://{host}:{}/sim", a.port());
    loop {
        std::thread::park();
    }
}
