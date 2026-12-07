//! Installing Windows' built-in WinUSB driver for the PSP's USB device.
//!
//! WinUSB ships with Windows (C:\Windows\INF\winusb.inf), so nothing is
//! downloaded: we ask Windows to use that driver for the device with our
//! vendor/product ID, the same as choosing "Universal Serial Bus devices >
//! WinUsb Device" by hand in Device Manager. This needs administrator rights,
//! so the tool relaunches itself elevated (one UAC prompt) after asking.

#[cfg(windows)]
pub use imp::*;

#[cfg(not(windows))]
pub fn install_winusb(_vid: u16, _pid: u16) -> anyhow::Result<String> {
    anyhow::bail!("driver installation is only needed on Windows")
}

#[cfg(not(windows))]
pub fn is_admin() -> bool {
    true
}

#[cfg(not(windows))]
pub fn run_elevated(_args: &str) -> anyhow::Result<u32> {
    anyhow::bail!("elevation is only needed on Windows")
}

#[cfg(not(windows))]
pub fn find_connected(_vid: u16, _pids: &[u16]) -> Option<Connected> {
    None
}

#[cfg(not(windows))]
pub fn local_time() -> String {
    format!("{:?}", std::time::SystemTime::now())
}

/// A connected device as Windows' device list sees it, whether or not a driver is loaded.
/// nusb lists a device only once its driver has started, so a PSP that still needs a driver is
/// visible only here.
#[derive(Debug, Clone)]
pub struct Connected {
    pub pid: u16,
    pub instance_id: String,
    /// Driver service from the registry (e.g. "WINUSB"); None if Windows has no driver for it.
    pub service: Option<String>,
    /// Device Manager problem code (0 = none; 28 = no driver installed).
    pub problem: u32,
}

#[cfg(windows)]
mod imp {
    use std::ffi::OsStr;
    use std::mem::size_of;
    use std::os::windows::ffi::OsStrExt;

    use anyhow::{anyhow, bail, Context, Result};
    use super::Connected;
    use windows::core::{w, PCWSTR};
    use windows::Win32::Devices::DeviceAndDriverInstallation::*;
    use windows::Win32::Foundation::{CloseHandle, WAIT_OBJECT_0};
    use windows::Win32::System::Threading::{GetExitCodeProcess, WaitForSingleObject, INFINITE};
    use windows::Win32::UI::Shell::{IsUserAnAdmin, ShellExecuteExW, SEE_MASK_NOCLOSEPROCESS, SHELLEXECUTEINFOW};
    use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

    fn wide(s: &str) -> Vec<u16> {
        OsStr::new(s).encode_wide().chain(std::iter::once(0)).collect()
    }

    fn from_wide(w: &[u16]) -> String {
        let end = w.iter().position(|&c| c == 0).unwrap_or(w.len());
        String::from_utf16_lossy(&w[..end])
    }

    pub fn is_admin() -> bool {
        unsafe { IsUserAnAdmin().as_bool() }
    }

    /// Relaunch this exe elevated with `args`; returns its exit code.
    pub fn run_elevated(args: &str) -> Result<u32> {
        let exe = std::env::current_exe().context("finding this program's path")?;
        let exe_w = wide(&exe.to_string_lossy());
        let args_w = wide(args);
        let mut info = SHELLEXECUTEINFOW {
            cbSize: size_of::<SHELLEXECUTEINFOW>() as u32,
            fMask: SEE_MASK_NOCLOSEPROCESS,
            lpVerb: w!("runas"),
            lpFile: PCWSTR(exe_w.as_ptr()),
            lpParameters: PCWSTR(args_w.as_ptr()),
            nShow: SW_SHOWNORMAL.0,
            ..Default::default()
        };
        unsafe {
            ShellExecuteExW(&mut info).context("administrator permission was not granted")?;
            if info.hProcess.is_invalid() {
                bail!("could not start the elevated helper");
            }
            if WaitForSingleObject(info.hProcess, INFINITE) != WAIT_OBJECT_0 {
                let _ = CloseHandle(info.hProcess);
                bail!("waiting for the elevated helper failed");
            }
            let mut code = 0u32;
            GetExitCodeProcess(info.hProcess, &mut code).context("reading the helper's exit code")?;
            let _ = CloseHandle(info.hProcess);
            Ok(code)
        }
    }

    struct DevInfoSet(HDEVINFO);
    impl Drop for DevInfoSet {
        fn drop(&mut self) {
            unsafe {
                let _ = SetupDiDestroyDeviceInfoList(self.0);
            }
        }
    }

    fn registry_strings(set: HDEVINFO, dev: &SP_DEVINFO_DATA, prop: SETUP_DI_REGISTRY_PROPERTY) -> Vec<String> {
        let mut buf = vec![0u8; 4096];
        let mut needed = 0u32;
        let ok = unsafe { SetupDiGetDeviceRegistryPropertyW(set, dev, prop, None, Some(&mut buf), Some(&mut needed)) };
        if ok.is_err() {
            return Vec::new();
        }
        let wide: Vec<u16> = buf.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
        wide.split(|&c| c == 0).filter(|s| !s.is_empty()).map(String::from_utf16_lossy).collect()
    }

    /// Present USB devices, including ones Windows has no driver for.
    fn present_usb_devices() -> Result<DevInfoSet> {
        unsafe {
            Ok(DevInfoSet(
                SetupDiGetClassDevsW(None, w!("USB"), None, DIGCF_ALLCLASSES | DIGCF_PRESENT)
                    .context("listing USB devices")?,
            ))
        }
    }

    /// First present device whose hardware ID is exactly USB\VID_xxxx&PID_yyyy (optionally &REV_..),
    /// together with the PID it matched. Interfaces of composite devices (&MI_xx) are skipped.
    fn find_device(set: &DevInfoSet, vid: u16, pids: &[u16]) -> Option<(SP_DEVINFO_DATA, u16)> {
        for index in 0.. {
            let mut dev = SP_DEVINFO_DATA { cbSize: size_of::<SP_DEVINFO_DATA>() as u32, ..Default::default() };
            if unsafe { SetupDiEnumDeviceInfo(set.0, index, &mut dev) }.is_err() {
                return None;
            }
            let ids = registry_strings(set.0, &dev, SPDRP_HARDWAREID);
            for &pid in pids {
                let wanted = format!("USB\\VID_{vid:04X}&PID_{pid:04X}");
                let matches = |id: &String| {
                    let id = id.to_ascii_uppercase();
                    id == wanted || id.starts_with(&format!("{wanted}&REV_"))
                };
                if ids.iter().any(matches) {
                    return Some((dev, pid));
                }
            }
        }
        None
    }

    /// Looks for a connected device with this VID and one of these PIDs in Windows' own device
    /// list, which (unlike nusb's) includes devices that have no driver yet.
    pub fn find_connected(vid: u16, pids: &[u16]) -> Option<Connected> {
        let set = present_usb_devices().ok()?;
        let (dev, pid) = find_device(&set, vid, pids)?;
        let mut id_buf = [0u16; 512];
        let instance_id = unsafe { SetupDiGetDeviceInstanceIdW(set.0, &dev, Some(&mut id_buf), None) }
            .map(|_| from_wide(&id_buf))
            .unwrap_or_default();
        let service = registry_strings(set.0, &dev, SPDRP_SERVICE).into_iter().next();
        let mut status = CM_DEVNODE_STATUS_FLAGS(0);
        let mut problem = CM_PROB(0);
        let cr = unsafe { CM_Get_DevNode_Status(&mut status, &mut problem, dev.DevInst, 0) };
        let problem = if cr == CR_SUCCESS { problem.0 } else { 0 };
        Some(Connected { pid, instance_id, service, problem })
    }

    /// Local date and time for report headers, e.g. "2026-12-07 16:10:44".
    pub fn local_time() -> String {
        let t = unsafe { windows::Win32::System::SystemInformation::GetLocalTime() };
        format!("{:04}-{:02}-{:02} {:02}:{:02}:{:02}", t.wYear, t.wMonth, t.wDay, t.wHour, t.wMinute, t.wSecond)
    }

    /// Setup class of winusb.inf's "WinUsb Device": "Universal Serial Bus devices".
    const USB_DEVICE_CLASS: windows::core::GUID = windows::core::GUID::from_u128(0x88bae032_5a81_49f0_bc3d_a4ff138216d6);
    const USB_DEVICE_CLASS_TEXT: &str = "{88BAE032-5A81-49F0-BC3D-A4FF138216D6}";

    /// Bind winusb.inf's "WinUsb Device" driver to the present device with this VID/PID.
    /// Returns a short description of what was installed. Must run as administrator.
    ///
    /// Same steps as PSP-Projector's proven installer: a device Windows found no driver for has
    /// no setup class, and installing a driver of another class onto it fails with
    /// ERROR_KEY_DOES_NOT_EXIST (0xE0000204), so the class is set to winusb.inf's first.
    pub fn install_winusb(vid: u16, pid: u16) -> Result<String> {
        unsafe {
            // If Windows is still busy with a device it just saw, let it finish first.
            CMP_WaitNoPendingInstallEvents(30_000);

            let instance_id = {
                let present = present_usb_devices()?;
                let Some((dev, _)) = find_device(&present, vid, &[pid]) else {
                    bail!("the PSP (USB\\VID_{vid:04X}&PID_{pid:04X}) is not connected");
                };
                let mut id_buf = [0u16; 512];
                SetupDiGetDeviceInstanceIdW(present.0, &dev, Some(&mut id_buf), None)
                    .context("reading the device instance ID")?;
                from_wide(&id_buf)
            };

            let set = DevInfoSet(SetupDiCreateDeviceInfoList(None, None).context("creating a device list")?);
            let mut dev = SP_DEVINFO_DATA { cbSize: size_of::<SP_DEVINFO_DATA>() as u32, ..Default::default() };
            let id_w = wide(&instance_id);
            SetupDiOpenDeviceInfoW(set.0, PCWSTR(id_w.as_ptr()), None, 0, Some(&mut dev))
                .with_context(|| format!("opening {instance_id}"))?;

            if dev.ClassGuid != USB_DEVICE_CLASS {
                let class_bytes: Vec<u8> = wide(USB_DEVICE_CLASS_TEXT).iter().flat_map(|c| c.to_le_bytes()).collect();
                SetupDiSetDeviceRegistryPropertyW(set.0, &mut dev, SPDRP_CLASSGUID, Some(&class_bytes))
                    .context("setting the device class to \"Universal Serial Bus devices\"")?;
            }

            // Look only at Windows' own winusb.inf, including models hidden from the normal picker.
            let system_root = std::env::var("SystemRoot").unwrap_or_else(|_| "C:\\Windows".to_string());
            let inf_path = format!("{system_root}\\INF\\winusb.inf");
            let inf_w = wide(&inf_path);
            if inf_w.len() > 260 {
                bail!("Windows directory path is too long");
            }
            let mut params =
                SP_DEVINSTALL_PARAMS_W { cbSize: size_of::<SP_DEVINSTALL_PARAMS_W>() as u32, ..Default::default() };
            SetupDiGetDeviceInstallParamsW(set.0, Some(&dev), &mut params).context("reading install parameters")?;
            params.Flags = SETUP_DI_DEVICE_INSTALL_FLAGS(params.Flags.0 | DI_ENUMSINGLEINF.0);
            params.FlagsEx =
                SETUP_DI_DEVICE_INSTALL_FLAGS_EX(params.FlagsEx.0 | DI_FLAGSEX_ALLOWEXCLUDEDDRVS.0);
            params.DriverPath = [0u16; 260];
            params.DriverPath[..inf_w.len()].copy_from_slice(&inf_w);
            SetupDiSetDeviceInstallParamsW(set.0, Some(&dev), &params).context("setting install parameters")?;

            SetupDiBuildDriverInfoList(set.0, Some(&mut dev), SPDIT_CLASSDRIVER)
                .context("reading drivers from winusb.inf")?;

            let mut chosen: Option<SP_DRVINFO_DATA_V2_W> = None;
            let mut seen = Vec::new();
            for index in 0.. {
                let mut drv = SP_DRVINFO_DATA_V2_W {
                    cbSize: size_of::<SP_DRVINFO_DATA_V2_W>() as u32,
                    ..Default::default()
                };
                if SetupDiEnumDriverInfoW(set.0, Some(&dev), SPDIT_CLASSDRIVER, index, &mut drv).is_err() {
                    break;
                }
                let desc = from_wide(&drv.Description);
                seen.push(desc.clone());
                if desc.to_ascii_lowercase().contains("winusb") {
                    chosen = Some(drv);
                    break;
                }
            }
            let mut drv = chosen.ok_or_else(|| {
                anyhow!("winusb.inf offered no WinUSB driver (found: {})", if seen.is_empty() { "nothing".into() } else { seen.join(", ") })
            })?;
            let desc = from_wide(&drv.Description);

            SetupDiSetSelectedDriverW(set.0, Some(&mut dev), Some(&mut drv)).context("selecting the WinUSB driver")?;
            let mut reboot = windows::core::BOOL(0);
            DiInstallDevice(None, set.0, &dev, Some(&drv), DIINSTALLDEVICE_FLAGS(0), Some(&mut reboot))
                .context("installing the WinUSB driver")?;

            let service = registry_strings(set.0, &dev, SPDRP_SERVICE).into_iter().next().unwrap_or_default();
            if !service.eq_ignore_ascii_case("winusb") {
                bail!("Windows reports driver service \"{service}\" instead of WinUSB after the install");
            }
            Ok(format!("installed \"{desc}\" from {inf_path} for {instance_id}{}",
                       if reboot.as_bool() { " (Windows asks for a restart)" } else { "" }))
        }
    }
}
