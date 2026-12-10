//! What the Friends page and the invite banners say: text only, so it is testable.

use pspconnect::engine::{Phase, Status};
use pspconnect::friends::{Friend, Status as Friends};
use pspconnect::net::NetStatus;

/// What a button on a row does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Act {
    Invite,
    Ask,
    Accept,
    Decline,
    Cancel,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Button {
    pub label: &'static str,
    pub act: Act,
    pub primary: bool,
    /// Needs Raven Suite Pro, which this PC does not have: shown with a Pro mark.
    pub locked: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Row {
    Section(String),
    Person {
        code: String,
        name: String,
        /// Online (green), offline (grey), or no dot (a request).
        online: Option<bool>,
        detail: String,
        buttons: Vec<Button>,
        /// A friend (clicking the name offers to remove them).
        friend: bool,
    },
    Note(String),
}

#[derive(Debug, Clone, PartialEq)]
pub enum Page {
    /// Friends are off: what they are, and the button that switches them on.
    Off { title: &'static str, body: String, button: &'static str },
    On {
        code: String,
        name: String,
        /// Adding friends needs Pro this PC does not have.
        add_locked: bool,
        /// Something quiet under the code.
        hint: Option<String>,
        /// Why the service cannot be reached, or why the last action did not work.
        problem: Option<String>,
        rows: Vec<Row>,
        /// About Pro, for a PC without it.
        pro_note: Option<String>,
    },
}

/// A banner over every page: an invite to join, or a friend asking to be invited.
#[derive(Debug, Clone, PartialEq)]
pub enum Banner {
    Invite { id: String, join: String, text: String },
    Ask { from: String, text: String, can_invite: bool },
}

pub const PRO_NOTE: &str = "Adding friends and inviting them is part of Raven Suite Pro, for those supporting the \
project. The friends you add need no Pro: they accept, see you online and join your invites for free.";

/// The game the PSP plays, by its name when the game server knows it.
pub fn playing(st: &Status) -> Option<String> {
    let Phase::Connected(s) = &st.phase else { return None };
    let product = s.product.as_ref()?;
    Some(
        st.games
            .iter()
            .find(|g| g.ids.iter().any(|i| i == product))
            .map(|g| g.name.clone())
            .unwrap_or_else(|| product.clone()),
    )
}

/// The join code friends can be invited with: while hosting, once it is known.
pub fn join_code(st: &Status) -> Option<String> {
    match &st.net {
        NetStatus::Hosting(h) => h.code.clone(),
        _ => None,
    }
}

/// How long ago, in a few words.
pub fn ago(seconds: u64) -> String {
    match seconds {
        0..=89 => "just now".into(),
        90..=3599 => format!("{} min ago", (seconds + 30) / 60),
        3600..=86_399 => {
            let h = (seconds + 1800) / 3600;
            format!("{h} {} ago", if h == 1 { "hour" } else { "hours" })
        }
        _ => {
            let d = (seconds + 43_200) / 86_400;
            format!("{d} {} ago", if d == 1 { "day" } else { "days" })
        }
    }
}

fn friend_detail(f: &Friend, now: u64) -> String {
    if f.online {
        match (&f.game, f.hosting) {
            (Some(g), true) => format!("Hosting {g}"),
            (None, true) => "Hosting a game".into(),
            (Some(g), false) => format!("Playing {g}"),
            (None, false) => "Online".into(),
        }
    } else {
        match f.seen {
            Some(t) => format!("Online {}", ago(now.saturating_sub(t))),
            None => "Offline".into(),
        }
    }
}

/// How many things wait for the user: requests, invites and asks.
pub fn waiting(fs: &Friends) -> usize {
    fs.synced.as_ref().map_or(0, |y| y.requests.len() + y.invites.len() + y.asks.len())
}

pub fn page(fs: &Friends, st: &Status, now: u64) -> Page {
    let Some(code) = fs.code.clone().filter(|_| fs.on) else {
        return Page::Off {
            title: "Friends",
            body: "See which friends are online and what they play, and invite them into your game with one click.\n\n\
                   Switching friends on gives this PC a friend code to send to friends. While PSP-Connect is open, \
                   your friends see the name you choose and the game your PSP plays."
                .into(),
            button: "Turn on friends",
        };
    };
    let join = join_code(st);
    let mut rows = Vec::new();
    let mut hint = None;
    match &fs.synced {
        None => rows.push(Row::Note(if fs.offline.is_some() { "Friends show up here once the service answers." } else { "Looking for your friends\u{2026}" }.into())),
        Some(y) => {
            if !y.requests.is_empty() {
                rows.push(Row::Section("Want to be your friend".into()));
                for p in &y.requests {
                    rows.push(Row::Person {
                        code: p.code.clone(),
                        name: p.name.clone(),
                        online: None,
                        detail: p.code.clone(),
                        buttons: vec![
                            Button { label: "Accept", act: Act::Accept, primary: true, locked: false },
                            Button { label: "Decline", act: Act::Decline, primary: false, locked: false },
                        ],
                        friend: false,
                    });
                }
            }
            if !y.friends.is_empty() {
                let online = y.friends.iter().filter(|f| f.online).count();
                rows.push(Row::Section(if online > 0 { format!("Friends   \u{00B7}   {online} online") } else { "Friends".into() }));
                for f in &y.friends {
                    let invited_me = y.invites.iter().any(|i| i.from == f.code);
                    let mut buttons = Vec::new();
                    if f.online && join.is_some() && !f.hosting {
                        buttons.push(Button { label: "Invite", act: Act::Invite, primary: true, locked: !fs.pro });
                    } else if f.online && f.hosting && join.is_none() && !invited_me {
                        buttons.push(Button { label: "Ask to join", act: Act::Ask, primary: false, locked: false });
                    }
                    rows.push(Row::Person {
                        code: f.code.clone(),
                        name: f.name.clone(),
                        online: Some(f.online),
                        detail: friend_detail(f, now),
                        buttons,
                        friend: true,
                    });
                }
                if join.is_none() && y.friends.iter().any(|f| f.online && !f.hosting) {
                    hint = Some("To invite friends, host a game: in the menu at the top right, Host a game for friends.".into());
                }
            }
            if !y.sent.is_empty() {
                rows.push(Row::Section("Asked to be friends".into()));
                for p in &y.sent {
                    rows.push(Row::Person {
                        code: p.code.clone(),
                        name: if p.name.is_empty() { p.code.clone() } else { p.name.clone() },
                        online: None,
                        detail: "Waiting for them to accept".into(),
                        buttons: vec![Button { label: "Cancel", act: Act::Cancel, primary: false, locked: false }],
                        friend: false,
                    });
                }
            }
            if y.friends.is_empty() && y.requests.is_empty() && y.sent.is_empty() {
                rows.push(Row::Note(if fs.pro {
                    "No friends yet. Add a friend with their friend code, or send them yours.".into()
                } else {
                    "No friends yet. Send your friend code to a friend with Raven Suite Pro: they add you, and you accept here."
                        .into()
                }));
            }
        }
    }
    Page::On {
        code,
        name: fs.name.clone(),
        add_locked: !fs.pro,
        hint,
        problem: fs.problem.clone().or_else(|| fs.offline.clone()),
        rows,
        pro_note: (!fs.pro).then(|| PRO_NOTE.to_string()),
    }
}

pub fn banners(fs: &Friends, st: &Status) -> Vec<Banner> {
    let Some(y) = fs.synced.as_ref().filter(|_| fs.on) else { return Vec::new() };
    let hosting = join_code(st).is_some();
    let mut out: Vec<Banner> = y
        .invites
        .iter()
        .map(|i| Banner::Invite {
            id: i.id.clone(),
            join: i.join.clone(),
            text: match &i.game {
                Some(g) => format!("{} invites you to play {g}", i.name),
                None => format!("{} invites you to their game", i.name),
            },
        })
        .collect();
    if hosting {
        out.extend(y.asks.iter().map(|a| Banner::Ask {
            from: a.from.clone(),
            text: format!("{} asks to join your game", a.name),
            can_invite: fs.pro,
        }));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use pspconnect::engine::{Game, Session};
    use pspconnect::friends::{Ask, Invite, Me, Person, Synced};
    use pspconnect::net::{Hosting, Mode};
    use std::collections::VecDeque;
    use std::time::Instant;

    fn status(phase: Phase, net: NetStatus) -> Status {
        Status {
            phase,
            mode: Mode::Local,
            net,
            server: "this PC".into(),
            status_page: None,
            server_log: None,
            games: Vec::new(),
            chat: Vec::new(),
            notice: None,
            toasts: VecDeque::new(),
        }
    }

    fn hosting() -> NetStatus {
        NetStatus::Hosting(Hosting { code: Some("PSPC-CODE".into()), ..Hosting::default() })
    }

    fn friend(name: &str, online: bool, game: Option<&str>, hosting: bool) -> Friend {
        Friend {
            code: format!("{name:0<5}-00000").to_uppercase(),
            name: name.into(),
            online,
            game: game.map(str::to_string),
            hosting,
            seen: Some(1000),
        }
    }

    fn on(pro: bool, y: Synced) -> Friends {
        Friends { on: true, name: "Mahir".into(), code: Some("JE5D0-ZXT1A".into()), pro, synced: Some(y), ..Friends::default() }
    }

    #[test]
    fn off_until_switched_on() {
        let st = status(Phase::Starting, NetStatus::Local);
        assert!(matches!(page(&Friends::default(), &st, 0), Page::Off { button: "Turn on friends", .. }));
        assert!(banners(&Friends::default(), &st).is_empty());
    }

    #[test]
    fn the_game_by_name_when_the_server_knows_it() {
        let session = Session {
            since: Instant::now(),
            usb_speed: "high speed",
            psp_build: "x".into(),
            lobby: true,
            game_connections: 0,
            refused: 0,
            bytes_to_psp: 0,
            bytes_from_psp: 0,
            product: Some("ULUS10579".into()),
        };
        let mut st = status(Phase::Connected(session), NetStatus::Local);
        assert_eq!(playing(&st).as_deref(), Some("ULUS10579"));
        st.games = vec![Game { name: "BlazBlue".into(), ids: vec!["NPJH50355".into(), "ULUS10579".into()], players: 1, rooms: Vec::new() }];
        assert_eq!(playing(&st).as_deref(), Some("BlazBlue"));
        assert_eq!(playing(&status(Phase::Starting, NetStatus::Local)), None);
    }

    #[test]
    fn friends_with_what_they_do_and_what_can_be_done() {
        let y = Synced {
            me: Me { code: "JE5D0-ZXT1A".into(), name: "Mahir".into(), pro: true },
            friends: vec![
                friend("Sam", true, Some("BlazBlue"), false),
                friend("Kai", true, Some("MHFU"), true),
                friend("Robin", false, None, false),
            ],
            requests: vec![Person { code: "8BWQE-1KTT3".into(), name: "Alex".into() }],
            sent: vec![Person { code: "Z0P4N-6YHC2".into(), name: "Lee".into() }],
            ..Synced::default()
        };
        let now = 1000 + 3 * 3600;
        // Hosting, with Pro: invite the online friend who does not host.
        let Page::On { rows, add_locked, hint, pro_note, .. } = page(&on(true, y.clone()), &status(Phase::Starting, hosting()), now) else {
            panic!()
        };
        assert!(!add_locked && hint.is_none() && pro_note.is_none());
        let sections: Vec<_> = rows.iter().filter_map(|r| if let Row::Section(s) = r { Some(s.as_str()) } else { None }).collect();
        assert_eq!(sections, ["Want to be your friend", "Friends   \u{00B7}   2 online", "Asked to be friends"]);
        let person = |name: &str| {
            rows.iter()
                .find_map(|r| match r {
                    Row::Person { name: n, detail, buttons, .. } if n == name => Some((detail.clone(), buttons.clone())),
                    _ => None,
                })
                .unwrap()
        };
        let (detail, buttons) = person("Sam");
        assert_eq!(detail, "Playing BlazBlue");
        assert_eq!(buttons, vec![Button { label: "Invite", act: Act::Invite, primary: true, locked: false }]);
        assert_eq!(person("Kai"), ("Hosting MHFU".into(), Vec::new()), "both host: nothing to do");
        assert_eq!(person("Robin").0, "Online 3 hours ago");
        assert_eq!(person("Alex").1.iter().map(|b| b.act).collect::<Vec<_>>(), [Act::Accept, Act::Decline]);
        assert_eq!(person("Lee"), ("Waiting for them to accept".into(), vec![Button { label: "Cancel", act: Act::Cancel, primary: false, locked: false }]));

        // Not hosting, without Pro: ask the friend who hosts; inviting would be locked anyway.
        let Page::On { rows, add_locked, hint, pro_note, .. } = page(&on(false, y), &status(Phase::Starting, NetStatus::Local), now) else {
            panic!()
        };
        assert!(add_locked && pro_note.as_deref() == Some(PRO_NOTE));
        assert!(hint.unwrap().contains("host a game"));
        let kai = rows.iter().find_map(|r| match r {
            Row::Person { name, buttons, .. } if name == "Kai" => Some(buttons.clone()),
            _ => None,
        });
        assert_eq!(kai.unwrap()[0].act, Act::Ask);
    }

    #[test]
    fn invites_and_asks_are_banners() {
        let y = Synced {
            invites: vec![Invite { id: "i1".into(), from: "NHM9B-PEY2D".into(), name: "Sam".into(), game: Some("BlazBlue".into()), join: "PSPC-X".into(), expires: 9 }],
            asks: vec![Ask { from: "8BWQE-1KTT3".into(), name: "Alex".into(), at: 5 }],
            ..Synced::default()
        };
        let local = status(Phase::Starting, NetStatus::Local);
        assert_eq!(
            banners(&on(false, y.clone()), &local),
            vec![Banner::Invite { id: "i1".into(), join: "PSPC-X".into(), text: "Sam invites you to play BlazBlue".into() }],
            "asks only while hosting"
        );
        let b = banners(&on(false, y.clone()), &status(Phase::Starting, hosting()));
        assert_eq!(b[1], Banner::Ask { from: "8BWQE-1KTT3".into(), text: "Alex asks to join your game".into(), can_invite: false });
        assert_eq!(waiting(&on(true, y)), 2);
    }

    #[test]
    fn times_ago() {
        assert_eq!(ago(30), "just now");
        assert_eq!(ago(5 * 60), "5 min ago");
        assert_eq!(ago(3600), "1 hour ago");
        assert_eq!(ago(5 * 3600), "5 hours ago");
        assert_eq!(ago(86_400), "1 day ago");
        assert_eq!(ago(3 * 86_400), "3 days ago");
    }
}
