//! PSP-Connect's window for Linux and macOS.
//!
//! The same window as the one for Windows (pc/app/src/bin/window), drawn in a web view: the
//! engine in the library does the work, the library's `view` and `friends_view` say what each
//! state reads as, and the page (../src) draws that and sends back what is clicked. Windows
//! keeps its own window; this one can be started there too, to look at it.
//!
//!   PSP-Connect [--server HOST] [--demo SCREEN]

mod cli;
mod shell;

use std::sync::Mutex;

use pspconnect::console::{open_log_file, say};
use pspconnect::driver::local_time;
use pspconnect::engine::{Command, Engine, Status};
use pspconnect::friends::{self, Do, Friends, Status as FStatus};
use pspconnect::friends_view;
use pspconnect::net::{self, Mode};
use pspconnect::server::data_dir;
use pspconnect::system::Os;
use pspconnect_tunnel::code::JoinCode;
use tauri::{AppHandle, Emitter, Manager, State};
use tauri_plugin_clipboard_manager::ClipboardExt;

use crate::cli::Start;
use crate::shell::{DemoStart, Snapshot};

/// Raven Suite's Pro page.
const PRO_PAGE: &str = "https://raven-suite.com/#pro";

/// What runs behind the window, and what it last said.
struct Shell {
    /// None in a demo.
    engine: Option<Engine>,
    friends: Option<Friends>,
    st: Status,
    fst: FStatus,
    /// What the friends thread was last told: the game the PSP plays, and whether this PC hosts.
    presence: Option<friends_view::Told>,
    demo: Option<DemoStart>,
    /// Toasts the page has not taken yet.
    toasts: Vec<String>,
    /// The lock file that tells the other Raven Suite apps PSP-Connect is running.
    #[cfg(unix)]
    _running: Option<pspconnect::unix::Running>,
}

type Shared = Mutex<Shell>;

impl Shell {
    fn start(start: Start, notify: impl Fn() + Send + Clone + 'static) -> Shell {
        match start {
            Start::Engine(mode) => {
                let engine = Engine::start(mode.or_else(net::load_mode).unwrap_or(Mode::Local), Box::new(notify.clone()));
                let st = engine.poll();
                let friends = Friends::start(friends::Options::app(data_dir()), Box::new(notify));
                let fst = friends.poll();
                Shell {
                    engine: Some(engine),
                    friends: Some(friends),
                    st,
                    fst,
                    presence: None,
                    demo: None,
                    toasts: Vec::new(),
                    #[cfg(unix)]
                    _running: None,
                }
            }
            Start::Demo(demo) => Shell {
                engine: None,
                friends: None,
                st: demo.status,
                fst: demo.friends,
                presence: None,
                demo: Some(DemoStart { entry: demo.entry, friends_page: demo.friends_page, toast: demo.toast.map(str::to_string) }),
                toasts: Vec::new(),
                #[cfg(unix)]
                _running: None,
            },
        }
    }

    /// Takes the engine's and the friends thread's news, and tells the friends thread what the
    /// PSP plays and whether this PC hosts. True if a friend sent something worth a look.
    fn pull(&mut self) -> bool {
        if let Some(engine) = &self.engine {
            let mut st = engine.poll();
            self.toasts.extend(st.toasts.drain(..));
            self.st = st;
        }
        let Some(f) = &self.friends else { return false };
        let mut fs = f.poll();
        friends_view::tell(f, &self.st, &mut self.presence);
        self.toasts.extend(fs.toasts.drain(..));
        let news = fs.news > 0;
        self.fst = fs;
        news
    }

    fn send(&self, c: Command) {
        if let Some(engine) = &self.engine {
            engine.send(c);
        }
    }

    fn friends_do(&mut self, d: Do) {
        match &self.friends {
            Some(f) => f.send(d),
            // A demo: only show that it was asked.
            None => self.toasts.push("(demo) done".into()),
        }
    }

    fn stop(&mut self) {
        if let Some(engine) = self.engine.take() {
            engine.stop();
        }
        if let Some(friends) = self.friends.take() {
            friends.stop();
        }
    }
}

// ---- what the page asks for ------------------------------------------------------------------

/// The window as it is now. The toasts in it are given once.
#[tauri::command]
fn snapshot(app: AppHandle, shell: State<Shared>) -> Snapshot {
    let mut shell = shell.lock().unwrap();
    if shell.pull() {
        ask_for_attention(&app);
    }
    let toasts = std::mem::take(&mut shell.toasts);
    Snapshot::of(&shell.st, &shell.fst, pspconnect::system::now(), Os::current(), shell.demo.clone(), toasts)
}

/// A card's or the menu's action for the engine.
#[tauri::command]
fn engine(shell: State<Shared>, command: String) -> Result<(), String> {
    let command = match command.as_str() {
        "SetUpPsp" => Command::SetUpPsp,
        "GiveUsbBack" => Command::GiveUsbBack,
        "InstallDriver" => Command::InstallDriver,
        "Retry" => Command::Retry,
        "NewCode" => Command::NewCode,
        other => return Err(format!("unknown command {other}")),
    };
    shell.lock().unwrap().send(command);
    Ok(())
}

/// Play on this PC only.
#[tauri::command]
fn play_here(shell: State<Shared>) {
    shell.lock().unwrap().send(Command::SetMode(Mode::Local));
}

/// Host a game for friends; `upnp`: the router may be asked to open the port.
#[tauri::command]
fn host(shell: State<Shared>, upnp: bool) {
    shell.lock().unwrap().send(Command::SetMode(Mode::Host { upnp }));
}

/// Joins with the code typed into the box, or says what is wrong with it.
#[tauri::command]
fn join(shell: State<Shared>, code: String) -> Result<(), String> {
    let shell = shell.lock().unwrap();
    let own = shell::own_join_code(&shell.st);
    match JoinCode::parse(&code) {
        Err(e) => Err(format!("{e:#}")),
        Ok(code) if own.as_deref() == Some(code.to_text().as_str()) => Err("This is your own join code: send it to your friend.".into()),
        Ok(code) => {
            shell.send(Command::SetMode(Mode::Join(code.to_text())));
            Ok(())
        }
    }
}

/// Adds the friend whose code was typed into the box, or says what is wrong with it.
#[tauri::command]
fn add_friend(shell: State<Shared>, code: String) -> Result<(), String> {
    let mut shell = shell.lock().unwrap();
    match friends::clean_code(&code) {
        None => Err("That is not a friend code. Copy it from the Friends page of your friend's PSP-Connect: it starts with PSPF.".into()),
        Some(code) if Some(&code) == shell.fst.code.as_ref() => Err("That is your own friend code: send it to your friend.".into()),
        Some(code) => {
            shell.friends_do(Do::Add(code));
            Ok(())
        }
    }
}

/// The name friends see: switches friends on with it, or changes it.
#[tauri::command]
fn set_name(shell: State<Shared>, name: String) -> Result<(), String> {
    let mut shell = shell.lock().unwrap();
    let name = friends::clean_name(&name);
    if name.is_empty() {
        return Err("Choose the name your friends will see.".into());
    }
    let on = shell.fst.on;
    shell.friends_do(if on { Do::Rename(name) } else { Do::TurnOn { name } });
    Ok(())
}

/// What the Friends page's buttons, the banners and the menu's friends entries do.
#[derive(serde::Deserialize)]
#[serde(tag = "what")]
enum FriendsDo {
    TurnOff,
    Forget,
    /// Invite a friend into this PC's game (also the answer to a friend who asks).
    Invite { code: String },
    Ask { code: String },
    Remove { code: String },
    DismissInvite { id: String },
    DismissAsk { from: String },
    /// List this PC's room (the page asked first), or stop listing it.
    List,
    Unlist,
    Lock,
    Unlock,
    /// Remove a player from this PC's room.
    RemovePlayer { name: String },
    /// Join an open room found for the PSP's game.
    Join { code: String },
}

#[tauri::command]
fn friends_do(shell: State<Shared>, action: FriendsDo) {
    let mut shell = shell.lock().unwrap();
    let d = match action {
        FriendsDo::TurnOff => Do::TurnOff,
        FriendsDo::Forget => Do::Forget,
        FriendsDo::Invite { code } => match shell::own_join_code(&shell.st) {
            Some(join) => Do::Invite { code, join },
            None => return,
        },
        FriendsDo::Ask { code } => Do::Ask(code),
        FriendsDo::Remove { code } => Do::Remove(code),
        FriendsDo::DismissInvite { id } => Do::DismissInvite(id),
        FriendsDo::DismissAsk { from } => Do::DismissAsk(from),
        FriendsDo::List => Do::ListRoom(true),
        FriendsDo::Unlist => Do::ListRoom(false),
        FriendsDo::Lock => Do::LockRoom(true),
        FriendsDo::Unlock => Do::LockRoom(false),
        FriendsDo::RemovePlayer { name } => Do::RemovePlayer(name),
        FriendsDo::Join { code } => return shell.send(Command::SetMode(Mode::Join(code))),
    };
    shell.friends_do(d);
}

/// Joins the game a friend invited to.
#[tauri::command]
fn accept_invite(shell: State<Shared>, id: String, join: String) {
    let mut shell = shell.lock().unwrap();
    shell.friends_do(Do::DismissInvite(id));
    shell.send(Command::SetMode(Mode::Join(join)));
}

/// Copies this PC's join code ("join") or friend code ("friend") when the page could not do
/// it itself. False if there is none, or the clipboard did not take it.
#[tauri::command(async)]
fn copy_code(app: AppHandle, shell: State<Shared>, which: String) -> bool {
    let code = {
        let shell = shell.lock().unwrap();
        match which.as_str() {
            "join" => shell::own_join_code(&shell.st),
            "friend" => shell::own_friend_code(&shell.fst),
            _ => None,
        }
    };
    code.is_some_and(|code| app.clipboard().write_text(code).is_ok())
}

/// What is on the clipboard, if it is a join code ("Join") or a friend code ("Friend"): the box
/// for one starts with it.
///
/// Off the window's thread, as is `copy_code`: a code copied in this window is handed over by
/// that thread, which would wait for itself here and leave the window stuck.
#[tauri::command(async)]
fn pasted_code(app: AppHandle, kind: String) -> Option<String> {
    let text = app.clipboard().read_text().ok()?;
    match kind.as_str() {
        "Join" => JoinCode::parse(&text).is_ok().then(|| text.trim().to_string()),
        "Friend" => friends::clean_code(&text),
        _ => None,
    }
}

/// Opens the game server's status page or log, the folder with PSP-Connect's log, or Raven
/// Suite's Pro page, with what the desktop opens such things with.
#[tauri::command]
fn open(shell: State<Shared>, what: String) -> Result<(), String> {
    let target = {
        let shell = shell.lock().unwrap();
        match what.as_str() {
            "status_page" => shell.st.status_page.clone(),
            "server_log" => shell.st.server_log.as_ref().map(|p| p.display().to_string()),
            "log_folder" => {
                let dir = data_dir();
                let _ = std::fs::create_dir_all(&dir);
                Some(dir.display().to_string())
            }
            "pro_page" => Some(PRO_PAGE.to_string()),
            _ => None,
        }
    };
    let Some(target) = target else { return Ok(()) };
    open_with_the_desktop(&target).map_err(|e| format!("Could not open {target}: {e}"))
}

#[cfg(unix)]
fn open_with_the_desktop(what: &str) -> std::io::Result<()> {
    pspconnect::unix::open(what)
}

#[cfg(windows)]
fn open_with_the_desktop(what: &str) -> std::io::Result<()> {
    std::process::Command::new("explorer").arg(what).spawn().map(|_| ())
}

// ---- the window --------------------------------------------------------------------------------

fn show_window(app: &AppHandle) {
    if let Some(window) = app.get_webview_window("main") {
        let _ = window.unminimize();
        let _ = window.show();
        let _ = window.set_focus();
    }
}

/// A friend invites or asks: the taskbar or dock shows it, unless the window is in front.
fn ask_for_attention(app: &AppHandle) {
    if let Some(window) = app.get_webview_window("main") {
        if !window.is_focused().unwrap_or(false) {
            let _ = window.request_user_attention(Some(tauri::UserAttentionType::Informational));
        }
    }
}

/// Before the window is made: settings for the web view of Linux (WebKitGTK) that keep its
/// window from staying blank. Each is set only if the user has not set it, so any can be
/// turned back on (`WEBKIT_DISABLE_DMABUF_RENDERER=0`).
///
/// - WebKitGTK draws through DMA-BUF buffers since 2.42. With NVIDIA's driver, in many virtual
///   machines and on some Wayland desktops that leaves the window blank or ends the app ("Error
///   71 (Protocol error) dispatching to Wayland display"). Drawing without them works on every
///   system and is plenty fast for this window, so it is off everywhere.
/// - With NVIDIA's own driver (it has /proc/driver/nvidia) the web view's compositing has also
///   been seen to leave the window blank, so that is off there too.
///
/// Nothing here picks X11 or Wayland: GTK takes the session's own (`GDK_BACKEND` chooses).
#[cfg(target_os = "linux")]
fn prepare_web_view() {
    let nvidia = std::path::Path::new("/proc/driver/nvidia/version").exists();
    for (name, value, wanted) in [("WEBKIT_DISABLE_DMABUF_RENDERER", "1", true), ("WEBKIT_DISABLE_COMPOSITING_MODE", "1", nvidia)] {
        if wanted && std::env::var_os(name).is_none() {
            // Called first thing in run, before any other thread exists.
            std::env::set_var(name, value);
        }
    }
}

#[cfg(not(target_os = "linux"))]
fn prepare_web_view() {}

/// The engine and friends for the window, after the mark that PSP-Connect is running: one
/// window is enough (two would fight over the PSP and the server's ports).
fn start_shell(app: &AppHandle, start: Start) -> Shell {
    let demo = matches!(start, Start::Demo(_));
    #[cfg(unix)]
    let running = if demo {
        None
    } else {
        match pspconnect::unix::Running::mark() {
            Ok(running) => Some(running),
            // (the first copy's window was brought forward if the desktop passed the word on)
            Err(pspconnect::unix::NotMarked::AlreadyRunning) => std::process::exit(0),
            Err(pspconnect::unix::NotMarked::Failed(e)) => {
                eprintln!("PSP-Connect could not mark that it is running: {e}");
                None
            }
        }
    };
    if !demo {
        let log = open_log_file(data_dir().join("PSP-Connect.log"));
        say(&format!("==================== {} ====================", local_time()));
        if let Some(path) = log {
            say(&format!("Log: {}", path.display()));
        }
    }
    let handle = app.clone();
    #[allow(unused_mut)]
    let mut shell = Shell::start(start, move || {
        let _ = handle.emit("changed", ());
    });
    #[cfg(unix)]
    {
        shell._running = running;
    }
    shell
}

pub fn run() {
    prepare_web_view();
    let start = match cli::parse(std::env::args().skip(1)) {
        Ok(start) => start,
        Err(e) => {
            eprintln!("{e}");
            std::process::exit(2);
        }
    };
    let mut builder = tauri::Builder::default();
    if matches!(start, Start::Engine(_)) {
        // A second start brings the first one's window forward. A demo keeps to itself.
        builder = builder.plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| show_window(app)));
    }
    let mut start = Some(start);
    let app = builder
        .plugin(tauri_plugin_clipboard_manager::init())
        .setup(move |app| {
            let shell = start_shell(app.handle(), start.take().expect("setup runs once"));
            app.manage(Mutex::new(shell));
            show_window(app.handle());
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            snapshot,
            engine,
            play_here,
            host,
            join,
            add_friend,
            set_name,
            friends_do,
            accept_invite,
            copy_code,
            pasted_code,
            open,
        ])
        .build(tauri::generate_context!())
        .expect("PSP-Connect could not start");
    app.run(|app, event| {
        // The window is closed: the PSP is told, and the game server ends.
        if let tauri::RunEvent::Exit = event {
            if let Some(shell) = app.try_state::<Shared>() {
                shell.lock().unwrap().stop();
            }
        }
    });
}

#[cfg(test)]
mod tests {
    /// A colour of the theme, `--name: #rrggbb;`, as it is written.
    fn css_colour(css: &str, name: &str) -> String {
        let start = css.find(&format!("{name}: #")).unwrap_or_else(|| panic!("{name} is not there"));
        css[start + name.len() + 2..][..7].to_string()
    }

    #[test]
    fn the_window_has_the_themes_colours() {
        let conf: serde_json::Value = serde_json::from_str(include_str!("../tauri.conf.json")).unwrap();
        assert_eq!(conf["app"]["windows"][0]["backgroundColor"], css_colour(include_str!("../../src/theme.css"), "--ink-0"));
        // PSP-Connect's colour in Raven Suite, as its icon has it (tools/make_icon.py).
        assert_eq!(css_colour(include_str!("../../src/app.css"), "--accent"), "#a78bfa");
        assert!(include_str!("../../../tools/make_icon.py").contains(r##""connect": ("#a78bfa", "players")"##));
    }

    #[test]
    fn the_versions_agree() {
        let conf: serde_json::Value = serde_json::from_str(include_str!("../tauri.conf.json")).unwrap();
        let package: serde_json::Value = serde_json::from_str(include_str!("../../package.json")).unwrap();
        assert_eq!(conf["version"], env!("CARGO_PKG_VERSION"));
        assert_eq!(package["version"], env!("CARGO_PKG_VERSION"));
        // The engine's version (pc/Cargo.toml) is the one the Windows program has.
        let workspace = include_str!("../../../pc/Cargo.toml");
        assert!(workspace.contains(&format!("version = \"{}\"", env!("CARGO_PKG_VERSION"))), "pc/Cargo.toml has another version");
    }

    /// The packages of a Cargo.lock: name and version.
    fn locked(lock: &str) -> Vec<(String, String)> {
        let field = |line: Option<&str>, name: &str| Some(line?.strip_prefix(name)?.trim().trim_matches('"').to_string());
        lock.replace("\r\n", "\n")
            .split("[[package]]\n")
            .skip(1)
            .filter_map(|package| {
                let mut lines = package.lines();
                Some((field(lines.next(), "name =")?, field(lines.next(), "version =")?))
            })
            .collect()
    }

    /// The engine is built into this program with the versions of its dependencies that its
    /// own tests ran with (pc/Cargo.lock): this package's lock file has the same ones.
    #[test]
    fn the_engine_keeps_the_versions_it_is_tested_with() {
        let ours = locked(include_str!("../Cargo.lock"));
        let engines = locked(include_str!("../../../pc/Cargo.lock"));
        assert!(engines.len() > 100 && ours.len() > engines.len());
        let other: Vec<_> = engines.iter().filter(|(name, _)| ours.iter().any(|(n, _)| n == name)).filter(|p| !ours.contains(p)).collect();
        assert!(other.is_empty(), "not the versions of pc/Cargo.lock: {other:?}");
        assert!(ours.contains(&("pspconnect".to_string(), env!("CARGO_PKG_VERSION").to_string())));
    }
}
