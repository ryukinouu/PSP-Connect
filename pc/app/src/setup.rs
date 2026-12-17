//! Setup done while the PSP is in "USB Connection" (memory stick) mode: install
//! the test app or PSP-Connect's files, turn PSP-Connect's game plugin on, and find
//! ARK-4 plugins that would block the USB port. Nothing is changed without asking.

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
    f.sync_all()?;
    // Linux and macOS keep the folder's list of files back too.
    #[cfg(unix)]
    if let Some(dir) = path.parent() {
        crate::unix::sync_dir(dir);
    }
    Ok(())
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

/// Where a memory stick may be mounted: Windows' drive letters, the removable drives Linux has
/// mounted under /media, /run/media or /mnt, the volumes on or plugged into a Mac.
fn volumes() -> Vec<PathBuf> {
    #[cfg(windows)]
    {
        (b'D'..=b'Z').map(|letter| PathBuf::from(format!("{}:\\", letter as char))).collect()
    }
    #[cfg(unix)]
    {
        crate::unix::volumes()
    }
}

/// The memory sticks among `volumes`: those with a PSP folder.
fn psp_drives_among(volumes: Vec<PathBuf>) -> Vec<PspDrive> {
    let mut drives = Vec::new();
    for root in volumes {
        if root.join("PSP").is_dir() {
            let ark4 = root.join("PSP").join("SAVEDATA").join("ARK_01234").is_dir();
            drives.push(PspDrive { root, ark4 });
        }
    }
    drives
}

pub fn find_psp_drives() -> Vec<PspDrive> {
    psp_drives_among(volumes())
}

/// A path as PLUGINS.TXT and the list of PSP-Connect's files write it (`SEPLUGINS/x.prx`, with
/// `/` or `\`), under `base` the way this system writes paths.
fn join_psp_path(base: &Path, rel: &str) -> PathBuf {
    rel.split(['/', '\\']).filter(|part| !part.is_empty()).fold(base.to_path_buf(), |path, part| path.join(part))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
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
            return join_psp_path(&drive.root, &path[prefix.len()..]);
        }
    }
    join_psp_path(plugins_txt_dir, path)
}

/// True if the module registers its own USB device driver (imports sceUsbBus_driver)
/// and is not PSP-Connect's own module.
pub fn prx_uses_usb_port(bytes: &[u8]) -> bool {
    let has = |needle: &[u8]| bytes.windows(needle.len()).any(|w| w == needle);
    has(b"sceUsbBus_driver") && !has(b"PSPConnectUSBLink")
}

/// True for PSP-Projector's plugin: PSP-Connect shares the USB port with it (usblink adds its
/// interface next to PSP-Projector's), so it can stay on.
pub fn prx_shares_usb_port(bytes: &[u8]) -> bool {
    bytes.windows(18).any(|w| w == b"PSPProjectorDriver")
}

/// A USB plugin that cannot run next to PSP-Connect.
fn prx_takes_usb_port(bytes: &[u8]) -> bool {
    prx_uses_usb_port(bytes) && !prx_shares_usb_port(bytes)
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
                if prx_takes_usb_port(&bytes) {
                    conflicts.push(UsbConflict { plugins_txt: txt.clone(), line });
                }
            }
        }
    }
    conflicts
}

/// Keep a copy of PLUGINS.TXT as it was before PSP-Connect first changed it.
fn backup_plugins_txt(plugins_txt: &Path, text: &str) -> std::io::Result<PathBuf> {
    let backup = backup_path(plugins_txt);
    if !backup.exists() {
        write_synced(&backup, text.as_bytes())?;
    }
    Ok(backup)
}

/// Turn a conflicting plugin off, keeping a backup of PLUGINS.TXT the first time.
pub fn disable_plugin(conflict: &UsbConflict) -> std::io::Result<PathBuf> {
    let text = std::fs::read_to_string(&conflict.plugins_txt)?;
    let backup = backup_plugins_txt(&conflict.plugins_txt, &text)?;
    write_synced(&conflict.plugins_txt, set_plugin_enabled(&text, conflict.line.line_index, false).as_bytes())?;
    Ok(backup)
}

// ---- PSP-Connect's own files -------------------------------------------------------

// MEMSTICK_FILES: aemu's modules (kd/), usblink.prx (kd/) and the game plugin (SEPLUGINS/atpro.prx).
include!(concat!(env!("OUT_DIR"), "/memstick_files.rs"));

/// The game plugin as PLUGINS.TXT names it. It loads usblink.prx and aemu's modules from ms0:/kd/.
pub const PLUGIN_PATH: &str = "ms0:/SEPLUGINS/atpro.prx";
/// UMD and ISO games only: homebrew (such as the USB test app) keeps the USB port to itself.
pub const PLUGIN_RUNLEVEL: &str = "umd";

pub fn memstick_files_embedded() -> bool {
    !MEMSTICK_FILES.is_empty()
}

fn memstick_path(drive: &PspDrive, rel: &str) -> PathBuf {
    join_psp_path(&drive.root, rel)
}

/// Whether PSP-Connect's files on the memory stick match the ones built into this program.
pub fn memstick_files_status(drive: &PspDrive) -> AppStatus {
    let mut missing = 0;
    let mut differ = 0;
    for (rel, bytes) in MEMSTICK_FILES {
        match std::fs::read(memstick_path(drive, rel)) {
            Ok(b) if b == *bytes => {}
            Ok(_) => differ += 1,
            Err(_) => missing += 1,
        }
    }
    if missing == MEMSTICK_FILES.len() {
        AppStatus::Missing
    } else if missing + differ == 0 {
        AppStatus::UpToDate
    } else {
        AppStatus::Outdated
    }
}

/// Files that exist and differ: another aemu install, or an older PSP-Connect.
pub fn memstick_files_replaced(drive: &PspDrive) -> Vec<&'static str> {
    MEMSTICK_FILES
        .iter()
        .filter(|(rel, bytes)| matches!(std::fs::read(memstick_path(drive, rel)), Ok(b) if b != *bytes))
        .map(|(rel, _)| *rel)
        .collect()
}

pub fn install_memstick_files(drive: &PspDrive) -> std::io::Result<()> {
    for (rel, bytes) in MEMSTICK_FILES {
        let path = memstick_path(drive, rel);
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        write_synced(&path, bytes)?;
    }
    Ok(())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PluginState {
    /// A line runs the plugin in UMD/ISO games.
    Enabled,
    /// Listed, but switched off or not for UMD/ISO games.
    Off,
    Missing,
}

fn same_plugin(drive: &PspDrive, dir: &Path, path: &str) -> bool {
    let ours = resolve_plugin_path(drive, dir, PLUGIN_PATH);
    resolve_plugin_path(drive, dir, path).to_string_lossy().eq_ignore_ascii_case(&ours.to_string_lossy())
}

fn runs_in_umd_games(runlevel: &str) -> bool {
    matches!(runlevel.to_ascii_lowercase().as_str(), "umd" | "game" | "always")
}

pub fn plugin_state(drive: &PspDrive) -> PluginState {
    let mut state = PluginState::Missing;
    for txt in plugins_txt_files(drive) {
        let Ok(text) = std::fs::read_to_string(&txt) else { continue };
        let dir = txt.parent().unwrap_or(&drive.root).to_path_buf();
        for line in parse_plugins_txt(&text) {
            if same_plugin(drive, &dir, &line.path) {
                if line.enabled && runs_in_umd_games(&line.runlevel) {
                    return PluginState::Enabled;
                }
                state = PluginState::Off;
            }
        }
    }
    state
}

/// The PLUGINS.TXT text with PSP-Connect's plugin on for UMD/ISO games: an existing
/// `umd` line for it is switched on, otherwise a line is added.
pub fn with_plugin_enabled(text: &str, is_ours: impl Fn(&str) -> bool) -> String {
    for line in parse_plugins_txt(text) {
        if is_ours(&line.path) && line.runlevel.eq_ignore_ascii_case(PLUGIN_RUNLEVEL) {
            return set_plugin_enabled(text, line.line_index, true);
        }
    }
    let eol = if text.contains("\r\n") { "\r\n" } else { "\n" };
    let mut out = text.to_string();
    if !out.is_empty() && !out.ends_with('\n') {
        out.push_str(eol);
    }
    out.push_str(&format!("{PLUGIN_RUNLEVEL}, {PLUGIN_PATH}, on{eol}"));
    out
}

/// Turn PSP-Connect's plugin on in ARK-4's PLUGINS.TXT (made if there is none),
/// keeping a backup of the file the first time. Returns the file changed.
pub fn enable_plugin(drive: &PspDrive) -> std::io::Result<PathBuf> {
    let txt = plugins_txt_files(drive)
        .into_iter()
        .next()
        .unwrap_or_else(|| drive.root.join("SEPLUGINS").join("PLUGINS.TXT"));
    let text = std::fs::read_to_string(&txt).unwrap_or_default();
    if txt.exists() {
        backup_plugins_txt(&txt, &text)?;
    } else if let Some(dir) = txt.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let dir = txt.parent().unwrap_or(&drive.root).to_path_buf();
    let new = with_plugin_enabled(&text, |p| same_plugin(drive, &dir, p));
    write_synced(&txt, new.as_bytes())?;
    Ok(txt)
}

/// The file name of a plugin path ("ms0:/SEPLUGINS/psp-projector.prx" -> "psp-projector.prx").
pub fn plugin_file_name(path: &str) -> String {
    path.rsplit(['/', '\\', ':']).next().unwrap_or(path).to_string()
}

fn backup_path(plugins_txt: &Path) -> PathBuf {
    plugins_txt.with_extension("TXT.pspconnect-backup")
}

/// PLUGINS.TXT text with PSP-Connect's plugin turned off, and the plugins that `was_on` (the
/// backup kept before PSP-Connect's first change) had on and that `uses_usb` turned back on.
/// Also returns the file names of the plugins turned back on.
pub fn handed_back(text: &str, was_on: &str, is_ours: impl Fn(&str) -> bool, uses_usb: impl Fn(&str) -> bool) -> (String, Vec<String>) {
    let mut out = text.to_string();
    for line in parse_plugins_txt(text) {
        if is_ours(&line.path) && line.enabled {
            out = set_plugin_enabled(&out, line.line_index, false);
        }
    }
    turned_back_on(&out, was_on, |p| !is_ours(p) && uses_usb(p))
}

/// PLUGINS.TXT text with the plugins that `was_on` (the backup) had on, and that `wanted`
/// accepts, turned back on. Also returns their file names.
pub fn turned_back_on(text: &str, was_on: &str, wanted: impl Fn(&str) -> bool) -> (String, Vec<String>) {
    let before: Vec<(String, String)> = parse_plugins_txt(was_on)
        .into_iter()
        .filter(|l| l.enabled)
        .map(|l| (l.runlevel.to_ascii_lowercase(), l.path.to_ascii_lowercase()))
        .collect();
    let mut out = text.to_string();
    let mut restored = Vec::new();
    for line in parse_plugins_txt(text) {
        if !line.enabled
            && runs_in_games(&line.runlevel)
            && before.contains(&(line.runlevel.to_ascii_lowercase(), line.path.to_ascii_lowercase()))
            && wanted(&line.path)
        {
            out = set_plugin_enabled(&out, line.line_index, true);
            let name = plugin_file_name(&line.path);
            if !restored.contains(&name) {
                restored.push(name);
            }
        }
    }
    (out, restored)
}

fn hand_back_plan(drive: &PspDrive, txt: &Path) -> Option<(String, String, Vec<String>)> {
    let text = std::fs::read_to_string(txt).ok()?;
    let was_on = std::fs::read_to_string(backup_path(txt)).unwrap_or_default();
    let dir = txt.parent().unwrap_or(&drive.root).to_path_buf();
    let uses_usb = |p: &str| std::fs::read(resolve_plugin_path(drive, &dir, p)).map(|b| prx_uses_usb_port(&b)).unwrap_or(false);
    let (new, restored) = handed_back(&text, &was_on, |p| same_plugin(drive, &dir, p), uses_usb);
    Some((text, new, restored))
}

/// Plugins that share the USB port (PSP-Projector) and that an earlier PSP-Connect turned off:
/// (file, its text, the text with them back on, their names).
fn rejoin_plans(drive: &PspDrive) -> Vec<(PathBuf, String, String, Vec<String>)> {
    let mut plans = Vec::new();
    for txt in plugins_txt_files(drive) {
        let Ok(text) = std::fs::read_to_string(&txt) else { continue };
        let Ok(was_on) = std::fs::read_to_string(backup_path(&txt)) else { continue };
        let dir = txt.parent().unwrap_or(&drive.root).to_path_buf();
        let shares = |p: &str| std::fs::read(resolve_plugin_path(drive, &dir, p)).map(|b| prx_shares_usb_port(&b)).unwrap_or(false);
        let (new, names) = turned_back_on(&text, &was_on, shares);
        if !names.is_empty() {
            plans.push((txt, text, new, names));
        }
    }
    plans
}

/// PSP-Projector and the like (file names), if an earlier PSP-Connect turned them off: they
/// work next to PSP-Connect now, so setting up the PSP turns them back on.
pub fn shared_plugins_to_restore(drive: &PspDrive) -> Vec<String> {
    let mut names: Vec<String> = Vec::new();
    for (_, _, _, found) in rejoin_plans(drive) {
        for n in found {
            if !names.contains(&n) {
                names.push(n);
            }
        }
    }
    names
}

/// Turns those plugins back on. Returns their names.
pub fn restore_shared_plugins(drive: &PspDrive) -> std::io::Result<Vec<String>> {
    let mut names: Vec<String> = Vec::new();
    for (txt, text, new, found) in rejoin_plans(drive) {
        backup_plugins_txt(&txt, &text)?;
        write_synced(&txt, new.as_bytes())?;
        for n in found {
            if !names.contains(&n) {
                names.push(n);
            }
        }
    }
    Ok(names)
}

/// The USB plugins (file names) that `hand_usb_back` would turn back on.
pub fn usb_plugins_to_restore(drive: &PspDrive) -> Vec<String> {
    let mut names = Vec::new();
    for txt in plugins_txt_files(drive) {
        if let Some((_, _, restored)) = hand_back_plan(drive, &txt) {
            for n in restored {
                if !names.contains(&n) {
                    names.push(n);
                }
            }
        }
    }
    names
}

/// Gives the USB port back: turns PSP-Connect's plugin off, and turns back on the USB plugins
/// (such as psp-projector) that were on before PSP-Connect's first change. Returns their names.
pub fn hand_usb_back(drive: &PspDrive) -> std::io::Result<Vec<String>> {
    let mut names = Vec::new();
    for txt in plugins_txt_files(drive) {
        let Some((text, new, restored)) = hand_back_plan(drive, &txt) else { continue };
        if new != text {
            backup_plugins_txt(&txt, &text)?;
            write_synced(&txt, new.as_bytes())?;
        }
        for n in restored {
            if !names.contains(&n) {
                names.push(n);
            }
        }
    }
    Ok(names)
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
    fn adds_or_enables_our_plugin_line() {
        let ours = |p: &str| p.eq_ignore_ascii_case(PLUGIN_PATH);
        let added = with_plugin_enabled(SAMPLE, ours);
        assert_eq!(added, format!("{SAMPLE}umd, ms0:/SEPLUGINS/atpro.prx, on\r\n"));
        // Already there but off: switched on in place, nothing added.
        let off = "umd, ms0:/seplugins/ATPRO.prx, off\n";
        assert_eq!(with_plugin_enabled(off, ours), "umd, ms0:/seplugins/ATPRO.prx, on\n");
        // No trailing newline, no file.
        assert_eq!(with_plugin_enabled("vsh, a.prx, on", ours), "vsh, a.prx, on\numd, ms0:/SEPLUGINS/atpro.prx, on\n");
        assert_eq!(with_plugin_enabled("", ours), "umd, ms0:/SEPLUGINS/atpro.prx, on\n");
        assert!(runs_in_umd_games("game") && runs_in_umd_games("UMD") && !runs_in_umd_games("homebrew"));
    }

    #[test]
    fn hands_the_usb_port_back() {
        let ours = |p: &str| p.eq_ignore_ascii_case(PLUGIN_PATH);
        let usb = |p: &str| p.contains("projector");
        // PSP-Connect turned psp-projector off and added its own line.
        let now = concat!(
            "umd, ms0:/SEPLUGINS/psp-projector.prx, off\r\n",
            "homebrew, ms0:/SEPLUGINS/psp-projector.prx, off\r\n",
            "umd, ms0:/SEPLUGINS/atpro.prx, on\r\n",
            "homebrew, ms0:/SEPLUGINS/remote.prx, off\r\n",
        );
        let backup = concat!(
            "umd, ms0:/SEPLUGINS/psp-projector.prx, on\r\n",
            "homebrew, ms0:/SEPLUGINS/psp-projector.prx, on\r\n",
            "homebrew, ms0:/SEPLUGINS/remote.prx, off\r\n",
        );
        let (out, restored) = handed_back(now, backup, ours, usb);
        assert_eq!(out, concat!(
            "umd, ms0:/SEPLUGINS/psp-projector.prx, on\r\n",
            "homebrew, ms0:/SEPLUGINS/psp-projector.prx, on\r\n",
            "umd, ms0:/SEPLUGINS/atpro.prx, off\r\n",
            "homebrew, ms0:/SEPLUGINS/remote.prx, off\r\n",
        ));
        assert_eq!(restored, vec!["psp-projector.prx".to_string()]);
        // Without a backup nothing is turned on that the user switched off.
        let (out, restored) = handed_back(now, "", ours, usb);
        assert!(out.contains("atpro.prx, off") && out.contains("psp-projector.prx, off") && restored.is_empty());
        assert_eq!(plugin_file_name("ms0:/SEPLUGINS/psp-projector.prx"), "psp-projector.prx");
        assert_eq!(plugin_file_name("leda.prx"), "leda.prx");
    }

    #[test]
    fn psp_projector_shares_the_usb_port() {
        // PSP-Projector's plugin registers its own USB driver, but PSP-Connect joins it.
        let projector = b"..sceUsbBus_driver..PSPProjectorDriver..";
        let other = b"..sceUsbBus_driver..SomeCameraDriver..";
        assert!(prx_uses_usb_port(projector) && prx_shares_usb_port(projector) && !prx_takes_usb_port(projector));
        assert!(prx_takes_usb_port(other));
        // An earlier PSP-Connect turned it off: setting up turns it back on, and nothing else.
        let now = concat!(
            "umd, ms0:/SEPLUGINS/psp-projector.prx, off\r\n",
            "homebrew, ms0:/SEPLUGINS/psp-projector.prx, off\r\n",
            "umd, ms0:/SEPLUGINS/camera.prx, off\r\n",
            "umd, ms0:/SEPLUGINS/atpro.prx, on\r\n",
        );
        let backup = concat!(
            "umd, ms0:/SEPLUGINS/psp-projector.prx, on\r\n",
            "homebrew, ms0:/SEPLUGINS/psp-projector.prx, on\r\n",
            "umd, ms0:/SEPLUGINS/camera.prx, on\r\n",
        );
        let (out, names) = turned_back_on(now, backup, |p| p.contains("projector"));
        assert_eq!(out, concat!(
            "umd, ms0:/SEPLUGINS/psp-projector.prx, on\r\n",
            "homebrew, ms0:/SEPLUGINS/psp-projector.prx, on\r\n",
            "umd, ms0:/SEPLUGINS/camera.prx, off\r\n",
            "umd, ms0:/SEPLUGINS/atpro.prx, on\r\n",
        ));
        assert_eq!(names, vec!["psp-projector.prx".to_string()]);
    }

    #[test]
    fn resolves_paths() {
        let d = PspDrive { root: PathBuf::from("D:\\"), ark4: true };
        let p = resolve_plugin_path(&d, Path::new("D:\\PSP\\SAVEDATA\\ARK_01234"), "ms0:/SEPLUGINS/a.prx");
        assert_eq!(p, PathBuf::from("D:\\").join("SEPLUGINS").join("a.prx"));
        let p = resolve_plugin_path(&d, Path::new("D:\\PSP\\SAVEDATA\\ARK_01234"), "leda.prx");
        assert_eq!(p, Path::new("D:\\PSP\\SAVEDATA\\ARK_01234").join("leda.prx"));
        // Under a Linux or macOS mount, where a path is not written with `\`.
        let d = PspDrive { root: PathBuf::from("/media/me/PSP"), ark4: true };
        let p = resolve_plugin_path(&d, &d.root.join("SEPLUGINS"), "ef0:/seplugins/b.prx");
        assert_eq!(p, d.root.join("seplugins").join("b.prx"));
        let p = resolve_plugin_path(&d, &d.root.join("SEPLUGINS"), "more\\c.prx");
        assert_eq!(p, d.root.join("SEPLUGINS").join("more").join("c.prx"));
        assert_eq!(memstick_path(&d, "kd/aemu/atpro.prx"), d.root.join("kd").join("aemu").join("atpro.prx"));
    }

    /// A stand-in for a computer's mounted volumes: a stick with PSP-Connect set up through the
    /// same calls the app makes, next to a volume that is no memory stick.
    #[test]
    fn sets_up_a_memory_stick_in_a_folder() {
        let base = std::env::temp_dir().join(format!("pspconnect-setup-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let stick = base.join("media").join("me").join("PSP");
        std::fs::create_dir_all(stick.join("PSP").join("SAVEDATA").join("ARK_01234")).unwrap();
        std::fs::create_dir_all(stick.join("SEPLUGINS")).unwrap();
        std::fs::create_dir_all(base.join("media").join("me").join("CAMERA").join("DCIM")).unwrap();
        std::fs::write(stick.join("SEPLUGINS").join("PLUGINS.TXT"), "vsh, ms0:/SEPLUGINS/cxmb.prx, on\r\n").unwrap();

        let drives = psp_drives_among(vec![base.join("media").join("me").join("CAMERA"), stick.clone()]);
        assert_eq!(drives.len(), 1);
        let drive = &drives[0];
        assert!(drive.root == stick && drive.ark4);
        assert_eq!(plugin_state(drive), PluginState::Missing);

        install_memstick_files(drive).unwrap();
        for (rel, bytes) in MEMSTICK_FILES {
            assert_eq!(std::fs::read(join_psp_path(&stick, rel)).unwrap(), *bytes, "{rel}");
        }
        if memstick_files_embedded() {
            assert_eq!(memstick_files_status(drive), AppStatus::UpToDate);
        }
        let txt = enable_plugin(drive).unwrap();
        assert_eq!(txt, stick.join("SEPLUGINS").join("PLUGINS.TXT"));
        assert_eq!(plugin_state(drive), PluginState::Enabled);
        let text = std::fs::read_to_string(&txt).unwrap();
        assert!(text.contains("cxmb.prx") && text.contains(PLUGIN_PATH));
        hand_usb_back(drive).unwrap();
        assert_ne!(plugin_state(drive), PluginState::Enabled);
        std::fs::remove_dir_all(base).unwrap();
    }
}
