//! What the window says in each state: text only, so it is the same in the Windows window
//! (src/bin/window) and the one for Linux and macOS (desktop/), and testable. The few lines
//! that name the system are given for each (`card_on`, `bar_text_on`).

use serde::Serialize;

use crate::chat::Who;
use crate::engine::{Memstick, Phase, Session, Status};
use crate::net::{Mode, NetStatus};
use crate::setup::{AppStatus, PluginState};
use crate::system::Os;

/// What the blue button does.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub enum Action {
    SetUpPsp,
    InstallDriver,
    Retry,
    /// Asks for a join code.
    EnterCode,
}

/// A status screen: title, explanation, and at most one action.
#[derive(Debug, Clone, PartialEq, Serialize)]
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

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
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
    bar_text_on(st, Os::current())
}

/// [`bar_text`] as the window for `os` says it.
pub fn bar_text_on(st: &Status, os: Os) -> String {
    match &st.phase {
        Phase::Starting => "Starting".into(),
        Phase::Problem(p) => p.title.clone(),
        Phase::Waiting { usb_mode: false } => "No PSP".into(),
        Phase::Waiting { usb_mode: true } | Phase::MemoryStick(_) => "PSP in USB mode".into(),
        Phase::DriverLoading => "PSP found".into(),
        Phase::DriverNeeded { .. } if os == Os::Linux => "No USB access".into(),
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

fn memstick_card(m: &Memstick, os: Os) -> Card {
    if !m.embedded {
        return Card::new("PSP is in USB mode", "This build of PSP-Connect has no PSP files built in.");
    }
    if m.ready() {
        return Card::new(
            "This PSP is ready",
            match os {
                Os::Windows => {
                    "Press \u{25CB} on the PSP to leave USB mode, then start a UMD or ISO game.\n\
                     It connects to PSP-Connect by itself."
                }
                // These hold back what they write until a drive is ejected.
                Os::Linux | Os::Macos => {
                    "Eject the memory stick on this computer, press \u{25CB} on the PSP to leave USB mode, \
                     then start a UMD or ISO game.\nIt connects to PSP-Connect by itself."
                }
            },
        );
    }
    let title = if m.files == AppStatus::Missing {
        "PSP-Connect is not on this PSP yet"
    } else if m.files == AppStatus::Outdated {
        "PSP-Connect on this PSP needs updating"
    } else if m.plugin != PluginState::Enabled {
        "PSP-Connect's plugin is switched off"
    } else if m.conflicts.is_empty() {
        "PSP-Connect works next to PSP-Projector now"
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
    if !m.rejoin.is_empty() {
        steps.push(format!(
            "Switches {} back on: both can use the USB port at the same time now",
            m.rejoin.join(", ")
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
    card_on(st, Os::current())
}

/// [`card`] as the window for `os` says it.
pub fn card_on(st: &Status, os: Os) -> Option<Card> {
    Some(match &st.phase {
        Phase::Starting => Card::new(
            if st.mode == Mode::Local || matches!(st.mode, Mode::Host { .. }) { "Starting the game server\u{2026}" } else { "Starting\u{2026}" },
            "",
        ),
        Phase::Problem(p) if p.needs_new_code => Card::new(&p.title, &first_sentence(&p.detail)).with("Enter a code", Action::EnterCode),
        Phase::Problem(p) => Card::new(
            &p.title,
            &format!("{}\nDetails are in the log (right-click \u{2192} Open log folder).", first_sentence(&p.detail)),
        )
        .with("Try again", Action::Retry),
        Phase::Waiting { usb_mode: false } => Card::new(
            "Waiting for your PSP",
            "Connect the PSP to this PC with a USB cable and start a UMD or ISO game.\n\
             PSP-Connect connects to it by itself.\n\n\
             First time? Put the PSP in USB mode (Settings \u{2192} USB Connection) to set it up.",
        ),
        Phase::Waiting { usb_mode: true } => Card::new(
            "PSP is in USB mode",
            match os {
                Os::Windows => "Waiting for its memory stick to show up in Windows\u{2026}",
                // (not every Linux desktop mounts a drive by itself)
                Os::Linux => {
                    "Waiting for its memory stick to be mounted\u{2026}\n\
                     If that does not happen by itself, open the memory stick in the file manager."
                }
                Os::Macos => "Waiting for its memory stick to show up in Finder\u{2026}",
            },
        ),
        Phase::MemoryStick(m) => memstick_card(m, os),
        Phase::DriverLoading => Card::new(
            "PSP found",
            match os {
                Os::Windows => "Waiting for Windows to load its USB driver\u{2026}",
                Os::Linux | Os::Macos => "Waiting for the system to let PSP-Connect use it\u{2026}",
            },
        ),
        Phase::DriverNeeded { .. } => match os {
            Os::Windows => Card::new(
                "PSP found, but Windows has no driver for it yet",
                "PSP-Connect can set up WinUSB, the USB driver that comes with Windows.\n\
                 Nothing is downloaded. Windows will ask for permission first.",
            )
            .with("Set up driver", Action::InstallDriver),
            Os::Linux => Card::new(
                "PSP found, but this user may not use it yet",
                "Linux lets only the administrator use a USB device until a rule says who else may.\n\
                 PSP-Connect can add that rule for PSPs. Nothing is downloaded. \
                 The system will ask for your password first.",
            )
            .with("Allow USB access", Action::InstallDriver),
            // (macOS asks for no driver and no rule, so this does not come up there)
            Os::Macos => Card::new("PSP found, but it cannot be used yet", "Unplug the PSP's cable and plug it in again."),
        },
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

/// What the menu calls [`Action::InstallDriver`], where the system has such a step.
pub fn driver_menu_label(os: Os) -> Option<&'static str> {
    match os {
        Os::Windows => Some("Set up USB driver"),
        Os::Linux => Some("Allow USB access"),
        Os::Macos => None,
    }
}

/// The panel at the bottom: hosting or joining.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub enum Footer {
    /// A quiet line.
    Hint(String),
    Panel {
        title: String,
        /// At the right of the title: friends, or ping.
        right: String,
        /// The join code, with a Copy button.
        code: Option<String>,
        lines: Vec<String>,
        warning: Option<String>,
    },
}

pub fn footer(st: &Status) -> Footer {
    match &st.net {
        NetStatus::Local => Footer::Hint(
            "Playing on this PC. To play with a friend over the internet, use Host or Join in the menu at the top right."
                .into(),
        ),
        NetStatus::Remote(h) => Footer::Hint(format!("Game server: {h}")),
        NetStatus::Hosting(h) => {
            let mut lines = Vec::new();
            if h.code.is_none() {
                lines.push("Getting your join code\u{2026}".to_string());
            } else if h.friends.is_empty() {
                lines.push("Send this code to your friend. They choose Join a game in PSP-Connect.".into());
            } else {
                lines.push(h.friends.iter().map(|(n, ms)| format!("{n}  {ms} ms")).collect::<Vec<_>>().join("      "));
            }
            Footer::Panel {
                title: "Hosting for friends".into(),
                right: if h.friends.is_empty() { String::new() } else { plural(h.friends.len() as u64, "friend", "friends") + " joined" },
                code: h.code.clone(),
                lines,
                warning: h.warning.clone(),
            }
        }
        NetStatus::Joining(j) => Footer::Panel {
            title: match &j.host {
                Some(h) => format!("Joined {h}'s game"),
                None if j.connecting => "Connecting to the host\u{2026}".into(),
                None => "Not connected to the host".into(),
            },
            right: j.ping.map(|ms| format!("{ms} ms")).unwrap_or_default(),
            code: None,
            lines: Vec::new(),
            warning: j.trouble.as_deref().map(first_sentence),
        },
    }
}

/// One line of the players list.
#[derive(Debug, Clone, PartialEq, Serialize)]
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

/// One line of the room's chat.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Said {
    pub name: String,
    pub text: String,
    /// Written on this PSP.
    pub own: bool,
}

/// The room's chat for the connected screen, oldest first.
pub fn chat(st: &Status) -> Vec<Said> {
    st.chat
        .iter()
        .map(|line| match &line.who {
            Who::Me => Said { name: "You".into(), text: line.text.clone(), own: true },
            Who::Player(name) => Said { name: name.clone(), text: line.text.clone(), own: false },
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::chat::Line;
    use crate::engine::{Game, Room};
    use crate::net::{Hosting, Joined, Problem};
    use std::collections::VecDeque;
    use std::path::PathBuf;
    use std::time::Instant;

    fn status(phase: Phase) -> Status {
        Status {
            phase,
            mode: Mode::Local,
            net: NetStatus::Local,
            server: "this PC".into(),
            status_page: Some("http://127.0.0.1:8888/".into()),
            server_log: None,
            games: Vec::new(),
            chat: Vec::new(),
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
            rejoin: Vec::new(),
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

    /// What names the system is said for each: nothing on Linux or macOS speaks of Windows,
    /// and Windows' own lines are as they were.
    #[test]
    fn each_system_has_its_own_words() {
        let phases = [
            Phase::Waiting { usb_mode: true },
            Phase::DriverLoading,
            Phase::DriverNeeded { pid: 0xC0DE, current: "none".into() },
            Phase::MemoryStick(stick(AppStatus::UpToDate, PluginState::Enabled, &[])),
        ];
        for phase in &phases {
            let st = status(phase.clone());
            for os in [Os::Linux, Os::Macos] {
                let c = card_on(&st, os).unwrap();
                let text = format!("{} {} {}", bar_text_on(&st, os), c.title, c.body);
                assert!(!text.contains("Windows") && !text.contains("WinUSB") && !text.contains("driver"), "{os:?}: {text}");
            }
        }
        let needed = status(Phase::DriverNeeded { pid: 0xC0DE, current: "none".into() });
        let c = card_on(&needed, Os::Windows).unwrap();
        assert_eq!(c.title, "PSP found, but Windows has no driver for it yet");
        assert_eq!(c.action, Some(("Set up driver", Action::InstallDriver)));
        assert_eq!(bar_text_on(&needed, Os::Windows), "Driver missing");
        let c = card_on(&needed, Os::Linux).unwrap();
        assert_eq!(c.action, Some(("Allow USB access", Action::InstallDriver)));
        assert!(c.body.contains("password"));
        assert_eq!(bar_text_on(&needed, Os::Linux), "No USB access");
        assert!(card_on(&needed, Os::Macos).unwrap().action.is_none());
        assert_eq!(driver_menu_label(Os::Windows), Some("Set up USB driver"));
        assert_eq!(driver_menu_label(Os::Linux), Some("Allow USB access"));
        assert_eq!(driver_menu_label(Os::Macos), None);

        let usb = status(Phase::Waiting { usb_mode: true });
        assert_eq!(card_on(&usb, Os::Windows).unwrap().body, "Waiting for its memory stick to show up in Windows\u{2026}");
        assert!(card_on(&usb, Os::Linux).unwrap().body.contains("file manager"));
        assert!(card_on(&usb, Os::Macos).unwrap().body.contains("Finder"));
        let ready = status(Phase::MemoryStick(stick(AppStatus::UpToDate, PluginState::Enabled, &[])));
        assert!(card_on(&ready, Os::Windows).unwrap().body.starts_with("Press"));
        assert!(card_on(&ready, Os::Linux).unwrap().body.starts_with("Eject"));
        assert!(card_on(&ready, Os::Macos).unwrap().body.starts_with("Eject"));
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
            product: None,
        };
        let mut st = status(Phase::Connected(s.clone()));
        assert!(card(&st).is_none());
        assert_eq!(dot(&st.phase), Dot::Green);
        assert_eq!(bar_text(&st), "PSP connected   \u{00B7}   in the lobby   \u{00B7}   2 game connections");
        assert_eq!(rows(&st), vec![Row::Note("No one is playing on the game server yet.".into())]);
        st.games = vec![Game {
            name: "BlazBlue: Continuum Shift II".into(),
            ids: Vec::new(),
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
    fn chat_names_the_player_you() {
        let mut st = status(Phase::Waiting { usb_mode: false });
        assert!(chat(&st).is_empty());
        st.chat = vec![
            Line { who: Who::Player("NOVA".into()), text: "READY WHEN YOU ARE".into() },
            Line { who: Who::Me, text: "GIVE ME A SEC".into() },
        ];
        assert_eq!(
            chat(&st),
            vec![
                Said { name: "NOVA".into(), text: "READY WHEN YOU ARE".into(), own: false },
                Said { name: "You".into(), text: "GIVE ME A SEC".into(), own: true },
            ]
        );
    }

    #[test]
    fn problems_show_the_first_line() {
        let p = Problem {
            title: "The game server is not running".into(),
            detail: "port 27312 on this PC is already in use\nmore".into(),
            needs_new_code: false,
        };
        let c = card(&status(Phase::Problem(p.clone()))).unwrap();
        assert!(c.body.starts_with("Port 27312 on this PC is already in use.\n"));
        assert_eq!(c.action, Some(("Try again", Action::Retry)));
        let p = Problem { title: "Could not join".into(), detail: "ask for the new one".into(), needs_new_code: true };
        let c = card(&status(Phase::Problem(p))).unwrap();
        assert_eq!(c.body, "Ask for the new one.");
        assert_eq!(c.action, Some(("Enter a code", Action::EnterCode)));
    }

    #[test]
    fn footer_shows_hosting_and_joining() {
        let mut st = status(Phase::Waiting { usb_mode: false });
        assert!(matches!(footer(&st), Footer::Hint(_)));
        st.net = NetStatus::Hosting(Hosting::default());
        let Footer::Panel { code, lines, right, .. } = footer(&st) else { panic!() };
        assert_eq!((code, right), (None, String::new()));
        assert_eq!(lines, vec!["Getting your join code\u{2026}".to_string()]);
        st.net = NetStatus::Hosting(Hosting {
            code: Some("PSPC-AAAAA".into()),
            friends: vec![("Sam".into(), 81)],
            reach: Vec::new(),
            warning: None,
        });
        let Footer::Panel { code, lines, right, .. } = footer(&st) else { panic!() };
        assert_eq!(code.as_deref(), Some("PSPC-AAAAA"));
        assert_eq!(right, "1 friend joined");
        assert_eq!(lines, vec!["Sam  81 ms".to_string()]);
        st.net = NetStatus::Joining(Joined { host: Some("Alex".into()), ping: Some(62), trouble: None, connecting: false });
        let Footer::Panel { title, right, .. } = footer(&st) else { panic!() };
        assert_eq!((title.as_str(), right.as_str()), ("Joined Alex's game", "62 ms"));
    }
}
