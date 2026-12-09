//! `PSP-Connect.exe --demo SCREEN`: one screen with made-up data, to check the layout without a
//! PSP. Nothing runs: no game server, no USB, no files changed.

use std::collections::VecDeque;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use pspconnect::chat::{Line, Who};
use pspconnect::engine::{Game, Memstick, Phase, Room, Session, Status};
use pspconnect::net::{Hosting, Joined, Mode, NetStatus, Problem, HOST_PORT};
use pspconnect::setup::{AppStatus, PluginState};
use pspconnect_tunnel::code::JoinCode;

pub const SCREENS: &str =
    "waiting, usb, setup, ready, driver, busy, server, connected, players, chat, host, host-warning, join, joining, refused, code";

/// A demo screen.
pub struct Demo {
    pub status: Status,
    /// A toast to show with it.
    pub toast: Option<&'static str>,
    /// Asking for a join code.
    pub enter_code: bool,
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
        root: PathBuf::from("E:\\"),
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
    };
    let blazblue = || Game {
        name: "BlazBlue: Continuum Shift II".into(),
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
    let mut enter_code = false;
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
        "busy" => Phase::Busy {
            title: "Setting up the USB driver\u{2026}".into(),
            detail: "If Windows asks for permission, choose Yes.".into(),
        },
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
                    players: 3,
                    rooms: vec![Room { name: "PSPCROOM".into(), players: vec!["MAHIR".into(), "PPSSPP".into()] }],
                },
                Game {
                    name: "Monster Hunter Freedom Unite".into(),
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
            enter_code = true;
            Phase::Waiting { usb_mode: false }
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
        enter_code,
    })
}
