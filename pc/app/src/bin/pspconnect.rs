//! pspconnect: PSP ad hoc multiplayer over the internet, through the USB cable.
//!
//! On the PSP, PSP-Connect's game plugin (aemu, built to work over USB) sends the
//! game's ad hoc lobby and traffic down the USB cable. This program relays it to
//! a game server: the one bundled with PSP-Connect, running on this PC, or another
//! aemu server named with --server.
//!
//! 1. If the PSP's memory stick is mounted (USB Connection mode): offers to install
//!    or update PSP-Connect's PSP files and turn its plugin on.
//! 2. Starts the bundled game server (unless --server).
//! 3. Waits for the PSP (a game running with the plugin), relays, and waits again
//!    when it goes away.

use std::time::{Duration, Instant};

use anyhow::{bail, Result};
use nusb::DeviceInfo;
use pspconnect::console::{ask_yes_no, wait_for_enter};
use pspconnect::driver;
use pspconnect::psp::{self, Seen, DRIVER_GRACE};
use pspconnect::relay::Relay;
use pspconnect::server::{Bundled, Target, LOBBY_PORT, RELAY_PORT, STATUS_PORT};
use pspconnect::setup::{self, AppStatus, PluginState};
use pspconnect::usb::{self, UsbLink};

/// println! that also goes to pspconnect.log.
macro_rules! say {
    () => { pspconnect::console::say("") };
    ($($arg:tt)*) => { pspconnect::console::say(&format!($($arg)*)) };
}

const USAGE: &str = "\
Usage: pspconnect [--server HOST]

  --server HOST   use the aemu server at HOST (ports 27312 and 27313) instead of
                  the one built into PSP-Connect, which runs on this PC";

struct Options {
    server: Option<String>,
}

fn parse_args(args: &[String]) -> Result<Options> {
    let mut opts = Options { server: None };
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--server" => match it.next() {
                Some(h) if !h.is_empty() => opts.server = Some(h.clone()),
                _ => bail!("--server needs a host name or address"),
            },
            "--help" | "-h" | "/?" => bail!("{USAGE}"),
            other => bail!("unknown option {other}\n\n{USAGE}"),
        }
    }
    Ok(opts)
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    if args.get(1).map(String::as_str) == Some("--install-driver") {
        std::process::exit(psp::helper_main(&args));
    }
    let log = pspconnect::console::open_log("pspconnect.log");
    say!("==================== {} ====================", driver::local_time());
    say!("PSP-Connect {}", env!("CARGO_PKG_VERSION"));
    if let Some(path) = log {
        say!("(This window's text is also saved to {}.)", path.display());
    }
    say!();
    let opts = match parse_args(&args[1..]) {
        Ok(o) => o,
        Err(e) => {
            say!("{e}");
            std::process::exit(2);
        }
    };
    if let Err(e) = run(opts) {
        say!();
        say!("PSP-Connect stopped: {e:#}");
        wait_for_enter();
        std::process::exit(1);
    }
}

fn run(opts: Options) -> Result<()> {
    let mut setup_done = memstick_setup();

    let target = match opts.server {
        Some(host) => Target::Remote(host),
        None => Target::Local,
    };
    let mut bundled = None;
    match &target {
        Target::Local => {
            let b = Bundled::start()?;
            say!("Game server: running on this PC (lobby status page: http://127.0.0.1:{STATUS_PORT}).");
            say!("  Its log: {}", b.log_path().display());
            bundled = Some(b);
        }
        Target::Remote(host) => {
            let _ = target.resolver()?; // fail now if the name does not resolve
            say!("Game server: {host}");
        }
    }

    say!();
    say!("Waiting for the PSP. With the USB cable connected, start a UMD or ISO game on it:");
    say!("PSP-Connect's plugin starts the USB link inside games. Press Ctrl+C here to quit.");
    loop {
        let info = wait_for_psp(&mut setup_done, &mut bundled)?;
        if let Err(e) = session(&info, &target, &mut bundled) {
            say!("Connection ended: {e:#}");
        }
        if let Some(e) = bundled.as_mut().and_then(Bundled::exited) {
            bail!("{e}");
        }
        say!();
        say!("Waiting for the PSP again (start a game; it connects by itself)...");
        // The device may still be there for a moment after a failure: don't spin on it.
        std::thread::sleep(Duration::from_secs(2));
    }
}

/// When the PSP's memory stick is mounted (USB Connection mode): offers to install or
/// update PSP-Connect's files, to turn its plugin on, and to turn off plugins that would
/// take the USB port. Returns false if no memory stick is mounted.
fn memstick_setup() -> bool {
    let drives = setup::find_psp_drives();
    if drives.is_empty() {
        return false;
    }
    for drive in &drives {
        say!("PSP memory stick found at {}.", drive.root.display());
        if !drive.ark4 {
            say!("  ARK-4 was not found on it. PSP-Connect's plugin needs the ARK-4 custom firmware.");
        }
        if !setup::memstick_files_embedded() {
            say!("  (This build of PSP-Connect has no PSP files built in; build the PSP parts first.)");
        } else {
            match setup::memstick_files_status(drive) {
                AppStatus::UpToDate => say!("  PSP-Connect's PSP files: installed and up to date."),
                status => {
                    say!("  PSP-Connect's PSP files: {}.", if status == AppStatus::Missing {
                        "not installed"
                    } else {
                        "an older version, or another aemu install"
                    });
                    say!("  They are aemu's ad hoc modules built to work over USB, and usblink.prx (in kd\\),");
                    say!("  and the game plugin, SEPLUGINS\\atpro.prx.");
                    let replaced = setup::memstick_files_replaced(drive);
                    if !replaced.is_empty() {
                        say!("  These files are already on the memory stick and will be replaced: {}", replaced.join(", "));
                    }
                    if ask_yes_no("  Copy them to the PSP now?") {
                        match setup::install_memstick_files(drive) {
                            Ok(()) => say!("  Copied."),
                            Err(e) => say!("  Copy failed: {e}"),
                        }
                    }
                }
            }
            match setup::plugin_state(drive) {
                PluginState::Enabled => say!("  Game plugin: on."),
                state => {
                    say!("  Game plugin ({}): {} in PLUGINS.TXT.", setup::PLUGIN_PATH,
                             if state == PluginState::Off { "off" } else { "not listed" });
                    if ask_yes_no("  Turn it on for UMD and ISO games? (A backup of PLUGINS.TXT is kept.)") {
                        match setup::enable_plugin(drive) {
                            Ok(txt) => say!("  Turned on in {}.", txt.display()),
                            Err(e) => say!("  Could not change PLUGINS.TXT: {e}"),
                        }
                    }
                }
            }
        }
        for c in setup::find_usb_conflicts(drive) {
            say!("  Plugin {} (on for \"{}\" in {}) also uses the PSP's USB port.",
                     c.line.path, c.line.runlevel, c.plugins_txt.display());
            say!("  Only one program can use the USB port at a time, so it must be off for PSP-Connect.");
            if ask_yes_no("  Turn it off? (A backup of PLUGINS.TXT is kept so it can be turned back on.)") {
                match setup::disable_plugin(&c) {
                    Ok(backup) => say!("  Turned off. Backup: {}", backup.display()),
                    Err(e) => say!("  Could not change PLUGINS.TXT: {e}"),
                }
            }
        }
    }
    say!();
    say!("Next, on the PSP: leave USB Connection (press O) and start a UMD or ISO game.");
    true
}

fn wait_for_psp(setup_done: &mut bool, bundled: &mut Option<Bundled>) -> Result<DeviceInfo> {
    let mut driverless_since: Option<Instant> = None;
    let mut last_hint = Instant::now();
    let mut log = |line: String| say!("{line}");
    loop {
        if let Some(e) = bundled.as_mut().and_then(Bundled::exited) {
            bail!("{e}");
        }
        match psp::find() {
            Some(Seen::Listed(info)) => {
                if usb::has_winusb(&info) {
                    return Ok(info);
                }
                let current = usb::driver_name(&info).unwrap_or_else(|| "none".into());
                return psp::install_driver(&mut log, info.product_id(), &current);
            }
            Some(Seen::NoDriver(c)) => {
                let since = *driverless_since.get_or_insert_with(|| {
                    say!("PSP found; waiting for Windows to load its USB driver...");
                    Instant::now()
                });
                if since.elapsed() >= DRIVER_GRACE {
                    let current = c.service.clone().unwrap_or_else(|| "none".into());
                    return psp::install_driver(&mut log, c.pid, &current);
                }
            }
            None => {
                driverless_since = None;
                let devices = psp::list_devices();
                let mass_storage = usb::psp_in_mass_storage_mode(&devices);
                if mass_storage && !*setup_done && memstick_setup() {
                    *setup_done = true;
                }
                if last_hint.elapsed() >= Duration::from_secs(60) {
                    if mass_storage {
                        say!("The PSP is in USB Connection mode: press O on the PSP to leave it, then start a game.");
                    } else {
                        say!("Still waiting: start a UMD or ISO game on the PSP, with the USB cable connected.");
                    }
                    last_hint = Instant::now();
                }
            }
        }
        std::thread::sleep(Duration::from_millis(500));
    }
}

fn kb(bytes: u64) -> String {
    format!("{} KB", bytes.div_ceil(1024))
}

/// One PSP connection: handshake, then relay until the link ends.
fn session(info: &DeviceInfo, target: &Target, bundled: &mut Option<Bundled>) -> Result<()> {
    let mut link = UsbLink::open(info)?;
    let h = psp::hello(&mut link)?;
    say!();
    say!("{}  PSP connected ({}, {}).", driver::local_time(), psp::speed_name(h.speed), h.build);
    let relay = Relay::start(link, target.resolver()?)?;

    let started = Instant::now();
    let mut shown = None;
    let mut server_error = None;
    while !relay.link_down() {
        std::thread::sleep(Duration::from_millis(250));
        if let Some(e) = bundled.as_mut().and_then(Bundled::exited) {
            server_error = Some(e);
            break;
        }
        let st = relay.stats();
        let lobby = st.open.get(&LOBBY_PORT).copied().unwrap_or(0) > 0;
        let game = st.open.get(&RELAY_PORT).copied().unwrap_or(0);
        let now = (lobby, game, st.open_failures);
        if shown != Some(now) {
            let failed = if st.open_failures > 0 {
                format!(", {} connection(s) refused by the server", st.open_failures)
            } else {
                String::new()
            };
            say!("{}  lobby: {}, game connections: {}{}", driver::local_time(),
                     if lobby { "connected" } else { "not connected" }, game, failed);
            shown = Some(now);
        }
    }
    let st = relay.stats();
    relay.stop();
    if let Some(e) = server_error {
        bail!("{e}");
    }
    say!("{}  PSP disconnected after {} min ({} to the PSP, {} from it).", driver::local_time(),
             started.elapsed().as_secs() / 60, kb(st.bytes_to_psp), kb(st.bytes_from_psp));
    Ok(())
}
