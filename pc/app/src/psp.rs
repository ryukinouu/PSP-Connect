//! Finding the PSP's USB device, making it usable (WinUSB on Windows, the udev rule on Linux),
//! and the HELLO handshake.

use std::time::Duration;

use anyhow::{anyhow, bail, Result};
use nusb::{DeviceInfo, MaybeFuture};
use pspconnect_link::frame::{self, HelloReply};

use crate::console::ask_yes_no;
use crate::driver;
use crate::system::Os;
use crate::usb::{self, UsbLink, PID_PLAIN, PID_SHARED, PID_WCID, PSP_VID};

/// How long a connected device may stay without a driver before we offer to install one.
/// Windows needs a few seconds to load WinUSB by itself in WCID mode.
pub const DRIVER_GRACE: Duration = Duration::from_secs(10);

/// How the PSP-Connect USB device was found.
pub enum Seen {
    /// Listed by nusb, so a driver is loaded (maybe not WinUSB).
    Listed(DeviceInfo),
    /// Connected, but no driver has started for it, so nusb cannot see it.
    NoDriver(driver::Connected),
}

pub fn list_devices() -> Vec<DeviceInfo> {
    nusb::list_devices().wait().map(|it| it.collect()).unwrap_or_default()
}

/// The PSP-Connect device, if connected: listed with a driver, or connected without one.
pub fn find() -> Option<Seen> {
    let devices = list_devices();
    if let Some(d) = usb::find_psp(&devices) {
        return Some(Seen::Listed(d.clone()));
    }
    driver::find_connected(PSP_VID, &[PID_PLAIN, PID_WCID]).map(Seen::NoDriver)
}

pub fn mode_name(pid: u16) -> &'static str {
    match pid {
        PID_WCID => "auto-driver",
        PID_SHARED => "shared with PSP-Projector",
        _ => "normal",
    }
}

/// WinUSB for the device with product `pid`: for the device shared with PSP-Projector, for both
/// of its interfaces. Must run as administrator.
fn install_for(pid: u16) -> Result<String> {
    if pid == PID_SHARED {
        driver::install_winusb_shared(PSP_VID, pid)
    } else {
        driver::install_winusb(PSP_VID, pid)
    }
}

/// Elevated helper mode: `--install-driver <pid hex> <result file>`.
pub fn helper_main(args: &[String]) -> i32 {
    let pid = args.get(2).and_then(|s| u16::from_str_radix(s, 16).ok()).unwrap_or(PID_PLAIN);
    let result_path = args.get(3).cloned();
    let (code, msg) = match install_for(pid) {
        Ok(desc) => (0, format!("OK: {desc}")),
        Err(e) => (1, format!("FAILED: {e:#}")),
    };
    println!("{msg}");
    if let Some(p) = result_path {
        let _ = std::fs::write(p, &msg);
    }
    code
}

/// Offers to install WinUSB for the device (one administrator prompt), then waits
/// for it to come back with the driver. `log` receives the lines worth keeping.
/// On Linux it offers the udev rule instead.
pub fn install_driver(log: &mut dyn FnMut(String), pid: u16, current: &str) -> Result<DeviceInfo> {
    if cfg!(target_os = "linux") {
        log(format!("This user may not open the PSP's USB device yet ({current})."));
        println!();
        println!("PSP-Connect can add the udev rule that allows it ({}).", usb::UDEV_RULES_PATH);
        println!("Nothing is downloaded. The system will ask for the administrator's password once.");
        if !ask_yes_no("Add the rule now?") {
            bail!("USB access not set up (you chose not to)");
        }
    } else {
        log(format!("WinUSB is not set up for the PSP yet (current driver: {current})."));
        println!();
        println!("PSP-Connect can set this up for you using WinUSB, the USB driver built into Windows.");
        println!("Nothing is downloaded. Windows will ask for administrator permission once.");
        if !ask_yes_no("Install the PSP USB driver now?") {
            bail!("driver not installed (you chose not to)");
        }
    }
    match setup_usb(pid) {
        Ok(msg) => log(format!("Driver install: {msg}")),
        Err(e) => {
            log(format!("Driver install failed: {e:#}"));
            log(format!("Manual fallback: {MANUAL_DRIVER_SETUP}"));
            bail!("no USB driver");
        }
    }
    wait_for_winusb()
}

/// How to set the driver up by hand (on Linux: the rule).
pub const MANUAL_DRIVER_SETUP: &str = crate::system::usb_setup_words(Os::current()).by_hand;

/// Makes the PSP's USB device (product `pid`) usable by this program: WinUSB on Windows, the
/// udev rule on Linux. Either asks for the administrator once. Returns the setup's report.
pub fn setup_usb(pid: u16) -> Result<String> {
    #[cfg(target_os = "linux")]
    {
        let _ = pid;
        crate::unix::install_udev_rules()
    }
    #[cfg(not(target_os = "linux"))]
    {
        setup_winusb(pid)
    }
}

/// Sets up WinUSB for the PSP's USB device (product `pid`): Windows asks for administrator
/// permission once, unless this program already has it. Returns the setup's report.
pub fn setup_winusb(pid: u16) -> Result<String> {
    if driver::is_admin() {
        install_for(pid).map(|d| format!("OK: {d}"))
    } else {
        let result_file = std::env::temp_dir().join(format!("pspconnect-driver-{}.txt", std::process::id()));
        let args = format!("--install-driver {:04x} \"{}\"", pid, result_file.display());
        let code = driver::run_elevated(&args)?;
        let msg = std::fs::read_to_string(&result_file).unwrap_or_else(|_| format!("helper exit code {code}"));
        let _ = std::fs::remove_file(&result_file);
        if code == 0 {
            Ok(msg)
        } else {
            Err(anyhow!(msg))
        }
    }
}

/// After the driver setup: the device restarts with the new driver (on Linux: the system
/// lets this user open it). Waits up to 10 s for it.
pub fn wait_for_winusb() -> Result<DeviceInfo> {
    for _ in 0..40 {
        std::thread::sleep(Duration::from_millis(250));
        let devices = list_devices();
        if let Some(d) = usb::find_psp(&devices) {
            if usb::has_winusb(d) {
                return Ok(d.clone());
            }
        }
    }
    if cfg!(target_os = "linux") {
        bail!("the rule was installed but the PSP still cannot be opened; unplug and replug the cable, then try again")
    }
    bail!("the driver was installed but the PSP did not come back with it; unplug and replug the cable, then try again")
}

/// HELLO: checks the PSP speaks this protocol version. Resets the PSP's channels.
pub fn hello(link: &mut UsbLink) -> Result<HelloReply> {
    let mut req = Vec::new();
    req.extend_from_slice(&frame::MAGIC.to_le_bytes());
    req.extend_from_slice(&frame::PROTO_VERSION.to_le_bytes());
    let reply = link.request(frame::FRAME_HELLO, 0, &req, Duration::from_secs(3))?;
    let Some(h) = HelloReply::parse(&reply.payload) else { bail!("malformed HELLO reply") };
    if h.magic != frame::MAGIC {
        bail!("HELLO reply has the wrong magic ({:08X})", h.magic);
    }
    if h.proto_version < frame::PROTO_VERSION {
        bail!("the PSP's usblink.prx is too old (protocol v{}, need v{}): put the PSP in USB Connection mode \
               and run this program again so it can update the PSP's files", h.proto_version, frame::PROTO_VERSION);
    }
    Ok(h)
}

pub fn speed_name(speed: u8) -> &'static str {
    match speed {
        1 => "full speed",
        2 => "high speed",
        _ => "unknown speed",
    }
}
