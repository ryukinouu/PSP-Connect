//! `PSP-Connect --demo SCREEN`: one screen with made-up data, to check the layout without a
//! PSP. Nothing runs: no game server, no USB, no files changed. Both windows show these.

use std::collections::VecDeque;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use pspconnect_tunnel::code::JoinCode;

use crate::chat::{Line, Who};
use crate::engine::{Game, Memstick, Phase, Room, Session, Status};
use crate::friends::{Ask, Friend, Identity, Invite, Me, Person, Status as Friends, Synced};
use crate::net::{Hosting, Joined, Mode, NetStatus, Problem, HOST_PORT};
use crate::setup::{AppStatus, PluginState};
use crate::system::{usb_setup_words, Os};

/// A box the window asks something in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
pub enum EntryKind {
    /// A join code.
    Join,
    /// A friend code, to add a friend.
    Friend,
    /// The name friends see.
    Name,
}

pub const SCREENS: &str = "waiting, usb, setup, ready, driver, busy, server, connected, players, chat, host, host-warning, \
     join, joining, refused, code, friends-off, friends-name, friends, friends-free, add-friend, invite, ask, find-players, \
     your-room";

/// A demo screen.
pub struct Demo {
    pub status: Status,
    /// A toast to show with it.
    pub toast: Option<&'static str>,
    /// A box open: for a join code, a friend code or a name.
    pub entry: Option<EntryKind>,
    pub friends: Friends,
    /// The Friends page shown.
    pub friends_page: bool,
}

/// Friends as a supporter with a few friends sees them (`pro`), or a friend without Pro.
/// A made-up friend code: the code of a key from `n`.
fn code(n: u8) -> String {
    Identity::from_seed(&[n; 32]).code()
}

fn friends(pro: bool) -> Friends {
    let now = crate::system::now();
    let friend = |name: &str, n: u8, online: bool, game: Option<&str>, hosting: bool, seen: u64| Friend {
        code: code(n),
        name: name.into(),
        online,
        game: game.map(str::to_string),
        hosting,
        seen: Some(now - seen),
    };
    Friends {
        on: true,
        name: if pro { "Mahir".into() } else { "Sam".into() },
        code: Some(code(if pro { 1 } else { 2 })),
        pro,
        synced: Some(Synced {
            me: Me { code: code(1), name: "Mahir".into(), pro },
            friends: if pro {
                vec![
                    friend("Sam", 2, true, Some("BlazBlue: Continuum Shift II"), false, 10),
                    friend("Kai", 3, true, Some("Monster Hunter Freedom Unite"), true, 5),
                    friend("Mina", 4, true, None, false, 20),
                    friend("Robin", 5, false, None, false, 3 * 3600),
                    friend("Sora", 6, false, None, false, 2 * 86_400),
                ]
            } else {
                vec![friend("Mahir", 1, true, Some("Monster Hunter Freedom Unite"), true, 5)]
            },
            sent: if pro { vec![Person { code: code(7), name: "Lee".into() }] } else { Vec::new() },
            ..Synced::default()
        }),
        ..Friends::default()
    }
}

fn demo_code() -> String {
    JoinCode {
        v4: Some("203.0.113.7".parse().unwrap()),
        v6: Some("2001:db8:85a3::8a2e:370:7334".parse().unwrap()),
        port: HOST_PORT,
        fingerprint: *b"PSP-Connect demo",
        secret: *b"demo-room!",
    }
    .to_text()
}

pub fn status(screen: &str) -> Option<Demo> {
    let stick = |files, plugin, conflicts: &[&str]| Memstick {
        root: PathBuf::from(if cfg!(windows) { "E:\\" } else { "/media/me/PSP" }),
        ark4: true,
        embedded: true,
        files,
        replaced: Vec::new(),
        plugin,
        conflicts: conflicts.iter().map(|s| s.to_string()).collect(),
        restorable: vec!["psp-projector.prx".into()],
        rejoin: Vec::new(),
    };
    let session = |lobby, game_connections| Session {
        since: Instant::now().checked_sub(Duration::from_secs(14 * 60)).unwrap_or_else(Instant::now),
        usb_speed: "high speed",
        psp_build: "demo".into(),
        lobby,
        game_connections,
        refused: 0,
        bytes_to_psp: 0,
        bytes_from_psp: 0,
        product: Some("ULUS10579".into()),
    };
    let blazblue = || Game {
        name: "BlazBlue: Continuum Shift II".into(),
        ids: vec!["NPJH50355".into(), "ULUS10579".into()],
        players: 2,
        rooms: vec![Room { name: "PSPCROOM".into(), players: vec!["MAHIR".into(), "SAM".into()] }],
    };
    let hosting = |friends: Vec<(String, u32)>, warning: Option<&str>| {
        NetStatus::Hosting(Hosting {
            code: Some(demo_code()),
            friends,
            reach: vec!["IPv4 203.0.113.7, port 27320 opened on the router".into()],
            warning: warning.map(str::to_string),
        })
    };
    let mut toast = None;
    let mut games = Vec::new();
    let mut chat = Vec::new();
    let mut notice = None;
    let mut mode = Mode::Local;
    let mut net = NetStatus::Local;
    let mut entry = None;
    let mut fs = Friends::default();
    let mut friends_page = false;
    let phase = match screen {
        "waiting" => {
            notice = Some("Could not connect to the PSP: USB write timed out (the PSP is not reading).".into());
            Phase::Waiting { usb_mode: false }
        }
        "usb" => Phase::Waiting { usb_mode: true },
        "setup" => Phase::MemoryStick(stick(AppStatus::Missing, PluginState::Missing, &["psp-projector.prx"])),
        "ready" => {
            toast = Some("The PSP is set up");
            Phase::MemoryStick(stick(AppStatus::UpToDate, PluginState::Enabled, &[]))
        }
        "driver" => Phase::DriverNeeded { pid: 0xC0DE, current: "none".into() },
        "busy" => {
            let (title, detail) = usb_setup_words(Os::current()).busy;
            Phase::Busy { title: title.into(), detail: detail.into() }
        }
        "server" => Phase::Problem(Problem {
            title: "The game server is not running".into(),
            detail: "port 27312 on this PC is already in use. Is PSP-Connect already running, or another ad hoc \
                     server (for example PPSSPP's built-in one, or an aemu server)? Close it and try again."
                .into(),
            needs_new_code: false,
        }),
        "connected" => {
            toast = Some("PSP connected");
            Phase::Connected(session(false, 0))
        }
        "players" => {
            toast = Some("PPSSPP joined");
            games = vec![
                Game {
                    name: "BlazBlue: Continuum Shift II".into(),
                    ids: vec!["NPJH50355".into(), "ULUS10579".into()],
                    players: 3,
                    rooms: vec![Room { name: "PSPCROOM".into(), players: vec!["MAHIR".into(), "PPSSPP".into()] }],
                },
                Game {
                    name: "Monster Hunter Freedom Unite".into(),
                    ids: vec!["ULUS10391".into()],
                    players: 4,
                    rooms: vec![Room {
                        name: "Hunters".into(),
                        players: vec!["Ryu".into(), "Kai".into(), "Mina".into(), "Sora".into()],
                    }],
                },
            ];
            Phase::Connected(session(true, 2))
        }
        "chat" => {
            mode = Mode::Host { upnp: true };
            net = hosting(vec![("Sam".into(), 81)], None);
            games = vec![blazblue()];
            let said = |name: &str, text: &str| Line {
                who: if name.is_empty() { Who::Me } else { Who::Player(name.into()) },
                text: text.into(),
            };
            chat = vec![
                said("SAM", "READY WHEN YOU ARE"),
                said("", "GIVE ME A SEC"),
                said("SAM", "I WILL PICK THE STAGE THIS TIME. SAME RULES AS YESTERDAY, BEST OF FIVE?"),
                said("", "OK \u{2665}"),
            ];
            Phase::Connected(session(true, 1))
        }
        "host" => {
            toast = Some("Sam joined your game");
            mode = Mode::Host { upnp: true };
            net = hosting(vec![("Sam".into(), 81)], None);
            games = vec![blazblue()];
            Phase::Connected(session(true, 1))
        }
        "host-warning" => {
            mode = Mode::Host { upnp: true };
            net = hosting(
                Vec::new(),
                Some(
                    "The router did not open the port (no router answered; UPnP may be off on it). Turn UPnP on \
                     in the router, or forward UDP port 27320 to 192.168.1.20 yourself, or let your friend host.",
                ),
            );
            Phase::Waiting { usb_mode: false }
        }
        "join" => {
            toast = Some("Joined Alex's game");
            mode = Mode::Join(demo_code());
            net = NetStatus::Joining(Joined { host: Some("Alex".into()), ping: Some(62), trouble: None, connecting: false });
            games = vec![blazblue()];
            Phase::Connected(session(true, 0))
        }
        "joining" => {
            mode = Mode::Join(demo_code());
            net = NetStatus::Joining(Joined {
                host: None,
                ping: None,
                connecting: true,
                trouble: Some("the host did not answer: is their PSP-Connect hosting, and their router's port open?".into()),
            });
            Phase::Waiting { usb_mode: false }
        }
        "refused" => {
            mode = Mode::Join(demo_code());
            net = NetStatus::Joining(Joined::default());
            Phase::Problem(Problem {
                title: "Could not join".into(),
                detail: "Alex does not accept this join code any more: ask for the new one".into(),
                needs_new_code: true,
            })
        }
        "code" => {
            entry = Some(EntryKind::Join);
            Phase::Waiting { usb_mode: false }
        }
        "friends-off" => {
            friends_page = true;
            Phase::Waiting { usb_mode: false }
        }
        "friends-name" => {
            friends_page = true;
            entry = Some(EntryKind::Name);
            Phase::Waiting { usb_mode: false }
        }
        "friends" => {
            mode = Mode::Host { upnp: true };
            net = hosting(Vec::new(), None);
            games = vec![blazblue()];
            fs = friends(true);
            friends_page = true;
            Phase::Connected(session(true, 0))
        }
        "friends-free" => {
            games = vec![blazblue()];
            fs = friends(false);
            friends_page = true;
            Phase::Connected(session(true, 0))
        }
        "find-players" => {
            games = vec![blazblue()];
            fs = friends(false);
            fs.pro = true;
            let room = |name: &str, players, ping| crate::rooms::OpenRoom {
                name: name.into(),
                title: Some("BlazBlue: Continuum Shift II".into()),
                players,
                max: 16,
                ping,
                join: demo_code(),
            };
            fs.rooms = crate::rooms::Rooms {
                game: Some("ULUS10579".into()),
                looked: true,
                found: vec![room("Ana", 2, 38), room("Jun", 1, 74), room("Theo", 3, 131)],
                ..Default::default()
            };
            friends_page = true;
            Phase::Connected(session(true, 0))
        }
        "your-room" => {
            mode = Mode::Host { upnp: true };
            net = hosting(vec![("Kai".into(), 74), ("Ana".into(), 41)], None);
            games = vec![blazblue()];
            fs = friends(false);
            fs.rooms.list = true;
            friends_page = true;
            Phase::Connected(session(true, 0))
        }
        "add-friend" => {
            fs = friends(true);
            friends_page = true;
            entry = Some(EntryKind::Friend);
            Phase::Waiting { usb_mode: false }
        }
        "invite" => {
            toast = Some("Mahir invites you to play Monster Hunter Freedom Unite");
            fs = friends(false);
            if let Some(y) = &mut fs.synced {
                y.invites.push(Invite {
                    id: "demo".into(),
                    from: code(1),
                    name: "Mahir".into(),
                    game: Some("Monster Hunter Freedom Unite".into()),
                    join: demo_code(),
                });
            }
            games = vec![blazblue()];
            Phase::Connected(session(true, 0))
        }
        "ask" => {
            mode = Mode::Host { upnp: true };
            net = hosting(vec![("Kai".into(), 74)], None);
            games = vec![blazblue()];
            fs = friends(true);
            if let Some(y) = &mut fs.synced {
                y.asks.push(Ask { id: "demo".into(), from: code(2), name: "Sam".into() });
            }
            Phase::Connected(session(true, 1))
        }
        _ => return None,
    };
    Some(Demo {
        status: Status {
            phase,
            mode,
            net,
            server: "this PC (127.0.0.1)".into(),
            status_page: Some("http://127.0.0.1:8888/".into()),
            server_log: None,
            games,
            chat,
            notice,
            toasts: VecDeque::new(),
        },
        toast,
        entry,
        friends: fs,
        friends_page,
    })
}
