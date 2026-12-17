//! The app's logic without a display, for the window: runs the game server (and hosts or joins
//! friends' games, see [`crate::net`]), watches for the PSP, sets up its memory stick and USB
//! driver when the user asks, and relays the PSP's connections. The window reads [`Status`]
//! and sends [`Command`]s; the `notify` callback given to [`Engine::start`] says that
//! something changed.

use std::collections::{BTreeSet, VecDeque};
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use anyhow::{Context, Result};
use nusb::DeviceInfo;

use crate::chat;
use crate::console::say;
use crate::driver::local_time;
use crate::net::{self, Mode, Net, NetStatus, Problem};
use crate::presence::{self, Presence};
use crate::psp::{self, Seen, DRIVER_GRACE};
use crate::relay::Relay;
use crate::server::{route_resolver, Route, LOBBY_PORT, RELAY_PORT};
use crate::setup::{self, AppStatus, PluginState, PspDrive};
use crate::system::{self, usb_setup_words, Os};
use crate::usb::{self, UsbLink};

/// What the PSP's memory stick needs, read while the PSP is in USB Connection mode.
#[derive(Debug, Clone, PartialEq)]
pub struct Memstick {
    pub root: PathBuf,
    /// ARK-4's folder is on it.
    pub ark4: bool,
    /// This build of the app carries PSP-Connect's PSP files.
    pub embedded: bool,
    pub files: AppStatus,
    /// PSP-Connect's files that are there but differ (an older version, or another aemu install).
    pub replaced: Vec<String>,
    pub plugin: PluginState,
    /// Plugins (file names) that are on in games and would take the USB port.
    pub conflicts: Vec<String>,
    /// USB plugins that PSP-Connect turned off and [`Command::GiveUsbBack`] turns back on.
    pub restorable: Vec<String>,
    /// Plugins an earlier PSP-Connect turned off that work next to it now (PSP-Projector):
    /// setting up the PSP turns them back on.
    pub rejoin: Vec<String>,
}

impl Memstick {
    fn read(drive: &PspDrive) -> Memstick {
        let embedded = setup::memstick_files_embedded();
        let mut conflicts = Vec::new();
        for c in setup::find_usb_conflicts(drive) {
            let name = setup::plugin_file_name(&c.line.path);
            if !conflicts.contains(&name) {
                conflicts.push(name);
            }
        }
        Memstick {
            root: drive.root.clone(),
            ark4: drive.ark4,
            embedded,
            files: if embedded { setup::memstick_files_status(drive) } else { AppStatus::Missing },
            replaced: setup::memstick_files_replaced(drive).iter().map(|s| s.to_string()).collect(),
            plugin: setup::plugin_state(drive),
            conflicts,
            restorable: setup::usb_plugins_to_restore(drive),
            rejoin: setup::shared_plugins_to_restore(drive),
        }
    }

    /// Nothing left to do on the memory stick.
    pub fn ready(&self) -> bool {
        self.embedded
            && self.files == AppStatus::UpToDate
            && self.plugin == PluginState::Enabled
            && self.conflicts.is_empty()
            && self.rejoin.is_empty()
    }

    fn drive(&self) -> PspDrive {
        PspDrive { root: self.root.clone(), ark4: self.ark4 }
    }
}

/// A PSP connected over USB, relaying.
#[derive(Debug, Clone, PartialEq)]
pub struct Session {
    pub since: Instant,
    pub usb_speed: &'static str,
    /// usblink.prx's build string.
    pub psp_build: String,
    /// The game is in the ad hoc lobby (its lobby connection is open).
    pub lobby: bool,
    /// Game connections (relay) open right now.
    pub game_connections: u32,
    /// Connections the server refused or could not be reached for.
    pub refused: u64,
    pub bytes_to_psp: u64,
    pub bytes_from_psp: u64,
    /// The game's product code (such as ULUS10391), once it has logged in to the lobby.
    pub product: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Phase {
    /// Starting the game server.
    Starting,
    /// The game server could not start or stopped, hosting or joining failed. [`Command::Retry`]
    /// tries again.
    Problem(Problem),
    /// No PSP running PSP-Connect. `usb_mode`: a PSP is connected in USB Connection mode,
    /// but its memory stick has not shown up as a drive (yet).
    Waiting { usb_mode: bool },
    /// The PSP is in USB Connection mode and its memory stick is mounted.
    MemoryStick(Memstick),
    /// The PSP's game plugin is up; Windows is loading the driver for it (Linux: giving the
    /// device its rules).
    DriverLoading,
    /// Windows has no WinUSB driver for the PSP, or Linux does not let this user open it:
    /// [`Command::InstallDriver`] sets that up.
    DriverNeeded { pid: u16, current: String },
    /// Doing what the user asked.
    Busy { title: String, detail: String },
    /// Opening the USB link.
    Connecting,
    Connected(Session),
}

/// A room (ad hoc group) in a game on the server.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Room {
    pub name: String,
    pub players: Vec<String>,
}

/// A game being played on the server.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Game {
    pub name: String,
    /// Its product codes (such as ULUS10391), as the server lists them.
    pub ids: Vec<String>,
    /// Everyone in the game's lobby and rooms. Only players in rooms are listed by name.
    pub players: u32,
    pub rooms: Vec<Room>,
}

#[derive(Debug, Clone)]
pub struct Status {
    pub phase: Phase,
    pub mode: Mode,
    /// Hosting or joining, as it is now.
    pub net: NetStatus,
    /// Where the game server is ("this PC", or a host name).
    pub server: String,
    /// The game server's status web page, if it has one this app knows of.
    pub status_page: Option<String>,
    pub server_log: Option<PathBuf>,
    /// Who is playing on the server (the bundled server, or the host's).
    pub games: Vec<Game>,
    /// The chat of the room the PSP is in, oldest first: the last lines since the PSP connected.
    pub chat: Vec<chat::Line>,
    /// The last thing that went wrong, until the PSP connects again.
    pub notice: Option<String>,
    /// Short messages to show once.
    pub toasts: VecDeque<String>,
}

pub enum Command {
    /// Install or update PSP-Connect's PSP files, turn its plugin on, and turn off the
    /// plugins that would take the USB port (PLUGINS.TXT is backed up first).
    SetUpPsp,
    /// Turn PSP-Connect's plugin off, and the USB plugins it turned off back on.
    GiveUsbBack,
    /// Set up WinUSB for the PSP (Windows asks for permission).
    InstallDriver,
    /// Try again after a problem.
    Retry,
    /// Play on this PC only, host, or join (kept for the next start).
    SetMode(Mode),
    /// A new join code while hosting: the old one stops working.
    NewCode,
    Quit,
}

pub struct Engine {
    shared: Arc<Mutex<Status>>,
    commands: Sender<Command>,
    worker: Option<JoinHandle<()>>,
}

impl Engine {
    /// Starts the work in its own thread. `notify` is called (from that thread) whenever the
    /// status changes.
    pub fn start(mode: Mode, notify: Box<dyn Fn() + Send>) -> Engine {
        let net = Net::new(mode.clone());
        let shared = Arc::new(Mutex::new(Status {
            phase: Phase::Starting,
            mode,
            net: net.status(),
            server: net.describe(),
            status_page: None,
            server_log: None,
            games: Vec::new(),
            chat: Vec::new(),
            notice: None,
            toasts: VecDeque::new(),
        }));
        let (tx, rx) = mpsc::channel();
        let worker = Worker {
            net,
            route: Route::default(),
            route_key: None,
            route_failed: None,
            shared: shared.clone(),
            notify,
            commands: rx,
            driverless_since: None,
            memstick: None,
            rooms_checked: None,
            rooms_fetch: None,
            players: None,
            presence: Presence::new(system::hub_dir()),
            quit: false,
        };
        let worker = thread::spawn(move || worker.run());
        Engine { shared, commands: tx, worker: Some(worker) }
    }

    /// The status now; the toasts move to the caller.
    pub fn poll(&self) -> Status {
        let mut s = self.shared.lock().unwrap();
        let copy = s.clone();
        s.toasts.clear();
        copy
    }

    pub fn send(&self, c: Command) {
        let _ = self.commands.send(c);
    }

    /// Ends the session (telling the PSP, if one is connected) and the game server. Waits up
    /// to two seconds: a driver setup still waiting for Windows is left behind.
    pub fn stop(mut self) {
        let _ = self.commands.send(Command::Quit);
        if let Some(w) = self.worker.take() {
            let deadline = Instant::now() + Duration::from_secs(2);
            while !w.is_finished() && Instant::now() < deadline {
                thread::sleep(Duration::from_millis(20));
            }
            if w.is_finished() {
                let _ = w.join();
            }
        }
    }
}

/// A look at the status page under way: where, and what it found once done.
type RoomsFetch = (SocketAddr, Arc<Mutex<Option<Result<Vec<Game>>>>>);

struct Worker {
    net: Net,
    /// Where the PSP's connections go (the relay reads it for each new connection).
    route: Route,
    /// What the route was made from, and when making it last failed.
    route_key: Option<String>,
    route_failed: Option<Instant>,
    shared: Arc<Mutex<Status>>,
    notify: Box<dyn Fn() + Send>,
    commands: Receiver<Command>,
    driverless_since: Option<Instant>,
    /// The memory stick as last read, and when.
    memstick: Option<(Memstick, Instant)>,
    rooms_checked: Option<Instant>,
    rooms_fetch: Option<RoomsFetch>,
    /// Players (game, name) at the last look, for "joined" and "left" messages (None: not known).
    players: Option<BTreeSet<(String, String)>>,
    /// The file that tells the Raven Suite hub which game the PSP plays.
    presence: Presence,
    quit: bool,
}

const TICK: Duration = Duration::from_millis(300);
const MEMSTICK_RECHECK: Duration = Duration::from_secs(2);
const ROOMS_RECHECK: Duration = Duration::from_secs(2);
const ROUTE_RETRY: Duration = Duration::from_secs(5);
/// How many lines of the chat are kept for the window.
const CHAT_KEPT: usize = 200;

fn kb(bytes: u64) -> String {
    format!("{} KB", bytes.div_ceil(1024))
}

impl Worker {
    fn run(mut self) {
        say(&format!("{}  PSP-Connect {} started; game server: {}", local_time(), env!("CARGO_PKG_VERSION"), self.net.describe()));
        while !self.quit {
            if self.net_ok() {
                self.poll_rooms();
                self.look_for_psp();
            }
            if !self.quit {
                self.wait(TICK);
            }
        }
        // (a session took the hub's file away as it ended; this is for when that did not work)
        self.presence.clear();
        // Stops the game server and hosting, and closes the router's port.
        drop(self.net);
        say(&format!("{}  PSP-Connect closed.", local_time()));
    }

    fn update(&self, f: impl FnOnce(&mut Status) -> bool) {
        let changed = f(&mut self.shared.lock().unwrap());
        if changed {
            (self.notify)();
        }
    }

    fn set_phase(&self, phase: Phase) {
        self.update(|s| {
            if s.phase == phase {
                return false;
            }
            s.phase = phase;
            true
        });
    }

    fn phase(&self) -> Phase {
        self.shared.lock().unwrap().phase.clone()
    }

    fn toast(&self, text: impl Into<String>) {
        let text = text.into();
        self.update(|s| {
            s.toasts.push_back(text);
            true
        });
    }

    fn set_notice(&self, notice: Option<String>) {
        if let Some(n) = &notice {
            say(&format!("{}  {n}", local_time()));
        }
        self.update(|s| {
            if s.notice == notice {
                return false;
            }
            s.notice = notice;
            true
        });
    }

    /// Waits for `time`, doing any commands that arrive.
    fn wait(&mut self, time: Duration) {
        let deadline = Instant::now() + time;
        while !self.quit {
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                break;
            }
            match self.commands.recv_timeout(left) {
                Ok(c) => self.command(c),
                Err(RecvTimeoutError::Timeout) => break,
                Err(RecvTimeoutError::Disconnected) => self.quit = true,
            }
        }
    }

    fn command(&mut self, c: Command) {
        match c {
            Command::Quit => self.quit = true,
            Command::Retry => self.net.retry(),
            Command::SetMode(mode) => {
                if &mode != self.net.mode() {
                    say(&format!("{}  Mode: {}", local_time(), describe_mode(&mode)));
                    if let Err(e) = net::save_mode(&mode) {
                        say(&format!("  could not save the settings: {e}"));
                    }
                    self.net.set_mode(mode);
                    self.route_failed = None;
                    self.set_notice(None);
                }
            }
            Command::NewCode => self.net.new_code(),
            Command::SetUpPsp => {
                if let Phase::MemoryStick(m) = self.phase() {
                    self.set_up_psp(&m);
                }
            }
            Command::GiveUsbBack => {
                if let Phase::MemoryStick(m) = self.phase() {
                    self.give_usb_back(&m);
                }
            }
            Command::InstallDriver => {
                if let Phase::DriverNeeded { pid, .. } = self.phase() {
                    self.install_driver(pid);
                }
            }
        }
    }

    // ---- game server, hosting and joining ----------------------------------------------

    /// Whether the mode's game server (or tunnel) is up, starting what it needs.
    fn net_ok(&mut self) -> bool {
        let ok = self.net.ensure();
        let (log, toasts) = self.net.take_news();
        for l in log {
            say(&format!("{}  {l}", local_time()));
        }
        for t in toasts {
            self.toast(t);
        }
        if let Some(fresh) = self.net.take_restart() {
            self.players = if fresh { Some(BTreeSet::new()) } else { None };
            self.rooms_fetch = None;
            self.rooms_checked = None;
        }
        self.refresh_route();
        let mode = self.net.mode().clone();
        let net = self.net.status();
        let server = self.net.describe();
        let page = self.net.status_addr().map(|a| format!("http://{a}/"));
        if page.is_none() {
            self.players = None;
        }
        let log = self.net.server_log();
        self.update(|s| {
            let mut changed = false;
            if s.mode != mode {
                s.mode = mode;
                changed = true;
            }
            if s.net != net {
                s.net = net;
                changed = true;
            }
            if s.server != server || s.status_page != page || s.server_log != log {
                if page.is_none() {
                    s.games.clear();
                }
                (s.server, s.status_page, s.server_log) = (server, page, log);
                changed = true;
            }
            changed
        });
        if !ok {
            if let Some(p) = self.net.problem() {
                self.set_phase(Phase::Problem(p.clone()));
            }
        }
        ok
    }

    /// Points the PSP's connections at the mode's game server.
    fn refresh_route(&mut self) {
        let target = self.net.target();
        let key = target.as_ref().map(|t| format!("{t:?}"));
        if key == self.route_key {
            return;
        }
        if self.route_failed.is_some_and(|t| t.elapsed() < ROUTE_RETRY) {
            return;
        }
        let addrs = match &target {
            None => None,
            Some(t) => match t.addrs() {
                Ok(a) => Some(a),
                Err(e) => {
                    self.route_failed = Some(Instant::now());
                    self.set_notice(Some(format!("The game server was not found: {e:#}")));
                    *self.route.lock().unwrap() = None;
                    return;
                }
            },
        };
        self.route_failed = None;
        self.route_key = key;
        *self.route.lock().unwrap() = addrs;
    }

    /// Who is playing, from the game server's status page (looked at in the background, as
    /// the host's is across the internet); toasts for players who come and go.
    fn poll_rooms(&mut self) {
        if let Some((addr, slot)) = &self.rooms_fetch {
            let Some(result) = slot.lock().unwrap().take() else { return };
            let addr = *addr;
            self.rooms_fetch = None;
            if let (Ok(games), true) = (result, self.net.status_addr() == Some(addr)) {
                self.show_games(games);
            }
        }
        let Some(addr) = self.net.status_addr() else { return };
        if self.rooms_checked.is_some_and(|t| t.elapsed() < ROOMS_RECHECK) {
            return;
        }
        self.rooms_checked = Some(Instant::now());
        let slot = Arc::new(Mutex::new(None));
        self.rooms_fetch = Some((addr, slot.clone()));
        thread::spawn(move || {
            let result = fetch_games(addr);
            *slot.lock().unwrap() = Some(result);
        });
    }

    fn show_games(&mut self, games: Vec<Game>) {
        let now: BTreeSet<(String, String)> = games
            .iter()
            .flat_map(|g| g.rooms.iter().flat_map(move |r| r.players.iter().map(move |p| (g.name.clone(), p.clone()))))
            .collect();
        if let Some(before) = &self.players {
            for (game, name) in now.difference(before) {
                say(&format!("{}  {name} joined {game}", local_time()));
                self.toast(format!("{name} joined"));
            }
            for (game, name) in before.difference(&now) {
                say(&format!("{}  {name} left {game}", local_time()));
                self.toast(format!("{name} left"));
            }
        }
        self.players = Some(now);
        self.update(|s| {
            if s.games == games {
                return false;
            }
            s.games = games;
            true
        });
    }

    // ---- the PSP -------------------------------------------------------------------

    fn look_for_psp(&mut self) {
        match psp::find() {
            Some(Seen::Listed(info)) if usb::has_winusb(&info) => {
                self.driverless_since = None;
                self.memstick = None;
                self.session(&info);
            }
            Some(Seen::Listed(info)) => {
                // Linux lets this user open the device a moment after it appears, if a rule says so.
                if cfg!(target_os = "linux") && self.driverless_since.get_or_insert_with(Instant::now).elapsed() < usb::ACCESS_GRACE {
                    self.set_phase(Phase::DriverLoading);
                    return;
                }
                let current = usb::driver_name(&info).unwrap_or_else(|| "none".into());
                self.set_phase(Phase::DriverNeeded { pid: info.product_id(), current });
            }
            Some(Seen::NoDriver(c)) => {
                let since = *self.driverless_since.get_or_insert_with(Instant::now);
                if since.elapsed() < DRIVER_GRACE {
                    self.set_phase(Phase::DriverLoading);
                } else {
                    let current = c.service.clone().unwrap_or_else(|| "none".into());
                    self.set_phase(Phase::DriverNeeded { pid: c.pid, current });
                }
            }
            None => {
                self.driverless_since = None;
                let usb_mode = usb::psp_in_mass_storage_mode(&psp::list_devices());
                if !usb_mode {
                    self.memstick = None;
                    self.set_phase(Phase::Waiting { usb_mode: false });
                    return;
                }
                if self.memstick.as_ref().is_none_or(|(_, t)| t.elapsed() >= MEMSTICK_RECHECK) {
                    self.read_memstick();
                }
                match &self.memstick {
                    Some((m, _)) => self.set_phase(Phase::MemoryStick(m.clone())),
                    None => self.set_phase(Phase::Waiting { usb_mode: true }),
                }
            }
        }
    }

    fn read_memstick(&mut self) {
        let drives = setup::find_psp_drives();
        // An ARK-4 memory stick first, if there are several drives with a PSP folder.
        let drive = drives.iter().find(|d| d.ark4).or(drives.first());
        self.memstick = drive.map(|d| (Memstick::read(d), Instant::now()));
    }

    fn busy(&self, title: &str, detail: &str) {
        self.set_phase(Phase::Busy { title: title.into(), detail: detail.into() });
    }

    fn set_up_psp(&mut self, m: &Memstick) {
        let drive = m.drive();
        let mut problems = Vec::new();
        say(&format!("{}  Setting up the PSP at {}", local_time(), m.root.display()));
        if m.embedded && m.files != AppStatus::UpToDate {
            self.busy("Copying PSP-Connect to the PSP\u{2026}", "Leave the PSP in USB mode until this is done.");
            if !m.replaced.is_empty() {
                say(&format!("  replacing: {}", m.replaced.join(", ")));
            }
            match setup::install_memstick_files(&drive) {
                Ok(()) => say("  files copied"),
                Err(e) => problems.push(format!("copying the files: {e}")),
            }
        }
        if problems.is_empty() && m.plugin != PluginState::Enabled {
            match setup::enable_plugin(&drive) {
                Ok(txt) => say(&format!("  plugin turned on in {}", txt.display())),
                Err(e) => problems.push(format!("turning the plugin on: {e}")),
            }
        }
        for c in setup::find_usb_conflicts(&drive) {
            match setup::disable_plugin(&c) {
                Ok(backup) => say(&format!("  turned off {} in {} (backup: {})", c.line.path, c.plugins_txt.display(), backup.display())),
                Err(e) => problems.push(format!("turning off {}: {e}", setup::plugin_file_name(&c.line.path))),
            }
        }
        match setup::restore_shared_plugins(&drive) {
            Ok(names) if !names.is_empty() => say(&format!("  turned back on (shares the USB port): {}", names.join(", "))),
            Ok(_) => {}
            Err(e) => problems.push(format!("turning {} back on: {e}", m.rejoin.join(", "))),
        }
        self.read_memstick();
        if problems.is_empty() {
            self.set_notice(None);
            self.toast("The PSP is set up");
        } else {
            self.set_notice(Some(format!("Setting up the PSP did not finish: {}", problems.join("; "))));
        }
        self.after_change();
    }

    fn give_usb_back(&mut self, m: &Memstick) {
        say(&format!("{}  Giving the USB port back on the PSP at {}", local_time(), m.root.display()));
        match setup::hand_usb_back(&m.drive()) {
            Ok(names) => {
                say(&format!("  PSP-Connect's plugin off; turned back on: {}", if names.is_empty() { "nothing".to_string() } else { names.join(", ") }));
                self.toast(if names.is_empty() {
                    "PSP-Connect's plugin is off".to_string()
                } else {
                    format!("{} is back on", names.join(", "))
                });
                self.set_notice(None);
            }
            Err(e) => self.set_notice(Some(format!("Could not change PLUGINS.TXT: {e}"))),
        }
        self.read_memstick();
        self.after_change();
    }

    fn after_change(&self) {
        if let Some((m, _)) = &self.memstick {
            self.set_phase(Phase::MemoryStick(m.clone()));
        } else {
            self.set_phase(Phase::Waiting { usb_mode: true });
        }
    }

    fn install_driver(&mut self, pid: u16) {
        let words = usb_setup_words(Os::current());
        self.busy(words.busy.0, words.busy.1);
        if cfg!(target_os = "linux") {
            say(&format!("{}  Installing the udev rule for the PSP ({})", local_time(), usb::UDEV_RULES_PATH));
        } else {
            say(&format!("{}  Setting up WinUSB for the PSP ({:04X})", local_time(), pid));
        }
        let result = psp::setup_usb(pid).and_then(|msg| {
            say(&format!("  {msg}"));
            psp::wait_for_winusb()
        });
        match result {
            Ok(_) => {
                self.set_notice(None);
                self.toast(words.done);
            }
            Err(e) => self.set_notice(Some(format!("{}: {e:#}. To do it by hand: {}", words.failed, words.by_hand))),
        }
        // Look again now (a fresh grace period for Windows to load the driver).
        self.driverless_since = None;
        self.set_phase(Phase::DriverLoading);
    }

    /// One PSP connection: handshake, then relay until the link ends.
    fn session(&mut self, info: &DeviceInfo) {
        self.set_phase(Phase::Connecting);
        // The lobby's chat, read along from the PSP's lobby connection
        let (chat_tx, chat_rx) = mpsc::channel();
        let (game_tx, game_rx) = mpsc::channel();
        let started = (|| -> Result<_> {
            let mut link = UsbLink::open(info)?;
            let hello = psp::hello(&mut link)?;
            let tap = chat::Reader::new(chat_tx).with_game(game_tx).into_tap(LOBBY_PORT);
            let relay = Relay::start(link, route_resolver(self.route.clone()), Some(tap))?;
            Ok((hello, relay))
        })();
        let (hello, relay) = match started {
            Ok(x) => x,
            Err(e) => {
                self.set_notice(Some(format!("Could not connect to the PSP: {e:#}")));
                self.set_phase(Phase::Waiting { usb_mode: false });
                // The device may still be there for a moment: don't spin on it.
                self.wait(Duration::from_secs(2));
                return;
            }
        };
        let mut s = Session {
            since: Instant::now(),
            usb_speed: psp::speed_name(hello.speed),
            psp_build: hello.build.clone(),
            lobby: false,
            game_connections: 0,
            refused: 0,
            bytes_to_psp: 0,
            bytes_from_psp: 0,
            product: None,
        };
        say(&format!("{}  PSP connected ({}, {}).", local_time(), s.usb_speed, s.psp_build));
        self.set_notice(None);
        self.toast("PSP connected");
        // (the PSP's own chat starts empty with each game, too)
        self.update(|st| {
            let had = !st.chat.is_empty();
            st.chat.clear();
            had
        });
        self.set_phase(Phase::Connected(s.clone()));

        let mut shown = None;
        while !relay.link_down() && !self.quit {
            self.wait(Duration::from_millis(250));
            if self.quit || !self.net_ok() {
                break;
            }
            let st = relay.stats();
            s.lobby = st.open.get(&LOBBY_PORT).copied().unwrap_or(0) > 0;
            s.game_connections = st.open.get(&RELAY_PORT).copied().unwrap_or(0);
            s.refused = st.open_failures;
            s.bytes_to_psp = st.bytes_to_psp;
            s.bytes_from_psp = st.bytes_from_psp;
            if let Some(product) = game_rx.try_iter().last() {
                s.product = Some(product);
            }
            let now = (s.lobby, s.game_connections, s.refused);
            if shown != Some(now) {
                say(&format!("{}  lobby: {}, game connections: {}, refused: {}", local_time(),
                             if s.lobby { "connected" } else { "not connected" }, s.game_connections, s.refused));
                shown = Some(now);
            }
            self.set_phase(Phase::Connected(s.clone()));
            let said: Vec<chat::Line> = chat_rx.try_iter().collect();
            if !said.is_empty() {
                self.update(|st| {
                    st.chat.extend(said);
                    let over = st.chat.len().saturating_sub(CHAT_KEPT);
                    st.chat.drain(..over);
                    true
                });
            }
            self.poll_rooms();
            self.tell_hub(s.product.as_deref());
        }
        // The hub first: no game is played any more, and ending the relay waits for its threads.
        self.presence.clear();
        let st = relay.stats();
        relay.stop();
        say(&format!("{}  PSP disconnected after {} min ({} to the PSP, {} from it).", local_time(),
                     s.since.elapsed().as_secs() / 60, kb(st.bytes_to_psp), kb(st.bytes_from_psp)));
        if !self.quit {
            self.toast("PSP disconnected");
            self.set_phase(Phase::Waiting { usb_mode: false });
            self.wait(Duration::from_secs(2));
        }
    }

    /// Tells the Raven Suite hub which game the PSP plays, for Discord (see [`crate::presence`]):
    /// the product code it logged in with, and the game's name once the game server lists it.
    fn tell_hub(&mut self, product: Option<&str>) {
        let title = product.and_then(|p| presence::title(&self.shared.lock().unwrap().games, p));
        self.presence.show(product, title.as_deref(), system::now());
    }
}

/// The mode, for the log.
fn describe_mode(m: &Mode) -> String {
    match m {
        Mode::Local => "play on this PC only".into(),
        Mode::Host { upnp: true } => "host friends (UPnP allowed)".into(),
        Mode::Host { upnp: false } => "host friends (UPnP not allowed)".into(),
        Mode::Join(code) => format!("join with code {code}"),
        Mode::Remote(h) => format!("game server {h}"),
    }
}

// ---- the server's status page -----------------------------------------------------------

/// Who is playing on a game server, from its status page (`/data.json`) at `addr` on this PC
/// (the bundled server's, or the host's through the tunnel).
pub fn fetch_games(addr: SocketAddr) -> Result<Vec<Game>> {
    let mut s = TcpStream::connect_timeout(&addr, Duration::from_millis(500))?;
    s.set_read_timeout(Some(Duration::from_secs(4)))?;
    s.set_write_timeout(Some(Duration::from_secs(4)))?;
    s.write_all(b"GET /data.json HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n\r\n")?;
    let mut reply = Vec::new();
    s.read_to_end(&mut reply)?;
    let reply = String::from_utf8_lossy(&reply);
    let (head, body) = reply.split_once("\r\n\r\n").context("no HTTP reply")?;
    if !head.starts_with("HTTP/1.1 200") && !head.starts_with("HTTP/1.0 200") {
        anyhow::bail!("status page: {}", head.lines().next().unwrap_or(""));
    }
    parse_games(body)
}

fn count(v: &serde_json::Value) -> u32 {
    v.as_u64().or_else(|| v.as_str().and_then(|s| s.parse().ok())).unwrap_or(0) as u32
}

/// Reads aemu_postoffice's `data.json`. Rooms are its groups; players in a game's lobby (not
/// in a room) are only counted.
pub fn parse_games(json: &str) -> Result<Vec<Game>> {
    let v: serde_json::Value = serde_json::from_str(json)?;
    let mut games = Vec::new();
    for g in v["games"].as_array().into_iter().flatten() {
        let rooms = g["groups"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|r| Room {
                name: r["name"].as_str().unwrap_or("").to_string(),
                players: r["users"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|u| u["name"].as_str().map(str::to_string))
                    .collect(),
            })
            .collect();
        games.push(Game {
            name: g["name"].as_str().unwrap_or("?").to_string(),
            ids: g["game_ids"].as_array().into_iter().flatten().filter_map(|i| i.as_str().map(str::to_string)).collect(),
            players: count(&g["usercount"]),
            rooms,
        });
    }
    Ok(games)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_status_page() {
        let json = r#"{"games":[
            {"game_ids":["NPJH50355","ULUS10579"],"name":"BlazBlue: Continuum Shift II","usercount":3,
             "groups":[{"name":"PSPCROOM","channel":1,"usercount":2,
                        "users":[{"name":"MAHIR","pdp_ports":[1],"ptp_ports":[]},{"name":"PPSSPP","pdp_ports":[],"ptp_ports":[]}]}]},
            {"game_ids":["ULES00982"],"name":"ULES00982","usercount":"1","groups":[]}
        ]}"#;
        let games = parse_games(json).unwrap();
        assert_eq!(games.len(), 2);
        assert_eq!(games[0].name, "BlazBlue: Continuum Shift II");
        assert_eq!(games[0].players, 3);
        assert_eq!(games[0].ids, ["NPJH50355", "ULUS10579"]);
        assert_eq!(games[0].rooms, vec![Room { name: "PSPCROOM".into(), players: vec!["MAHIR".into(), "PPSSPP".into()] }]);
        assert_eq!(games[1].players, 1);
        assert!(games[1].rooms.is_empty());
        assert!(parse_games(r#"{"games":[]}"#).unwrap().is_empty());
        assert!(parse_games("{").is_err());
    }
}
