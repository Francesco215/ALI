//! `zmk-fw`: the firmware side of the studio, from a terminal.
//!
//!   zmk-fw targets <repo>              list build.yaml's targets
//!   zmk-fw setup <repo>                install/update the build environment
//!   zmk-fw build <repo> [target|all]   build (default: the keymap's half)
//!   zmk-fw drives                      list mounted UF2 bootloader drives
//!   zmk-fw port <repo> [target]        show the keyboard's USB serial port
//!   zmk-fw rule <repo>                 Linux: print the udev rule that lets this user
//!                                      restart the keyboard (the app installs it
//!                                      with pkexec; or: sudo tee …)
//!   zmk-fw flash <repo> [target]       build, restart into the bootloader
//!                                      (or wait for a double-tap), copy

use std::io::Write as _;
use std::path::Path;
use std::process::ExitCode;
use std::time::{Duration, Instant};

use zmk_firmware::config::{ConfigRepo, Target};
use zmk_firmware::toolchain::{Event, Readiness, Toolchain};
use zmk_firmware::{flash, usb, Error};

#[cfg(target_os = "linux")]
const USAGE: &str = "usage: zmk-fw targets|setup|build|drives|port|rule|flash <zmk-config repo> [target|all]";
#[cfg(target_os = "macos")]
const USAGE: &str = "usage: zmk-fw targets|setup|build|drives|port|flash <zmk-config repo> [target|all]";

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match run(&args) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("error: {e}");
            ExitCode::FAILURE
        }
    }
}

fn report(verbose: bool) -> impl FnMut(Event) {
    let mut last = Instant::now();
    move |event| match event {
        Event::Step(s) => eprintln!("==> {s}"),
        Event::Progress { done, total } => {
            if last.elapsed() > Duration::from_millis(250) || done == total {
                eprint!("\r[{done}/{total}]   ");
                let _ = std::io::stderr().flush();
                last = Instant::now();
            }
        }
        Event::Line(l) if verbose => eprintln!("{l}"),
        Event::Line(_) => {}
    }
}

fn pick<'a>(repo: &'a ConfigRepo, name: Option<&str>) -> Result<Vec<&'a Target>, Error> {
    match name {
        None => repo.keymap_target().map(|t| vec![t]).ok_or_else(|| Error::new("build.yaml has no targets")),
        Some("all") => Ok(repo.targets.iter().collect()),
        Some(name) => repo
            .targets
            .iter()
            .find(|t| t.name() == name || t.artifact_name == name)
            .map(|t| vec![t])
            .ok_or_else(|| Error::new(format!("no target {name} in build.yaml"))),
    }
}

fn run(args: &[String]) -> Result<(), Error> {
    let cmd = args.first().map(String::as_str).ok_or_else(|| Error::new(USAGE))?;
    if cmd == "drives" {
        flash::mount_bootloaders();
        for d in flash::find_drives() {
            println!("{}\t{}\t{}", d.mount.display(), d.model, d.board_id);
        }
        return Ok(());
    }
    let repo = ConfigRepo::load(Path::new(args.get(1).ok_or_else(|| Error::new(USAGE))?))?;
    let tc = Toolchain::default();
    let verbose = std::env::var_os("ZMK_FW_VERBOSE").is_some();
    match cmd {
        "targets" => {
            for t in &repo.targets {
                let star = if Some(t) == repo.keymap_target() { "*" } else { " " };
                println!("{star} {}\t{}\t{}", t.name(), t.board, t.artifact_name);
            }
            println!("toolchain: {:?} ({})", tc.readiness(&repo), tc.home.display());
        }
        "setup" => tc.setup(&repo, &mut report(true))?,
        #[cfg(target_os = "linux")]
        "rule" => {
            let target = pick(&repo, None)?[0];
            print!("{}", usb::access_rule(&tc.usb_ids(&repo, target)));
            eprintln!("install: zmk-fw rule <repo> | sudo tee {} > /dev/null && sudo udevadm control --reload-rules && sudo udevadm trigger", usb::RULE_PATH);
        }
        "port" => {
            for target in pick(&repo, args.get(2).map(String::as_str))? {
                let ids = tc.usb_ids(&repo, target);
                let port = usb::find_port(&ids).filter(|_| ids.restartable);
                println!(
                    "{}\t{:04x}:{:04x} {:?}\tplugged in: {}\trestart over USB: {}",
                    target.name(),
                    ids.vid,
                    ids.pid,
                    ids.product.clone().unwrap_or_default(),
                    usb::plugged_in(&ids),
                    match port {
                        Some(p) => format!("{} ({})", p.tty.display(), if p.accessible { "accessible" } else { "no access" }),
                        None => "none".into(),
                    }
                );
            }
        }
        "build" | "flash" => {
            if tc.readiness(&repo) != Readiness::Ready {
                return Err(Error::new("the build environment is not set up: run `zmk-fw setup <repo>`"));
            }
            for target in pick(&repo, args.get(2).map(String::as_str))? {
                eprintln!("==> Building {}", target.name());
                let out = tc.build(&repo, target, &mut report(verbose))?;
                eprintln!("\n{} in {:.1} s", out.uf2.display(), out.duration.as_secs_f32());
                if cmd == "flash" {
                    let ids = tc.usb_ids(&repo, target);
                    match usb::find_port(&ids).filter(|_| ids.restartable) {
                        Some(p) if p.accessible => {
                            eprintln!("==> Restarting {} into its bootloader ({})", target.name(), p.tty.display());
                            usb::restart_to_bootloader(&p.tty)?;
                            eprintln!("    (no drive within a few seconds: double-tap reset)");
                        }
                        _ => eprintln!("==> Double-tap reset on {} …", target.name()),
                    }
                    let drive = loop {
                        flash::mount_bootloaders();
                        let drives: Vec<_> = flash::find_drives()
                            .into_iter()
                            .filter(|d| d.matches_board(&target.board) != Some(false))
                            .collect();
                        if let Some(d) = drives.into_iter().next() {
                            break d;
                        }
                        std::thread::sleep(Duration::from_millis(300));
                    };
                    eprintln!("==> Copying to {} ({})", drive.mount.display(), drive.board_id);
                    flash::flash(&out.uf2, &drive)?;
                    eprintln!("==> Flashed {}", target.name());
                }
            }
        }
        _ => return Err(Error::new(USAGE)),
    }
    Ok(())
}
