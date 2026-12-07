//! Setup checks done while the PSP is in "USB Connection" (memory stick) mode:
//! install the test app, and find ARK-4 plugins that would block the USB port.
//! Nothing is changed without asking.

use std::path::{Path, PathBuf};

pub const TEST_APP_DIR: &str = "PSP/GAME/PSPConnectUSBTest";

#[cfg(psp_files)]
const EBOOT: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/EBOOT.PBP"));
#[cfg(psp_files)]
const USBLINK: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/usblink.prx"));
#[cfg(not(psp_files))]
const EBOOT: &[u8] = &[];
#[cfg(not(psp_files))]
const USBLINK: &[u8] = &[];

/// Write a file and make sure it reached the memory stick before the user unplugs or leaves USB mode.
fn write_synced(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    use std::io::Write;
    let mut f = std::fs::File::create(path)?;
    f.write_all(bytes)?;
    f.sync_all()
}

pub fn psp_files_embedded() -> bool {
    !EBOOT.is_empty() && !USBLINK.is_empty()
}

/// A memory stick (or PSP Go internal storage) mounted on this PC.
#[derive(Debug, Clone)]
pub struct PspDrive {
    pub root: PathBuf,
    pub ark4: bool,
}

pub fn find_psp_drives() -> Vec<PspDrive> {
    let mut drives = Vec::new();
    if cfg!(windows) {
        for letter in b'D'..=b'Z' {
            let root = PathBuf::from(format!("{}:\\", letter as char));
            if root.join("PSP").is_dir() {
                let ark4 = root.join("PSP").join("SAVEDATA").join("ARK_01234").is_dir();
                drives.push(PspDrive { root, ark4 });
            }
        }
    }
    drives
}

#[derive(Debug, PartialEq, Eq)]
pub enum AppStatus {
    Missing,
    Outdated,
    UpToDate,
}

pub fn test_app_status(drive: &PspDrive) -> AppStatus {
    let dir = drive.root.join(TEST_APP_DIR);
    let eboot = std::fs::read(dir.join("EBOOT.PBP"));
    let prx = std::fs::read(dir.join("usblink.prx"));
    match (eboot, prx) {
        (Ok(e), Ok(p)) if e == EBOOT && p == USBLINK => AppStatus::UpToDate,
        (Err(_), Err(_)) => AppStatus::Missing,
        _ => AppStatus::Outdated,
    }
}

pub fn install_test_app(drive: &PspDrive) -> std::io::Result<()> {
    let dir = drive.root.join(TEST_APP_DIR);
    std::fs::create_dir_all(&dir)?;
    write_synced(&dir.join("EBOOT.PBP"), EBOOT)?;
    write_synced(&dir.join("usblink.prx"), USBLINK)?;
    Ok(())
}

/// One plugin line from an ARK-4 PLUGINS.TXT: `runlevel, path, switch`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PluginLine {
    pub line_index: usize,
    pub runlevel: String,
    pub path: String,
    pub enabled: bool,
}

fn switch_is_on(s: &str) -> bool {
    matches!(s.trim().to_ascii_lowercase().as_str(), "on" | "1" | "true" | "enabled")
}

pub fn parse_plugins_txt(text: &str) -> Vec<PluginLine> {
    let mut lines = Vec::new();
    for (i, raw) in text.split('\n').enumerate() {
        let line = raw.trim_end_matches('\r');
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') || trimmed.starts_with(';') {
            continue;
        }
        let parts: Vec<&str> = line.splitn(3, ',').collect();
        if parts.len() != 3 {
            continue;
        }
        lines.push(PluginLine {
            line_index: i,
            runlevel: parts[0].trim().to_string(),
            path: parts[1].trim().to_string(),
            enabled: switch_is_on(parts[2]),
        });
    }
    lines
}

/// Rewrite one line's switch to on/off, keeping everything else (spacing, line endings) as is.
pub fn set_plugin_enabled(text: &str, line_index: usize, enabled: bool) -> String {
    let mut out = Vec::new();
    for (i, raw) in text.split('\n').enumerate() {
        if i != line_index {
            out.push(raw.to_string());
            continue;
        }
        let (body, cr) = match raw.strip_suffix('\r') {
            Some(b) => (b, "\r"),
            None => (raw, ""),
        };
        let parts: Vec<&str> = body.splitn(3, ',').collect();
        if parts.len() != 3 {
            out.push(raw.to_string());
            continue;
        }
        let lead: String = parts[2].chars().take_while(|c| c.is_whitespace()).collect();
        let word = if enabled { "on" } else { "off" };
        out.push(format!("{},{},{}{}{}", parts[0], parts[1], lead, word, cr));
    }
    out.join("\n")
}

/// Plugins that also run inside PSP games and homebrew (everything except VSH/POPS-only lines).
fn runs_in_games(runlevel: &str) -> bool {
    !matches!(runlevel.to_ascii_lowercase().as_str(), "vsh" | "pops")
}

/// Resolve a PLUGINS.TXT path ("ms0:/SEPLUGINS/x.prx", or relative to the file's folder) on this drive.
pub fn resolve_plugin_path(drive: &PspDrive, plugins_txt_dir: &Path, path: &str) -> PathBuf {
    let lower = path.to_ascii_lowercase();
    for prefix in ["ms0:/", "ef0:/"] {
        if lower.starts_with(prefix) {
            return drive.root.join(path[prefix.len()..].replace('/', "\\"));
        }
    }
    plugins_txt_dir.join(path.replace('/', "\\"))
}

/// True if the module registers its own USB device driver (imports sceUsbBus_driver)
/// and is not PSP-Connect's own module.
pub fn prx_uses_usb_port(bytes: &[u8]) -> bool {
    let has = |needle: &[u8]| bytes.windows(needle.len()).any(|w| w == needle);
    has(b"sceUsbBus_driver") && !has(b"PSPConnectUSBLink")
}

/// An enabled plugin that would take the USB port.
#[derive(Debug, Clone)]
pub struct UsbConflict {
    pub plugins_txt: PathBuf,
    pub line: PluginLine,
}

pub fn plugins_txt_files(drive: &PspDrive) -> Vec<PathBuf> {
    [drive.root.join("SEPLUGINS").join("PLUGINS.TXT"),
     drive.root.join("PSP").join("SAVEDATA").join("ARK_01234").join("PLUGINS.TXT")]
        .into_iter()
        .filter(|p| p.is_file())
        .collect()
}

pub fn find_usb_conflicts(drive: &PspDrive) -> Vec<UsbConflict> {
    let mut conflicts = Vec::new();
    for txt in plugins_txt_files(drive) {
        let Ok(text) = std::fs::read_to_string(&txt) else { continue };
        let dir = txt.parent().unwrap_or(&drive.root).to_path_buf();
        for line in parse_plugins_txt(&text) {
            if !line.enabled || !runs_in_games(&line.runlevel) {
                continue;
            }
            let prx = resolve_plugin_path(drive, &dir, &line.path);
            if let Ok(bytes) = std::fs::read(&prx) {
                if prx_uses_usb_port(&bytes) {
                    conflicts.push(UsbConflict { plugins_txt: txt.clone(), line });
                }
            }
        }
    }
    conflicts
}

/// Turn a conflicting plugin off, keeping a backup of PLUGINS.TXT the first time.
pub fn disable_plugin(conflict: &UsbConflict) -> std::io::Result<PathBuf> {
    let text = std::fs::read_to_string(&conflict.plugins_txt)?;
    let backup = conflict.plugins_txt.with_extension("TXT.pspconnect-backup");
    if !backup.exists() {
        write_synced(&backup, text.as_bytes())?;
    }
    write_synced(&conflict.plugins_txt, set_plugin_enabled(&text, conflict.line.line_index, false).as_bytes())?;
    Ok(backup)
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = "umd, ms0:/SEPLUGINS/psp-projector.prx, on\r\nhomebrew, ms0:/SEPLUGINS/psp-projector.prx, on\r\n# comment\r\nvsh, ms0:/seplugins/cxmb.prx, 1\r\n";

    #[test]
    fn parses_ark4_plugins_txt() {
        let lines = parse_plugins_txt(SAMPLE);
        assert_eq!(lines.len(), 3);
        assert_eq!(lines[0].runlevel, "umd");
        assert_eq!(lines[0].path, "ms0:/SEPLUGINS/psp-projector.prx");
        assert!(lines[0].enabled);
        assert_eq!(lines[1].line_index, 1);
        assert_eq!(lines[2].runlevel, "vsh");
        assert!(lines[2].enabled);
        assert!(!runs_in_games("vsh"));
        assert!(runs_in_games("homebrew"));
        assert!(runs_in_games("ULUS10579"));
    }

    #[test]
    fn disables_only_one_line_and_keeps_formatting() {
        let edited = set_plugin_enabled(SAMPLE, 1, false);
        assert_eq!(
            edited,
            "umd, ms0:/SEPLUGINS/psp-projector.prx, on\r\nhomebrew, ms0:/SEPLUGINS/psp-projector.prx, off\r\n# comment\r\nvsh, ms0:/seplugins/cxmb.prx, 1\r\n"
        );
        let lines = parse_plugins_txt(&edited);
        assert!(lines[0].enabled);
        assert!(!lines[1].enabled);
    }

    #[test]
    fn detects_usb_plugins() {
        assert!(prx_uses_usb_port(b"....sceUsbBus_driver....PSPProjectorDriver"));
        assert!(!prx_uses_usb_port(b"....sceUsbBus_driver....PSPConnectUSBLink"));
        assert!(!prx_uses_usb_port(b"....sceDisplay_driver...."));
    }

    #[test]
    fn resolves_paths() {
        let d = PspDrive { root: PathBuf::from("D:\\"), ark4: true };
        let p = resolve_plugin_path(&d, Path::new("D:\\PSP\\SAVEDATA\\ARK_01234"), "ms0:/SEPLUGINS/a.prx");
        assert_eq!(p, PathBuf::from("D:\\").join("SEPLUGINS\\a.prx"));
        let p = resolve_plugin_path(&d, Path::new("D:\\PSP\\SAVEDATA\\ARK_01234"), "leda.prx");
        assert_eq!(p, Path::new("D:\\PSP\\SAVEDATA\\ARK_01234").join("leda.prx"));
    }
}
