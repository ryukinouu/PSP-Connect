//! The console window: messages (also kept in a log file), questions and pauses.

use std::fs::File;
use std::io::{BufRead, Write};
use std::path::PathBuf;
use std::sync::Mutex;

static LOG: Mutex<Option<File>> = Mutex::new(None);

/// From now on, everything `say` prints is also appended to `name` next to the exe.
pub fn open_log(name: &str) -> Option<PathBuf> {
    open_log_file(std::env::current_exe().ok()?.parent()?.join(name))
}

/// A log file grows to this size, then starts over.
const LOG_LIMIT: u64 = 2 << 20;

/// From now on, everything `say` prints is also appended to `path`.
pub fn open_log_file(path: PathBuf) -> Option<PathBuf> {
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    if std::fs::metadata(&path).map(|m| m.len() > LOG_LIMIT).unwrap_or(false) {
        let _ = std::fs::remove_file(&path);
    }
    let mut f = std::fs::OpenOptions::new().create(true).append(true).open(&path).ok()?;
    if f.metadata().map(|m| m.len() > 0).unwrap_or(false) {
        let _ = writeln!(f);
    }
    *LOG.lock().unwrap() = Some(f);
    Some(path)
}

/// Keeps a line in the log file only.
pub fn log(line: &str) {
    if let Some(f) = LOG.lock().unwrap().as_mut() {
        let _ = writeln!(f, "{line}");
    }
}

/// Prints a line, and keeps it in the log file if one is open.
pub fn say(line: &str) {
    println!("{line}");
    log(line);
}

/// Asks a yes/no question; Enter alone means yes. No console input (closed or
/// redirected from nothing) means no, so nothing is changed unasked.
pub fn ask_yes_no(question: &str) -> bool {
    print!("{question} [Y/n] ");
    let _ = std::io::stdout().flush();
    let mut answer = String::new();
    if !matches!(std::io::stdin().lock().read_line(&mut answer), Ok(n) if n > 0) {
        println!("(no answer: no)");
        log(&format!("{question} -> no answer: no"));
        return false;
    }
    let a = answer.trim().to_ascii_lowercase();
    let yes = a.is_empty() || a == "y" || a == "yes";
    log(&format!("{question} -> {}", if yes { "yes" } else { "no" }));
    yes
}

/// Keeps the window open (when started by double-click) until the user presses Enter.
pub fn wait_for_enter() {
    print!("\nPress Enter to close.");
    let _ = std::io::stdout().flush();
    let mut s = String::new();
    let _ = std::io::stdin().lock().read_line(&mut s);
}
