//! What the window says in each state: text only, so it is the same everywhere and testable.

use pspconnect::engine::{Memstick, Phase, Session, Status};
use pspconnect::setup::{AppStatus, PluginState};

/// What the blue button does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    SetUpPsp,
    InstallDriver,
    RetryServer,
}

/// A status screen: title, explanation, and at most one action.
#[derive(Debug, Clone, PartialEq)]
pub struct Card {
    pub title: String,
    pub body: String,
    pub action: Option<(&'static str, Action)>,
}

impl Card {
    fn new(title: &str, body: &str) -> Card {
        Card { title: title.into(), body: body.into(), action: None }
    }

    fn with(mut self, label: &'static str, action: Action) -> Card {
        self.action = Some((label, action));
        self
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Dot {
    /// Connected.
    Green,
    /// Nothing to do but wait.
    Grey,
    /// Something needs the user, or is under way.
    Amber,
}

pub fn dot(phase: &Phase) -> Dot {
    match phase {
        Phase::Connected(_) => Dot::Green,
        Phase::Waiting { usb_mode: false } | Phase::Starting => Dot::Grey,
        _ => Dot::Amber,
    }
}

pub fn plural(n: u64, one: &str, many: &str) -> String {
    format!("{n} {}", if n == 1 { one } else { many })
}

const SEP: &str = "   \u{00B7}   ";

/// The short line in the top bar.
pub fn bar_text(st: &Status) -> String {
    match &st.phase {
        Phase::Starting => "Starting".into(),
        Phase::ServerProblem(_) => "Game server stopped".into(),
        Phase::Waiting { usb_mode: false } => "No PSP".into(),
        Phase::Waiting { usb_mode: true } | Phase::MemoryStick(_) => "PSP in USB mode".into(),
        Phase::DriverLoading => "PSP found".into(),
        Phase::DriverNeeded { .. } => "Driver missing".into(),
        Phase::Busy { .. } => "Working".into(),
        Phase::Connecting => "Connecting".into(),
        Phase::Connected(s) => {
            let mut t = String::from("PSP connected");
            t += SEP;
            t += if s.lobby { "in the lobby" } else { "not in the lobby" };
            if s.game_connections > 0 {
                t += SEP;
                t += &plural(s.game_connections as u64, "game connection", "game connections");
            }
            let min = s.since.elapsed().as_secs() / 60;
            if min > 0 {
                t += SEP;
                t += &format!("{min} min");
            }
            t
        }
    }
}

/// The first line of an error as a sentence (the rest, such as the server's log, is in the log file).
fn first_sentence(e: &str) -> String {
    let line = e.lines().next().unwrap_or(e).trim();
    let mut chars = line.chars();
    let mut s: String = chars.next().map(|c| c.to_uppercase().chain(chars).collect()).unwrap_or_default();
    if !s.ends_with(['.', '?', '!']) {
        s.push('.');
    }
    s
}

fn memstick_card(m: &Memstick) -> Card {
    if !m.embedded {
        return Card::new("PSP is in USB mode", "This build of PSP-Connect has no PSP files built in.");
    }
    if m.ready() {
        return Card::new(
            "This PSP is ready",
            "Press \u{25CB} on the PSP to leave USB mode, then start a UMD or ISO game.\n\
             It connects to PSP-Connect by itself.",
        );
    }
    let title = if m.files == AppStatus::Missing {
        "PSP-Connect is not on this PSP yet"
    } else if m.files == AppStatus::Outdated {
        "PSP-Connect on this PSP needs updating"
    } else if m.plugin != PluginState::Enabled {
        "PSP-Connect's plugin is switched off"
    } else {
        "Another plugin is using the PSP's USB port"
    };
    let mut steps = Vec::new();
    match m.files {
        AppStatus::Missing => steps.push("Copies PSP-Connect's game plugin and aemu's ad hoc modules to the memory stick".to_string()),
        AppStatus::Outdated => steps.push(format!(
            "Replaces {} of its files on the memory stick with this version's",
            m.replaced.len().max(1)
        )),
        AppStatus::UpToDate => {}
    }
    if m.plugin != PluginState::Enabled {
        steps.push("Switches the plugin on for UMD and ISO games".into());
    }
    if !m.conflicts.is_empty() {
        steps.push(format!(
            "Switches off {}, which also {} the USB port (the menu switches {} back on)",
            m.conflicts.join(", "),
            if m.conflicts.len() == 1 { "uses" } else { "use" },
            if m.conflicts.len() == 1 { "it" } else { "them" },
        ));
    }
    let mut body: String = steps.iter().map(|s| format!("\u{2022} {s}\n")).collect();
    body += "\nPLUGINS.TXT is backed up first.";
    if !m.ark4 {
        body += "\nARK-4 was not found on this memory stick: PSP-Connect's plugin needs it.";
    }
    let label = if m.files == AppStatus::Outdated && m.plugin == PluginState::Enabled && m.conflicts.is_empty() {
        "Update PSP"
    } else {
        "Set up PSP"
    };
    Card::new(title, &body).with(label, Action::SetUpPsp)
}

/// The status screen, or None while connected (the window shows the players instead).
pub fn card(st: &Status) -> Option<Card> {
    Some(match &st.phase {
        Phase::Starting => Card::new("Starting the game server\u{2026}", ""),
        Phase::ServerProblem(e) => Card::new(
            "The game server is not running",
            &format!("{}\nDetails are in the log (right-click \u{2192} Open log folder).", first_sentence(e)),
        )
        .with("Try again", Action::RetryServer),
        Phase::Waiting { usb_mode: false } => Card::new(
            "Waiting for your PSP",
            "Connect the PSP to this PC with a USB cable and start a UMD or ISO game.\n\
             PSP-Connect connects to it by itself.\n\n\
             First time? Put the PSP in USB mode (Settings \u{2192} USB Connection) to set it up.",
        ),
        Phase::Waiting { usb_mode: true } => {
            Card::new("PSP is in USB mode", "Waiting for its memory stick to show up in Windows\u{2026}")
        }
        Phase::MemoryStick(m) => memstick_card(m),
        Phase::DriverLoading => Card::new("PSP found", "Waiting for Windows to load its USB driver\u{2026}"),
        Phase::DriverNeeded { .. } => Card::new(
            "PSP found, but Windows has no driver for it yet",
            "PSP-Connect can set up WinUSB, the USB driver that comes with Windows.\n\
             Nothing is downloaded. Windows will ask for permission first.",
        )
        .with("Set up driver", Action::InstallDriver),
        Phase::Busy { title, detail } => Card::new(title, detail),
        Phase::Connecting => Card::new("Connecting\u{2026}", ""),
        Phase::Connected(_) => return None,
    })
}

/// Title and line under it while connected.
pub fn connected_text(s: &Session) -> (String, String) {
    let body = if s.game_connections > 0 {
        "Playing. Keep the cable connected until you leave multiplayer."
    } else if s.lobby {
        "The game is in the ad hoc lobby. Players on the server are listed below."
    } else {
        "Open ad hoc multiplayer in the game to join the lobby."
    };
    let mut body = body.to_string();
    if s.refused > 0 {
        body += &format!("\n{} refused by the game server.", plural(s.refused, "connection was", "connections were"));
    }
    ("PSP connected".into(), body)
}

/// One line of the players list.
#[derive(Debug, Clone, PartialEq)]
pub enum Row {
    /// Game name, and how many play it.
    Game(String, String),
    /// Room name, and who is in it.
    Room(String, String),
    /// Players in the game's lobby (not in a room).
    Lobby(String),
    /// Nothing to list.
    Note(String),
}

/// Who is playing on the server, for the connected screen. Empty if the server has no
/// status page this app reads (another server).
pub fn rows(st: &Status) -> Vec<Row> {
    if st.status_page.is_none() {
        return Vec::new();
    }
    if st.games.is_empty() {
        return vec![Row::Note("No one is playing on the game server yet.".into())];
    }
    let mut rows = Vec::new();
    for g in &st.games {
        rows.push(Row::Game(g.name.clone(), plural(g.players as u64, "player", "players")));
        let mut in_rooms = 0;
        for r in &g.rooms {
            in_rooms += r.players.len() as u32;
            let name = if r.name.trim().is_empty() { "Room".to_string() } else { r.name.clone() };
            rows.push(Row::Room(name, r.players.join(", ")));
        }
        if g.players > in_rooms {
            rows.push(Row::Lobby(format!("{} in the lobby", g.players - in_rooms)));
        }
    }
    rows
}

#[cfg(test)]
mod tests {
    use super::*;
    use pspconnect::engine::{Game, Room};
    use std::collections::VecDeque;
    use std::path::PathBuf;
    use std::time::Instant;

    fn status(phase: Phase) -> Status {
        Status {
            phase,
            server: "this PC".into(),
            status_page: Some("http://127.0.0.1:8888/".into()),
            server_log: None,
            games: Vec::new(),
            notice: None,
            toasts: VecDeque::new(),
        }
    }

    fn stick(files: AppStatus, plugin: PluginState, conflicts: &[&str]) -> Memstick {
        Memstick {
            root: PathBuf::from("E:\\"),
            ark4: true,
            embedded: true,
            files,
            replaced: Vec::new(),
            plugin,
            conflicts: conflicts.iter().map(|s| s.to_string()).collect(),
            restorable: Vec::new(),
        }
    }

    #[test]
    fn memory_stick_cards_say_what_set_up_does() {
        let c = card(&status(Phase::MemoryStick(stick(AppStatus::Missing, PluginState::Missing, &["psp-projector.prx"])))).unwrap();
        assert_eq!(c.title, "PSP-Connect is not on this PSP yet");
        assert!(c.body.contains("Copies") && c.body.contains("Switches the plugin on") && c.body.contains("psp-projector.prx"));
        assert_eq!(c.action, Some(("Set up PSP", Action::SetUpPsp)));

        let c = card(&status(Phase::MemoryStick(stick(AppStatus::Outdated, PluginState::Enabled, &[])))).unwrap();
        assert_eq!(c.action.unwrap().0, "Update PSP");

        let c = card(&status(Phase::MemoryStick(stick(AppStatus::UpToDate, PluginState::Enabled, &[])))).unwrap();
        assert_eq!(c.title, "This PSP is ready");
        assert!(c.action.is_none());
    }

    #[test]
    fn connected_screen_lists_players() {
        let s = Session {
            since: Instant::now(),
            usb_speed: "high speed",
            psp_build: "x".into(),
            lobby: true,
            game_connections: 2,
            refused: 0,
            bytes_to_psp: 0,
            bytes_from_psp: 0,
        };
        let mut st = status(Phase::Connected(s.clone()));
        assert!(card(&st).is_none());
        assert_eq!(dot(&st.phase), Dot::Green);
        assert_eq!(bar_text(&st), "PSP connected   \u{00B7}   in the lobby   \u{00B7}   2 game connections");
        assert_eq!(rows(&st), vec![Row::Note("No one is playing on the game server yet.".into())]);
        st.games = vec![Game {
            name: "BlazBlue: Continuum Shift II".into(),
            players: 3,
            rooms: vec![Room { name: "PSPCROOM".into(), players: vec!["MAHIR".into(), "PPSSPP".into()] }],
        }];
        assert_eq!(
            rows(&st),
            vec![
                Row::Game("BlazBlue: Continuum Shift II".into(), "3 players".into()),
                Row::Room("PSPCROOM".into(), "MAHIR, PPSSPP".into()),
                Row::Lobby("1 in the lobby".into()),
            ]
        );
        st.status_page = None;
        assert!(rows(&st).is_empty());
        assert!(connected_text(&s).1.starts_with("Playing"));
    }

    #[test]
    fn server_problem_shows_the_first_line() {
        let c = card(&status(Phase::ServerProblem("port 27312 on this PC is already in use\nmore".into()))).unwrap();
        assert!(c.body.starts_with("Port 27312 on this PC is already in use.\n"));
        assert_eq!(c.action, Some(("Try again", Action::RetryServer)));
    }
}
