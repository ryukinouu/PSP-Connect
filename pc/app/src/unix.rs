//! The calls PSP-Connect makes to the system on Linux and macOS: the mounted volumes, the time,
//! programs of the system, the file that says PSP-Connect is running, and on Linux the udev rule
//! that lets an ordinary user open the PSP's USB device.

use std::ffi::OsString;
use std::fs::File;
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::os::unix::io::AsRawFd;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use crate::mounts;

/// The time here: year, month, day, hour, minute, second.
pub fn local_time() -> (i32, i32, i32, i32, i32, i32) {
    // SAFETY: time() with a null pointer only returns the time.
    let now = unsafe { libc::time(std::ptr::null_mut()) };
    // SAFETY: tm is plain data, for which all zeroes is a valid value.
    let mut tm: libc::tm = unsafe { std::mem::zeroed() };
    // SAFETY: both pointers are to values that live through the call; localtime_r is the
    // thread-safe form.
    if unsafe { libc::localtime_r(&now, &mut tm) }.is_null() {
        return (1970, 1, 1, 0, 0, 0);
    }
    (tm.tm_year + 1900, tm.tm_mon + 1, tm.tm_mday, tm.tm_hour, tm.tm_min, tm.tm_sec)
}

/// The user's home folder.
pub fn home() -> Option<PathBuf> {
    std::env::var_os("HOME").map(PathBuf::from).filter(|p| p.is_absolute())
}

/// An `XDG_` folder: the variable if it is an absolute path (as the XDG specification has it),
/// else `fallback` under the home folder.
pub fn xdg_dir(var: &str, fallback: &[&str]) -> Option<PathBuf> {
    std::env::var_os(var)
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .or_else(|| home().map(|home| fallback.iter().fold(home, |p, part| p.join(part))))
}

/// The mounted volumes that may be memory sticks, from the mount table (the folders for them
/// looked into where there is none).
#[cfg(not(target_os = "macos"))]
pub fn volumes() -> Vec<PathBuf> {
    let root = Path::new("/");
    match std::fs::read_to_string("/proc/self/mounts") {
        Ok(table) if !table.trim().is_empty() => mounts::from_table(root, &table),
        _ => {
            let user = std::env::var("USER").or_else(|_| std::env::var("LOGNAME")).ok();
            mounts::listed(root, user.as_deref())
        }
    }
}

/// The volumes in /Volumes that are on this Mac or plugged into it: network shares, which are
/// mounted there too, are left out.
#[cfg(target_os = "macos")]
pub fn volumes() -> Vec<PathBuf> {
    let mut list: *mut libc::statfs = std::ptr::null_mut();
    // SAFETY: getmntinfo points `list` at an array of `count` statfs that the system owns; with
    // MNT_NOWAIT it answers from what it knows and asks no volume, so a share that is gone
    // cannot hold it up.
    let count = unsafe { libc::getmntinfo(&mut list, libc::MNT_NOWAIT) };
    if count <= 0 || list.is_null() {
        return mounts::volumes(Path::new("/"));
    }
    // SAFETY: as above; the array is read before anything else could change it.
    let all = unsafe { std::slice::from_raw_parts(list, count as usize) };
    let mut found: Vec<PathBuf> = all
        .iter()
        .filter(|stat| stat.f_flags & libc::MNT_LOCAL as u32 != 0)
        .filter_map(|stat| {
            let bytes: Vec<u8> = stat.f_mntonname.iter().take_while(|&&c| c != 0).map(|&c| c as u8).collect();
            let place = String::from_utf8_lossy(&bytes).into_owned();
            mounts::in_volumes(&place).then(|| PathBuf::from(place))
        })
        .collect();
    found.sort();
    found.dedup();
    found
}

/// A command for a program of the system, without what an AppImage sets for its own programs:
/// when the app runs from one, `APPDIR` is where it is unpacked, and paths into it are put
/// before the system's in `LD_LIBRARY_PATH`, `XDG_DATA_DIRS`, `GTK_PATH` and the like, which
/// a program of the system must not take over.
pub fn system_command(program: &str) -> Command {
    let mut command = Command::new(program);
    if let Some(appdir) = std::env::var("APPDIR").ok().filter(|dir| dir.len() > 1 && dir.starts_with('/')) {
        for (key, value) in outside_appdir(&appdir, std::env::vars_os()) {
            match value {
                Some(value) => command.env(key, value),
                None => command.env_remove(key),
            };
        }
    }
    command.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
    command
}

/// The variables of `vars` that hold paths into `appdir`, each with what is left without them
/// (`None` where nothing is).
fn outside_appdir(appdir: &str, vars: impl Iterator<Item = (OsString, OsString)>) -> Vec<(OsString, Option<String>)> {
    vars.filter(|(key, value)| key != "APPDIR" && value.to_string_lossy().contains(appdir))
        .map(|(key, value)| {
            let value = value.to_string_lossy();
            let kept: Vec<&str> = value.split(':').filter(|part| !part.is_empty() && !part.starts_with(appdir)).collect();
            (key, (!kept.is_empty()).then(|| kept.join(":")))
        })
        .collect()
}

/// Opens a folder, a file or a web address with what the desktop opens it with.
pub fn open(what: &str) -> std::io::Result<()> {
    let opener = if cfg!(target_os = "macos") { "open" } else { "xdg-open" };
    // Both hand it over and return at once.
    let status = system_command(opener).arg(what).status()?;
    if status.success() {
        Ok(())
    } else {
        Err(std::io::Error::other(format!("{opener} could not open it")))
    }
}

/// Makes sure what was written to the folder `dir` is on the disk, the folder's own list of
/// files included: a memory stick is unplugged without asking.
pub fn sync_dir(dir: &Path) {
    if let Ok(dir) = File::open(dir) {
        let _ = dir.sync_all();
    }
}

// ---- the file that says PSP-Connect is running --------------------------------------------

/// The folder for the Raven Suite apps' lock files: `$XDG_RUNTIME_DIR/raven-suite` on Linux,
/// `$TMPDIR/raven-suite` on macOS, and `/tmp/raven-suite-<user id>` where that is not set.
pub fn lock_dir() -> PathBuf {
    let var = if cfg!(target_os = "macos") { "TMPDIR" } else { "XDG_RUNTIME_DIR" };
    match std::env::var_os(var).map(PathBuf::from).filter(|p| p.is_absolute()) {
        Some(dir) => dir.join("raven-suite"),
        // SAFETY: getuid only returns the user's number.
        None => PathBuf::from(format!("/tmp/raven-suite-{}", unsafe { libc::getuid() })),
    }
}

/// An app's lock file, held: the app is running for as long as this lives. The system lets go
/// of the lock when the program ends, however it ends.
#[derive(Debug)]
pub struct Running(#[allow(dead_code)] File);

/// Why [`Running::mark`] gave no lock.
#[derive(Debug)]
pub enum NotMarked {
    /// Another copy of the app holds it.
    AlreadyRunning,
    /// The file could not be made or locked.
    Failed(std::io::Error),
}

impl Running {
    /// Takes `<name>.lock` in `dir` (made if missing, for this user only) with an exclusive
    /// `flock`, without waiting. The other Raven Suite apps look for PSP-Connect this way,
    /// as they look for its named mutex on Windows.
    pub fn mark_in(dir: &Path, name: &str) -> Result<Running, NotMarked> {
        std::fs::DirBuilder::new().recursive(true).mode(0o700).create(dir).map_err(NotMarked::Failed)?;
        let file = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .mode(0o600)
            .open(dir.join(format!("{name}.lock")))
            .map_err(NotMarked::Failed)?;
        // SAFETY: the descriptor is the open file's.
        if unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } == 0 {
            return Ok(Running(file));
        }
        let e = std::io::Error::last_os_error();
        Err(if e.kind() == std::io::ErrorKind::WouldBlock { NotMarked::AlreadyRunning } else { NotMarked::Failed(e) })
    }

    /// PSP-Connect's own mark: `PSP-Connect.lock` in [`lock_dir`].
    pub fn mark() -> Result<Running, NotMarked> {
        Running::mark_in(&lock_dir(), "PSP-Connect")
    }
}

// ---- Linux: the udev rule -------------------------------------------------------------------

/// What the administrator's shell does: writes the rules (its first argument) next to their
/// place and moves them there in one step, has udev read its rules again, and has it look at
/// the Sony USB devices that are plugged in (the PSP) once more, which applies the rule to them.
#[cfg(target_os = "linux")]
const INSTALL_RULES: &str = r#"set -e
umask 022
PATH=/usr/sbin:/usr/bin:/sbin:/bin
dir=/etc/udev/rules.d
mkdir -p "$dir"
printf '%s' "$1" > "$dir/.70-raven-suite-psp.rules.new"
mv -f "$dir/.70-raven-suite-psp.rules.new" "$dir/70-raven-suite-psp.rules"
udevadm control --reload-rules || true
udevadm trigger --action=change --subsystem-match=usb --attr-match=idVendor=054c || true
udevadm trigger --action=change --subsystem-match=misc --sysname-match=uinput || true
"#;

/// Installs the Raven Suite udev rules, which let the person at this computer open a PSP's USB
/// device. `pkexec` asks for the administrator's password once (the desktop's own prompt).
#[cfg(target_os = "linux")]
pub fn install_udev_rules() -> anyhow::Result<String> {
    use crate::usb::UDEV_RULES_PATH;
    use anyhow::{bail, Context};
    let status = system_command("pkexec")
        .args(["/bin/sh", "-c", INSTALL_RULES, "sh", crate::usb::UDEV_RULES])
        .status()
        .context("pkexec, which asks for the administrator's password, could not be started (it comes with polkit)")?;
    match status.code() {
        Some(0) => Ok(format!("OK: {UDEV_RULES_PATH} written")),
        // pkexec's own answers: 126 the prompt was dismissed, 127 not allowed or no way to ask.
        Some(126) => bail!("the password prompt was closed"),
        Some(127) => bail!("the system did not allow it (no password prompt could be shown, or the password was wrong)"),
        _ => bail!("writing the rule failed ({status})"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn system_programs_do_not_get_the_appimages_paths() {
        let appdir = "/tmp/.mount_PSP-CoXy12";
        let vars = [
            ("APPDIR", appdir.to_string()),
            ("HOME", "/home/me".into()),
            ("LD_LIBRARY_PATH", format!("{appdir}/usr/lib:{appdir}/usr/lib/x86_64-linux-gnu")),
            ("XDG_DATA_DIRS", format!("{appdir}/usr/share:/usr/local/share:/usr/share")),
            ("GTK_PATH", format!("{appdir}/usr/lib/gtk-3.0")),
            ("PATH", format!("{appdir}/usr/bin:/usr/bin:/bin")),
        ];
        let changes = outside_appdir(appdir, vars.into_iter().map(|(key, value)| (OsString::from(key), OsString::from(value))));
        let changes: Vec<(&str, Option<&str>)> = changes.iter().map(|(key, value)| (key.to_str().unwrap(), value.as_deref())).collect();
        assert_eq!(
            changes,
            [("LD_LIBRARY_PATH", None), ("XDG_DATA_DIRS", Some("/usr/local/share:/usr/share")), ("GTK_PATH", None), ("PATH", Some("/usr/bin:/bin"))]
        );
    }

    #[test]
    fn the_lock_file_is_held_by_one_at_a_time() {
        let dir = std::env::temp_dir().join(format!("pspconnect-lock-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let first = Running::mark_in(&dir, "PSP-Connect").unwrap();
        // (flock is per open file, so a second open in this process is refused like another program's)
        assert!(matches!(Running::mark_in(&dir, "PSP-Connect"), Err(NotMarked::AlreadyRunning)));
        // Another app's file is its own.
        let other = Running::mark_in(&dir, "PSP-Projector").unwrap();
        drop(first);
        let again = Running::mark_in(&dir, "PSP-Connect").unwrap();
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(std::fs::metadata(&dir).unwrap().permissions().mode() & 0o777, 0o700);
        assert!(dir.join("PSP-Connect.lock").is_file());
        drop((again, other));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn the_time_is_a_date() {
        let (year, month, day, hour, minute, second) = local_time();
        assert!(year >= 2024 && (1..=12).contains(&month) && (1..=31).contains(&day));
        assert!((0..24).contains(&hour) && (0..60).contains(&minute) && (0..=60).contains(&second));
    }
}
