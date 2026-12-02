//! TetherKVM — a lightweight, offline USB KVM client.
//!
//! Combines an HDMI capture card (UVC) for video with a CH9329 UART-to-HID
//! controller for keyboard and mouse. No browser, no web server, no network.

#![cfg_attr(
    all(not(debug_assertions), target_os = "windows"),
    windows_subsystem = "windows"
)]

mod app;
mod gfx;
mod icons;
mod keymap;
mod logger;
mod platform;
mod session;
mod ui;

use std::path::PathBuf;

pub const APP_NAME: &str = "TetherKVM";
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

#[derive(Debug, Clone, Default)]
pub struct Args {
    /// Use simulated devices (clearly labelled in the UI).
    pub demo: bool,
    /// Separate settings profile, for running several KVM sessions at once.
    pub session: Option<String>,
    pub reset_settings: bool,
    pub log_level: Option<String>,
    pub settings_path: Option<PathBuf>,
    /// Quit automatically after this many seconds (for measurements).
    pub exit_after: Option<f64>,
    /// Demo mode only: write what the simulated target received to this
    /// file on exit (used by the automated GUI test).
    pub demo_report: Option<PathBuf>,
}

fn usage() -> String {
    format!(
        "{APP_NAME} {VERSION}\n\n\
         Usage: tetherkvm [options]\n\n\
         Options:\n\
         \x20 --demo                 Run with simulated capture card and HID controller\n\
         \x20 --session <name>       Use a separate settings profile (multiple sessions)\n\
         \x20 --settings <file>      Use a specific settings file\n\
         \x20 --reset-settings       Start with default settings (the old file is kept as .bak)\n\
         \x20 --list-devices         Print detected serial ports and capture devices, then exit\n\
         \x20 --log <level>          error|warn|info|debug|trace (default: info)\n\
         \x20 --exit-after <secs>    Quit after the given time (benchmarking)\n\
         \x20 --demo-report <file>   With --demo: write the simulated target's state on exit\n\
         \x20 --version              Print the version\n\
         \x20 --help                 Show this help\n"
    )
}

fn parse_args() -> Result<Args, String> {
    let mut a = Args::default();
    let mut it = std::env::args().skip(1);
    while let Some(arg) = it.next() {
        match arg.as_str() {
            "--demo" => a.demo = true,
            "--session" => a.session = Some(it.next().ok_or("--session needs a name")?),
            "--settings" => {
                a.settings_path = Some(it.next().ok_or("--settings needs a path")?.into())
            }
            "--reset-settings" => a.reset_settings = true,
            "--log" => a.log_level = Some(it.next().ok_or("--log needs a level")?),
            "--demo-report" => {
                a.demo_report = Some(it.next().ok_or("--demo-report needs a path")?.into())
            }
            "--exit-after" => {
                a.exit_after = Some(
                    it.next()
                        .and_then(|s| s.parse().ok())
                        .ok_or("--exit-after needs seconds")?,
                )
            }
            "--list-devices" => {
                list_devices();
                std::process::exit(0);
            }
            "--version" | "-V" => {
                println!("{APP_NAME} {VERSION}");
                std::process::exit(0);
            }
            "--help" | "-h" => {
                println!("{}", usage());
                std::process::exit(0);
            }
            // macOS passes -psn_... when launched from Finder on old versions.
            s if s.starts_with("-psn_") => {}
            other => return Err(format!("unknown option '{other}'\n\n{}", usage())),
        }
    }
    Ok(a)
}

fn list_devices() {
    println!("Serial ports:");
    for p in kvm_hid::discovery::list_ports() {
        let ids = p
            .usb
            .as_ref()
            .map(|u| format!(" [{:04x}:{:04x}]", u.vid, u.pid))
            .unwrap_or_default();
        println!(
            "  {}{ids}  likelihood={}",
            p.display_name(),
            p.kvm_likelihood()
        );
    }
    println!("Capture devices:");
    for d in kvm_video::backend::list_devices() {
        let ids = match (d.vid, d.pid) {
            (Some(v), Some(p)) => format!(" [{v:04x}:{p:04x}]"),
            _ => String::new(),
        };
        println!("  {} ({}){ids}", d.name, d.id);
        if let Ok(modes) = kvm_video::backend::list_modes(&d) {
            for m in modes {
                println!("      {m}");
            }
        }
    }
}

/// Settings and log locations: `~/.config/tetherkvm` (Linux),
/// `~/Library/Application Support/TetherKVM` (macOS),
/// `%APPDATA%\TetherKVM\config` (Windows).
pub fn project_dirs() -> Option<directories::ProjectDirs> {
    directories::ProjectDirs::from("", "", "TetherKVM")
}

/// Copy settings written by pre-release builds (named "DezKVM Desktop")
/// into the TetherKVM settings folder the first time TetherKVM starts, so
/// remembered devices and preferences carry over. The old folder is left
/// untouched.
fn migrate_legacy_settings() {
    let (Some(new), Some(old)) = (
        project_dirs(),
        directories::ProjectDirs::from("org", "DezKVM", "DezKVM Desktop"),
    ) else {
        return;
    };
    let (new, old) = (new.config_dir(), old.config_dir());
    // On macOS the log folder is the same as the settings folder, so check
    // for settings files rather than for the folder itself.
    let has_toml = |dir: &std::path::Path| {
        std::fs::read_dir(dir).is_ok_and(|rd| {
            rd.flatten()
                .any(|e| e.path().extension().is_some_and(|x| x == "toml"))
        })
    };
    if has_toml(new) || !has_toml(old) {
        return;
    }
    let Ok(entries) = std::fs::read_dir(old) else {
        return;
    };
    if std::fs::create_dir_all(new).is_err() {
        return;
    }
    for e in entries.flatten() {
        let p = e.path();
        if p.extension().is_some_and(|x| x == "toml") {
            if let Some(name) = p.file_name() {
                match std::fs::copy(&p, new.join(name)) {
                    Ok(_) => log::info!("imported settings from {}", p.display()),
                    Err(err) => log::warn!("could not import {}: {err}", p.display()),
                }
            }
        }
    }
}

fn main() {
    #[cfg(windows)]
    if std::env::args().len() > 1 {
        // Release builds use the GUI subsystem; attach to the launching
        // console so --help/--list-devices output is visible.
        unsafe {
            windows_sys::Win32::System::Console::AttachConsole(
                windows_sys::Win32::System::Console::ATTACH_PARENT_PROCESS,
            )
        };
    }
    let args = match parse_args() {
        Ok(a) => a,
        Err(e) => {
            eprintln!("{e}");
            std::process::exit(2);
        }
    };
    logger::init(args.log_level.as_deref());
    log::info!(
        "{APP_NAME} {VERSION} starting ({} {})",
        std::env::consts::OS,
        std::env::consts::ARCH
    );
    if args.settings_path.is_none() {
        migrate_legacy_settings();
    }
    if let Err(e) = app::run(args) {
        log::error!("{e}");
        eprintln!("{APP_NAME}: {e}");
        std::process::exit(1);
    }
}
