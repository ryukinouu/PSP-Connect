//! `PSP-Connect.exe --demo SCREEN`: one screen with made-up data, to check the layout without a
//! PSP. Nothing runs: no game server, no USB, no files changed.

use std::collections::VecDeque;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use pspconnect::engine::{Game, Memstick, Phase, Room, Session, Status};
use pspconnect::setup::{AppStatus, PluginState};

pub const SCREENS: &str = "waiting, usb, setup, ready, driver, busy, server, connected, players";

/// The status for a demo screen, and a toast to show with it.
pub fn status(screen: &str) -> Option<(Status, Option<&'static str>)> {
    let stick = |files, plugin, conflicts: &[&str]| Memstick {
        root: PathBuf::from("E:\\"),
        ark4: true,
        embedded: true,
        files,
        replaced: Vec::new(),
        plugin,
        conflicts: conflicts.iter().map(|s| s.to_string()).collect(),
        restorable: vec!["psp-projector.prx".into()],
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
    let mut toast = None;
    let mut games = Vec::new();
    let mut notice = None;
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
        "server" => Phase::ServerProblem(
            "port 27312 on this PC is already in use. Is PSP-Connect already running, or another ad hoc \
             server (for example PPSSPP's built-in one, or an aemu server)? Close it and try again."
                .into(),
        ),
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
        _ => return None,
    };
    Some((
        Status {
            phase,
            server: "this PC (127.0.0.1)".into(),
            status_page: Some("http://127.0.0.1:8888/".into()),
            server_log: None,
            games,
            notice,
            toasts: VecDeque::new(),
        },
        toast,
    ))
}
