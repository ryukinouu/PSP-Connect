//! pspconnect-usbtest: Phase 0 USB link test for PSP-Connect.
//!
//! 1. Finds the PSP running "PSP-Connect USB Test".
//! 2. If Windows has no driver for it, asks to install Windows' built-in WinUSB driver.
//! 3. Runs a handshake, latency, size and throughput tests over the link.
//! 4. Prints what the PSP's USB driver saw and writes usbtest-report.txt.

mod driver;
mod setup;
mod usb;

use std::io::{BufRead, Write};
use std::time::{Duration, Instant};

use anyhow::{bail, Result};
use nusb::MaybeFuture;
use pspconnect_link::frame::{self, HelloReply, StatsReply};

use usb::{UsbLink, PID_PLAIN, PID_WCID, PSP_VID};

/// Everything printed also goes into the report file.
struct Report {
    text: String,
}

impl Report {
    fn line(&mut self, s: impl AsRef<str>) {
        println!("{}", s.as_ref());
        self.text.push_str(s.as_ref());
        self.text.push('\n');
    }

    /// Appends this run to usbtest-report.txt next to the exe, so earlier runs are kept.
    fn save(&self) -> Option<std::path::PathBuf> {
        let dir = std::env::current_exe().ok()?.parent()?.to_path_buf();
        let path = dir.join("usbtest-report.txt");
        let mut f = std::fs::OpenOptions::new().create(true).append(true).open(&path).ok()?;
        let sep = if f.metadata().map(|m| m.len() > 0).unwrap_or(false) { "\n" } else { "" };
        write!(f, "{sep}{}", self.text).ok()?;
        Some(path)
    }
}

macro_rules! out {
    ($r:expr, $($arg:tt)*) => { $r.line(format!($($arg)*)) };
}

fn ask_yes_no(question: &str) -> bool {
    print!("{question} [Y/n] ");
    let _ = std::io::stdout().flush();
    let mut answer = String::new();
    if std::io::stdin().lock().read_line(&mut answer).is_err() {
        return false;
    }
    let a = answer.trim().to_ascii_lowercase();
    a.is_empty() || a == "y" || a == "yes"
}

fn wait_for_enter() {
    print!("\nPress Enter to close.");
    let _ = std::io::stdout().flush();
    let mut s = String::new();
    let _ = std::io::stdin().lock().read_line(&mut s);
}

fn list_devices() -> Vec<nusb::DeviceInfo> {
    nusb::list_devices().wait().map(|it| it.collect()).unwrap_or_default()
}

/// Elevated helper mode: `--install-driver <pid hex> <result file>`.
fn helper_main(args: &[String]) -> i32 {
    let pid = args.get(2).and_then(|s| u16::from_str_radix(s, 16).ok()).unwrap_or(PID_PLAIN);
    let result_path = args.get(3).cloned();
    let (code, msg) = match driver::install_winusb(PSP_VID, pid) {
        Ok(desc) => (0, format!("OK: {desc}")),
        Err(e) => (1, format!("FAILED: {e:#}")),
    };
    println!("{msg}");
    if let Some(p) = result_path {
        let _ = std::fs::write(p, &msg);
    }
    code
}

/// How the PSP-Connect USB device was found.
enum Seen {
    /// Listed by nusb, so a driver is loaded (maybe not WinUSB).
    Listed(nusb::DeviceInfo),
    /// Connected, but no driver has started for it, so nusb cannot see it.
    NoDriver(driver::Connected),
}

/// How long a connected device may stay without a driver before we offer to install one.
/// Windows needs a few seconds to load WinUSB by itself in the auto-driver mode.
const DRIVER_GRACE: Duration = Duration::from_secs(10);

fn wait_for_psp(r: &mut Report, setup_done: &mut bool) -> Option<Seen> {
    let mut start = Instant::now();
    let mut next_hint = Duration::ZERO;
    let mut driverless_since: Option<Instant> = None;
    out!(r, "Looking for the PSP...");
    loop {
        let devices = list_devices();
        if let Some(d) = usb::find_psp(&devices) {
            return Some(Seen::Listed(d.clone()));
        }
        if let Some(c) = driver::find_connected(PSP_VID, &[PID_PLAIN, PID_WCID]) {
            let since = *driverless_since.get_or_insert_with(|| {
                println!("  PSP found ({:04X}:{:04X}); waiting for Windows to load a driver...", PSP_VID, c.pid);
                Instant::now()
            });
            if since.elapsed() >= DRIVER_GRACE {
                return Some(Seen::NoDriver(c));
            }
            std::thread::sleep(Duration::from_millis(500));
            continue;
        }
        driverless_since = None;
        // The user opened USB Connection on the PSP after this tool started: do the setup now.
        if !*setup_done && usb::psp_in_mass_storage_mode(&devices) && setup_phase(r, true) {
            *setup_done = true;
            start = Instant::now();
            next_hint = Duration::from_secs(10);
            continue;
        }
        let waited = start.elapsed();
        if waited >= next_hint {
            if usb::psp_in_mass_storage_mode(&devices) {
                println!("  Your PSP is in \"USB Connection\" (memory stick) mode. Exit it, then start");
                println!("  \"PSP-Connect USB Test\" from the Game menu and press X.");
            } else {
                println!("  On the PSP: Game > Memory Stick > PSP-Connect USB Test, then press X.");
                println!("  Make sure the USB cable is plugged in.");
            }
            next_hint = waited + Duration::from_secs(10);
        }
        if waited > Duration::from_secs(180) {
            out!(r, "Gave up after 3 minutes: no PSP-Connect USB device found.");
            return None;
        }
        std::thread::sleep(Duration::from_millis(500));
    }
}

/// While the PSP is in USB Connection mode: install the test app and clear USB conflicts.
/// With `ask == false` only reports (used by --check-psp). Returns false if no memory stick is mounted.
fn setup_phase(r: &mut Report, ask: bool) -> bool {
    let drives = setup::find_psp_drives();
    if drives.is_empty() {
        return false;
    }
    for drive in &drives {
        out!(r, "PSP memory stick found at {} (ARK-4 installed: {})", drive.root.display(),
             if drive.ark4 { "yes" } else { "not found" });
        if setup::psp_files_embedded() {
            match setup::test_app_status(drive) {
                setup::AppStatus::UpToDate => out!(r, "  PSP-Connect USB Test app: installed and up to date"),
                status => {
                    let what = if status == setup::AppStatus::Missing { "not installed" } else { "an older version" };
                    out!(r, "  PSP-Connect USB Test app: {what}");
                    if ask && ask_yes_no("  Copy the PSP-Connect USB Test app to the PSP now?") {
                        match setup::install_test_app(drive) {
                            Ok(()) => out!(r, "  Copied to {}", drive.root.join(setup::TEST_APP_DIR).display()),
                            Err(e) => out!(r, "  Copy failed: {e}"),
                        }
                    }
                }
            }
        }
        let conflicts = setup::find_usb_conflicts(drive);
        if conflicts.is_empty() {
            out!(r, "  No other plugins are using the PSP's USB port.");
        }
        for c in conflicts {
            out!(r, "  Plugin {} (enabled for \"{}\" in {}) also uses the PSP's USB port.",
                 c.line.path, c.line.runlevel, c.plugins_txt.display());
            if !ask {
                continue;
            }
            println!("  Only one program can use the USB port at a time, so it must be off while PSP-Connect runs.");
            if ask_yes_no("  Turn it off? (A backup of PLUGINS.TXT is kept so it can be turned back on.)") {
                match setup::disable_plugin(&c) {
                    Ok(backup) => out!(r, "  Turned off. Backup: {}", backup.display()),
                    Err(e) => out!(r, "  Could not change PLUGINS.TXT: {e}"),
                }
            } else {
                out!(r, "  Left on: the USB test will probably fail while it is enabled.");
            }
        }
    }
    if ask {
        println!();
        println!("Next, on the PSP: leave USB Connection (press O), then open");
        println!("Game > Memory Stick > PSP-Connect USB Test and press X.");
        println!();
    }
    true
}

fn mode_name(pid: u16) -> &'static str {
    if pid == PID_WCID { "auto-driver experiment" } else { "normal" }
}

/// Returns the device once WinUSB is loaded for it, installing WinUSB if needed (and allowed).
fn ensure_driver(r: &mut Report, seen: Seen) -> Result<nusb::DeviceInfo> {
    let (pid, current) = match seen {
        Seen::Listed(info) => {
            let pid = info.product_id();
            let current = usb::driver_name(&info).unwrap_or_else(|| "none".into());
            out!(r, "Found PSP-Connect USB device {:04X}:{:04X} (bcdDevice {:04X}, {} mode), driver: {}",
                 info.vendor_id(), pid, info.device_version(), mode_name(pid), current);
            if usb::has_winusb(&info) {
                if pid == PID_WCID {
                    out!(r, "AUTO-DRIVER EXPERIMENT: SUCCESS - Windows loaded WinUSB by itself (no install needed).");
                }
                return Ok(info);
            }
            (pid, current)
        }
        Seen::NoDriver(c) => {
            let current = c.service.clone().unwrap_or_else(|| "none".into());
            out!(r, "Found PSP-Connect USB device {:04X}:{:04X} ({} mode) with no working driver after {} s",
                 PSP_VID, c.pid, mode_name(c.pid), DRIVER_GRACE.as_secs());
            out!(r, "  Windows: {}, driver service {}, Device Manager problem code {}{}",
                 c.instance_id, current, c.problem,
                 if c.problem == 28 { " (no driver installed)" } else { "" });
            (c.pid, current)
        }
    };
    install_driver(r, pid, &current)
}

fn install_driver(r: &mut Report, pid: u16, current: &str) -> Result<nusb::DeviceInfo> {
    if pid == PID_WCID {
        out!(r, "AUTO-DRIVER EXPERIMENT: Windows did NOT load WinUSB by itself (driver: {current}).");
    }
    out!(r, "WinUSB is not set up for the PSP yet (current driver: {current}).");
    println!();
    println!("PSP-Connect can set this up for you using WinUSB, the USB driver built into Windows.");
    println!("Nothing is downloaded. Windows will ask for administrator permission once.");
    if !ask_yes_no("Install the PSP USB driver now?") {
        bail!("driver not installed (you chose not to)");
    }

    let result = if driver::is_admin() {
        driver::install_winusb(PSP_VID, pid).map(|d| format!("OK: {d}"))
    } else {
        let result_file = std::env::temp_dir().join(format!("pspconnect-driver-{}.txt", std::process::id()));
        let args = format!("--install-driver {:04x} \"{}\"", pid, result_file.display());
        let code = driver::run_elevated(&args)?;
        let msg = std::fs::read_to_string(&result_file).unwrap_or_else(|_| format!("helper exit code {code}"));
        let _ = std::fs::remove_file(&result_file);
        if code == 0 {
            Ok(msg)
        } else {
            Err(anyhow::anyhow!(msg))
        }
    };
    match result {
        Ok(msg) => out!(r, "Driver install: {msg}"),
        Err(e) => {
            out!(r, "Driver install failed: {e:#}");
            out!(r, "Manual fallback: Device Manager > the PSP device > Update driver > Browse my computer >");
            out!(r, "  Let me pick > Universal Serial Bus devices > WinUsb Device.");
            bail!("no USB driver");
        }
    }

    // The device restarts with the new driver.
    for _ in 0..40 {
        std::thread::sleep(Duration::from_millis(250));
        let devices = list_devices();
        if let Some(d) = usb::find_psp(&devices) {
            if usb::has_winusb(d) {
                return Ok(d.clone());
            }
        }
    }
    bail!("the driver was installed but the PSP did not come back with it; unplug and replug the cable, then run this again")
}

fn percentile(sorted: &[Duration], p: f64) -> Duration {
    if sorted.is_empty() {
        return Duration::ZERO;
    }
    let idx = ((sorted.len() - 1) as f64 * p).round() as usize;
    sorted[idx]
}

fn us(d: Duration) -> String {
    format!("{:.0} us", d.as_secs_f64() * 1e6)
}

fn latency_test(r: &mut Report, link: &mut UsbLink, payload_len: usize, rounds: usize) -> Result<()> {
    let payload: Vec<u8> = (0..payload_len).map(|i| (i * 7 + 1) as u8).collect();
    let mut times = Vec::with_capacity(rounds);
    for i in 0..rounds {
        let chan = (i % 200) as u8;
        let t = Instant::now();
        let reply = link.request(frame::FRAME_ECHO, chan, &payload, Duration::from_secs(2))?;
        times.push(t.elapsed());
        if reply.payload != payload {
            bail!("echo {i} came back different ({} bytes instead of {})", reply.payload.len(), payload.len());
        }
    }
    times.sort();
    let avg = times.iter().sum::<Duration>() / times.len() as u32;
    out!(r, "  {:>5} B x{:<4} round trip: min {}  median {}  avg {}  p99 {}  max {}",
         payload_len, rounds, us(times[0]), us(percentile(&times, 0.5)), us(avg),
         us(percentile(&times, 0.99)), us(*times.last().unwrap()));
    Ok(())
}

fn throughput_test(r: &mut Report, link: &mut UsbLink, frame_len: usize, frames_per_write: usize, writes: usize) -> Result<()> {
    let payload = vec![0xA5u8; frame_len];
    let mut batch = Vec::new();
    for _ in 0..frames_per_write {
        frame::encode_into(&mut batch, frame::FRAME_ECHO, 0, &payload).unwrap();
    }
    let t = Instant::now();
    let mut received = 0usize;
    for _ in 0..writes {
        link.send_raw(batch.clone())?;
        let mut got = 0;
        while got < frames_per_write {
            match link.recv(Duration::from_secs(3))? {
                Some(f) if f.kind == (frame::FRAME_ECHO | frame::FRAME_REPLY) => {
                    got += 1;
                    received += f.payload.len();
                }
                Some(_) => {}
                None => bail!("throughput test: PSP stopped answering"),
            }
        }
    }
    let secs = t.elapsed().as_secs_f64();
    let mb = |b: usize| b as f64 / 1_000_000.0;
    let sent = frame_len * frames_per_write * writes;
    out!(r, "  {} x {} B frames per write: {:.2} MB/s to PSP + {:.2} MB/s back ({:.2} MB each way in {:.2} s)",
         frames_per_write, frame_len, mb(sent) / secs, mb(received) / secs, mb(sent), secs);
    Ok(())
}

fn run(r: &mut Report) -> Result<()> {
    let mut setup_done = setup_phase(r, true);
    let Some(seen) = wait_for_psp(r, &mut setup_done) else { bail!("PSP not found") };
    let info = ensure_driver(r, seen)?;
    let mut link = UsbLink::open(&info)?;
    out!(r, "USB link open. Max packet size {} bytes ({}).", link.max_packet_size(),
         if link.max_packet_size() >= 512 { "high speed" } else { "full speed" });

    let mut hello_req = Vec::new();
    hello_req.extend_from_slice(&frame::MAGIC.to_le_bytes());
    hello_req.extend_from_slice(&frame::PROTO_VERSION.to_le_bytes());
    let hello = link.request(frame::FRAME_HELLO, 0, &hello_req, Duration::from_secs(3))?;
    let Some(h) = HelloReply::parse(&hello.payload) else { bail!("malformed HELLO reply") };
    if h.magic != frame::MAGIC {
        bail!("HELLO reply has the wrong magic ({:08X})", h.magic);
    }
    out!(r, "Handshake OK: PSP protocol v{}, speed {}, max frame {} B, build \"{}\"",
         h.proto_version, match h.speed { 1 => "full", 2 => "high", _ => "?" }, h.max_frame, h.build);

    out!(r, "");
    out!(r, "Latency (PC -> PSP -> PC):");
    latency_test(r, &mut link, 16, 500)?;
    latency_test(r, &mut link, 256, 200)?;
    latency_test(r, &mut link, 1024, 200)?;
    latency_test(r, &mut link, 4096, 100)?;

    out!(r, "");
    out!(r, "Throughput (echo, one write at a time):");
    throughput_test(r, &mut link, 1024, 6, 300)?;
    throughput_test(r, &mut link, 4096, 1, 300)?;

    out!(r, "");
    let stats = link.request(frame::FRAME_STATS, 0, &[], Duration::from_secs(2))?;
    if let Some(s) = StatsReply::parse(&stats.payload) {
        out!(r, "PSP counters: rx {} B / {} frames, tx {} B / {} frames, echoes {}, bad frames {}, attach {}, detach {}",
             s.rx_bytes, s.rx_frames, s.tx_bytes, s.tx_frames, s.echo_frames, s.bad_frames, s.attach_count, s.detach_count);
        out!(r, "PSP last codes: rx {} tx {} error 0x{:08X}", s.last_rx_retcode, s.last_tx_retcode, s.last_error as u32);
    }
    out!(r, "PC decoder bad frames: {}", link.decoder_bad_frames());

    let log = link.request(frame::FRAME_CTRL_LOG, 0, &[], Duration::from_secs(2))?;
    if let Some((total, entries)) = frame::parse_ctrl_log(&log.payload) {
        out!(r, "");
        out!(r, "USB control requests the PSP driver saw: {total} (last {} shown)", entries.len());
        out!(r, "  type req  value index len   arg1     arg2     result  meaning");
        for e in &entries {
            out!(r, "  {:02X}   {:02X}   {:04X}  {:04X}  {:04X}  {:08X} {:08X} {:>6}  {}",
                 e.request_type, e.request, e.value, e.index, e.length, e.arg1 as u32, e.arg2 as u32, e.result, e.meaning());
        }
    }
    Ok(())
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    if args.get(1).map(String::as_str) == Some("--install-driver") {
        std::process::exit(helper_main(&args));
    }
    if args.get(1).map(String::as_str) == Some("--check-psp") {
        let mut r = Report { text: String::new() };
        if setup::find_psp_drives().is_empty() {
            println!("No PSP memory stick is mounted.");
        }
        let _ = setup_phase(&mut r, false);
        return;
    }
    if args.get(1).map(String::as_str) == Some("--list-usb") {
        for d in list_devices() {
            println!("{:04X}:{:04X}  driver {:<12} {}", d.vendor_id(), d.product_id(),
                     usb::driver_name(&d).unwrap_or_else(|| "-".into()), d.product_string().unwrap_or(""));
        }
        // Devices without a working driver are missing above; show the PSP-Connect one if present.
        if let Some(c) = driver::find_connected(PSP_VID, &[PID_PLAIN, PID_WCID]) {
            println!("PSP-Connect device {:04X}:{:04X} as Windows sees it: {} (service {}, problem code {})",
                     PSP_VID, c.pid, c.instance_id, c.service.as_deref().unwrap_or("none"), c.problem);
        }
        return;
    }

    let mut r = Report { text: String::new() };
    out!(r, "==================== {} ====================", driver::local_time());
    out!(r, "PSP-Connect USB test {} (protocol v{})", env!("CARGO_PKG_VERSION"), frame::PROTO_VERSION);
    out!(r, "Windows admin: {}", if driver::is_admin() { "yes" } else { "no" });
    out!(r, "");

    let result = run(&mut r);
    out!(r, "");
    match result {
        Ok(()) => out!(r, "RESULT: PASS - the USB link works."),
        Err(e) => out!(r, "RESULT: FAIL - {e:#}"),
    }
    if let Some(p) = r.save() {
        println!("Report saved to {}", p.display());
    }
    wait_for_enter();
}
