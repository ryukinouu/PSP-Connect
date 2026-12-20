//! What the Friends page and the invite banners say: text only, so it is the same in both
//! windows and testable. The page also has this PC's room (listing it, locking it, removing a
//! player) and Find players, the open rooms for the PSP's game.

use serde::Serialize;

use crate::engine::{Phase, Status};
use crate::friends::{Do, Friend, Friends as Thread, Status as Friends};
use crate::net::NetStatus;
use crate::rooms::Here;

/// What a button on a row does.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub enum Act {
    Invite,
    Ask,
    /// Take someone off the list who has not added this PC yet.
    Cancel,
    /// List this PC's room (asks first: see [`list_warning`]), or stop listing it.
    List,
    Unlist,
    /// Take no new players into this PC's room, or take them again.
    Lock,
    Unlock,
    /// Remove the player (the row's code is their name) from this PC's room.
    Remove,
    /// Join the open room (the row's code is its join code).
    Join,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Button {
    pub label: &'static str,
    pub act: Act,
    pub primary: bool,
    /// Needs Raven Suite Pro, which this PC does not have: shown with a Pro mark.
    pub locked: bool,
    /// Asked first, with Yes and No (No the default): the act happens only on Yes.
    pub ask: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub enum Row {
    Section(String),
    Person {
        code: String,
        name: String,
        /// Online (green), offline (grey), or no dot (not a friend yet).
        online: Option<bool>,
        detail: String,
        buttons: Vec<Button>,
        /// A friend (clicking the name offers to remove them).
        friend: bool,
    },
    Note(String),
}

#[derive(Debug, Clone, PartialEq, Serialize)]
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
#[derive(Debug, Clone, PartialEq, Serialize)]
pub enum Banner {
    Invite { id: String, join: String, text: String },
    Ask { from: String, text: String, can_invite: bool },
}

pub const PRO_NOTE: &str = "Find players, the open rooms for the game your PSP plays, is part of Raven Suite Pro, for \
those supporting the project. Friends, invites and listing your own room are free.";

/// Asked before this PC's room is listed, each time: what listing shows, and to whom.
pub fn list_warning(game: &str) -> String {
    format!(
        "List your room for everyone who plays {game}?\n\n\
         Anyone who plays {game} with PSP-Connect can then find your room and join it without an invite. While it is listed:\n\n\
         \u{2022} Your internet address is published in BitTorrent's DHT, a public network where anyone can look it up. An \
         internet address shows roughly where you are (often your city) and your internet provider, and someone could use it \
         to try to flood your connection. It can stay in the DHT for up to half an hour after you stop listing, though your \
         room no longer answers then.\n\
         \u{2022} People you do not know can join. They see the name you chose for friends and your internet address, and they \
         can write to you in the room's chat.\n\n\
         You can lock the room, remove a player or stop listing at any time on the Friends page. Listing also stops when you \
         stop hosting, so it is asked for each time."
    )
}

/// Asked before joining an open room.
pub fn join_warning(host: &str) -> String {
    format!("Join {host}'s room?\n\n{host} and the players in the room will see your name and your internet address, and you can chat with them.")
}

/// Asked before removing a player from this PC's room.
pub fn remove_warning(name: &str) -> String {
    format!("Remove {name} from your room?\n\nThey cannot join again from the same internet address until PSP-Connect closes.")
}

/// What the window last told the friends thread.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Told {
    game: Option<String>,
    hosting: bool,
    here: Here,
}

/// The PSP's game and this PC's room, as the friends thread needs them for rooms.
pub fn here(st: &Status) -> Here {
    let product = match &st.phase {
        Phase::Connected(s) => s.product.clone(),
        _ => None,
    };
    let title = playing(st).filter(|t| Some(t) != product.as_ref());
    Here { product, title, join: join_code(st) }
}

/// Tells the friends thread what the PSP plays, whether this PC hosts and its room, when that
/// changed since `last`.
pub fn tell(f: &Thread, st: &Status, last: &mut Option<Told>) {
    let now = Told { game: playing(st), hosting: join_code(st).is_some(), here: here(st) };
    if last.as_ref().map(|l| (&l.game, l.hosting)) != Some((&now.game, now.hosting)) {
        f.send(Do::Presence { game: now.game.clone(), hosting: now.hosting });
    }
    if last.as_ref().map(|l| &l.here) != Some(&now.here) {
        f.send(Do::Here(now.here.clone()));
    }
    *last = Some(now);
}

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

/// How many things wait for the user: invites and asks.
pub fn waiting(fs: &Friends) -> usize {
    fs.synced.as_ref().map_or(0, |y| y.invites.len() + y.asks.len())
}

pub fn page(fs: &Friends, st: &Status, now: u64) -> Page {
    let Some(code) = fs.code.clone().filter(|_| fs.on) else {
        return Page::Off {
            title: "Friends",
            body: "See which friends are online and what they play, invite them into your game with one click, and find \
                   open rooms for the game your PSP plays.\n\n\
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
        None => rows.push(Row::Note(if fs.offline.is_some() { "Friends show up here once the friends network answers." } else { "Looking for your friends\u{2026}" }.into())),
        Some(y) => {
            if !y.friends.is_empty() {
                let online = y.friends.iter().filter(|f| f.online).count();
                rows.push(Row::Section(if online > 0 { format!("Friends   \u{00B7}   {online} online") } else { "Friends".into() }));
                for f in &y.friends {
                    let invited_me = y.invites.iter().any(|i| i.from == f.code);
                    let mut buttons = Vec::new();
                    if f.online && join.is_some() && !f.hosting {
                        buttons.push(Button { label: "Invite", act: Act::Invite, primary: true, locked: false, ask: None });
                    } else if f.online && f.hosting && join.is_none() && !invited_me {
                        buttons.push(Button { label: "Ask to join", act: Act::Ask, primary: false, locked: false, ask: None });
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
                rows.push(Row::Section("Waiting for them to add you".into()));
                for p in &y.sent {
                    rows.push(Row::Person {
                        code: p.code.clone(),
                        name: p.name.clone(),
                        online: None,
                        detail: "Send them your friend code too".into(),
                        buttons: vec![Button { label: "Cancel", act: Act::Cancel, primary: false, locked: false, ask: None }],
                        friend: false,
                    });
                }
            }
            if y.friends.is_empty() && y.sent.is_empty() {
                rows.push(Row::Note("No friends yet. Add a friend with their friend code and send them yours: friends add each other.".into()));
            }
        }
    }
    rows.extend(room_rows(fs, st));
    Page::On {
        code,
        name: fs.name.clone(),
        add_locked: false,
        hint,
        problem: fs.problem.clone().or_else(|| fs.offline.clone()),
        rows,
        pro_note: (!fs.pro).then(|| PRO_NOTE.to_string()),
    }
}

/// This PC's room while it hosts; else the open rooms for the PSP's game.
fn room_rows(fs: &Friends, st: &Status) -> Vec<Row> {
    let button = |label, act, primary| Button { label, act, primary, locked: false, ask: None };
    let asking = |label, act, primary, ask: String| Button { ask: Some(ask), ..button(label, act, primary) };
    let game = playing(st);
    let mut rows = Vec::new();
    if let NetStatus::Hosting(h) = &st.net {
        if h.code.is_none() {
            return rows;
        }
        rows.push(Row::Section(match &game {
            Some(g) => format!("Your room   \u{00B7}   {g}"),
            None => "Your room".into(),
        }));
        let r = &fs.rooms;
        let (name, detail, mut buttons) = match &game {
            _ if r.locked => (
                "Locked",
                "No one new can join",
                if r.list { vec![button("Stop listing", Act::Unlist, false)] } else { Vec::new() },
            ),
            None => ("Not listed", "Start the game on your PSP to list it", Vec::new()),
            Some(_) if r.list => ("Listed", "Players of this game see it", vec![button("Stop listing", Act::Unlist, true)]),
            Some(g) => ("Not listed", "Friends and join codes only", vec![asking("List this room", Act::List, false, list_warning(g))]),
        };
        buttons.push(if r.locked { button("Unlock", Act::Unlock, false) } else { button("Lock", Act::Lock, false) });
        rows.push(Row::Person { code: String::new(), name: name.into(), online: None, detail: detail.into(), buttons, friend: false });
        for (name, ms) in &h.friends {
            rows.push(Row::Person {
                code: name.clone(),
                name: name.clone(),
                online: Some(true),
                detail: format!("In your room   \u{00B7}   {ms} ms"),
                buttons: vec![asking("Remove", Act::Remove, false, remove_warning(name))],
                friend: false,
            });
        }
        return rows;
    }
    let Some(g) = game else {
        rows.push(Row::Section("Open rooms".into()));
        rows.push(Row::Note("Start a game on your PSP to see the open rooms for it.".into()));
        return rows;
    };
    let found = &fs.rooms.found;
    rows.push(Row::Section(if found.is_empty() || !fs.pro { format!("Open rooms for {g}") } else { format!("Open rooms for {g}   \u{00B7}   {}", found.len()) }));
    if !fs.pro {
        rows.push(Row::Note("With Raven Suite Pro, the rooms other players list for this game show here, to join with one click.".into()));
    } else if !fs.rooms.looked {
        rows.push(Row::Note("Looking for open rooms\u{2026}".into()));
    } else if found.is_empty() {
        rows.push(Row::Note("No open rooms for this game right now. Host it and list your room to be found.".into()));
    }
    for room in found.iter().filter(|_| fs.pro) {
        rows.push(Row::Person {
            code: room.join.clone(),
            name: room.name.clone(),
            online: None,
            detail: format!("{} of {} players   \u{00B7}   {} ms", room.players, room.max, room.ping),
            buttons: vec![asking("Join", Act::Join, true, join_warning(&room.name))],
            friend: false,
        });
    }
    rows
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
            can_invite: true,
        }));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::{Game, Session};
    use crate::friends::{Ask, Invite, Me, Person, Synced};
    const CODE: &str = "PSPF-0000-TEST";
    use crate::net::{Hosting, Mode};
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
        Friends { on: true, name: "Mahir".into(), code: Some(CODE.into()), pro, synced: Some(y), ..Friends::default() }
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
            me: Me { code: CODE.into(), name: "Mahir".into(), pro: true },
            friends: vec![
                friend("Sam", true, Some("BlazBlue"), false),
                friend("Kai", true, Some("MHFU"), true),
                friend("Robin", false, None, false),
            ],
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
        assert_eq!(sections, ["Friends   \u{00B7}   2 online", "Waiting for them to add you", "Your room"]);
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
        assert_eq!(buttons, vec![Button { label: "Invite", act: Act::Invite, primary: true, locked: false, ask: None }]);
        assert_eq!(person("Kai"), ("Hosting MHFU".into(), Vec::new()), "both host: nothing to do");
        assert_eq!(person("Robin").0, "Online 3 hours ago");
        assert_eq!(person("Lee"), ("Send them your friend code too".into(), vec![Button { label: "Cancel", act: Act::Cancel, primary: false, locked: false, ask: None }]));

        // Not hosting, without Pro: ask the friend who hosts. Adding and inviting are free.
        let Page::On { rows, add_locked, hint, pro_note, .. } = page(&on(false, y), &status(Phase::Starting, NetStatus::Local), now) else {
            panic!()
        };
        assert!(!add_locked && pro_note.as_deref() == Some(PRO_NOTE));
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
            invites: vec![Invite { id: "i1".into(), from: "NHM9B-PEY2D".into(), name: "Sam".into(), game: Some("BlazBlue".into()), join: "PSPC-X".into() }],
            asks: vec![Ask { id: "a1".into(), from: "8BWQE-1KTT3".into(), name: "Alex".into() }],
            ..Synced::default()
        };
        let local = status(Phase::Starting, NetStatus::Local);
        assert_eq!(
            banners(&on(false, y.clone()), &local),
            vec![Banner::Invite { id: "i1".into(), join: "PSPC-X".into(), text: "Sam invites you to play BlazBlue".into() }],
            "asks only while hosting"
        );
        let b = banners(&on(false, y.clone()), &status(Phase::Starting, hosting()));
        assert_eq!(b[1], Banner::Ask { from: "8BWQE-1KTT3".into(), text: "Alex asks to join your game".into(), can_invite: true });
        assert_eq!(waiting(&on(true, y)), 2);
    }

    fn in_game(net: NetStatus) -> Status {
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
        let mut st = status(Phase::Connected(session), net);
        st.games = vec![Game { name: "BlazBlue".into(), ids: vec!["ULUS10579".into()], players: 1, rooms: Vec::new() }];
        st
    }

    /// The rows of the rooms part of the page: (name, detail, button labels), sections as names.
    fn room_part(fs: &Friends, st: &Status) -> Vec<(String, String, Vec<&'static str>)> {
        room_rows(fs, st)
            .into_iter()
            .map(|r| match r {
                Row::Section(s) => (s, String::new(), Vec::new()),
                Row::Note(n) => (String::new(), n, Vec::new()),
                Row::Person { name, detail, buttons, .. } => (name, detail, buttons.iter().map(|b| b.label).collect()),
            })
            .collect()
    }

    #[test]
    fn your_room_while_hosting() {
        let mut fs = on(false, Synced::default());
        let st = in_game(NetStatus::Hosting(Hosting { code: Some("PSPC-CODE".into()), friends: vec![("Sam".into(), 81)], ..Hosting::default() }));
        let rows = room_part(&fs, &st);
        assert_eq!(rows[0].0, "Your room   \u{00B7}   BlazBlue");
        assert_eq!(rows[1], ("Not listed".into(), "Friends and join codes only".into(), vec!["List this room", "Lock"]));
        assert_eq!(rows[2], ("Sam".into(), "In your room   \u{00B7}   81 ms".into(), vec!["Remove"]));
        fs.rooms.list = true;
        assert_eq!(room_part(&fs, &st)[1], ("Listed".into(), "Players of this game see it".into(), vec!["Stop listing", "Lock"]));
        fs.rooms.locked = true;
        assert_eq!(room_part(&fs, &st)[1], ("Locked".into(), "No one new can join".into(), vec!["Stop listing", "Unlock"]));
        // No game on the PSP yet: nothing to list it for.
        fs.rooms = Default::default();
        let no_game = status(Phase::Starting, hosting());
        assert_eq!(room_part(&fs, &no_game)[1].2, ["Lock"]);
        let w = list_warning("BlazBlue");
        assert!(w.contains("internet address") && w.contains("DHT") && w.contains("chat") && w.contains("each time"), "{w}");
    }

    #[test]
    fn open_rooms_for_the_game_with_pro() {
        let st = in_game(NetStatus::Local);
        let mut fs = on(true, Synced::default());
        fs.rooms.found = vec![crate::rooms::OpenRoom { name: "Ana".into(), title: None, players: 2, max: 16, ping: 45, join: "PSPC-ANA".into() }];
        assert_eq!(room_part(&on(true, Synced::default()), &st)[1].1, "Looking for open rooms\u{2026}");
        fs.rooms.looked = true;
        let rows = room_rows(&fs, &st);
        assert_eq!(rows[0], Row::Section("Open rooms for BlazBlue   \u{00B7}   1".into()));
        assert!(matches!(&rows[1], Row::Person { code, detail, buttons, .. }
            if code == "PSPC-ANA" && detail == "2 of 16 players   \u{00B7}   45 ms" && buttons[0].act == Act::Join));
        // Without Pro: what Pro would show, and no rooms.
        fs.pro = false;
        let rows = room_part(&fs, &st);
        assert_eq!(rows.len(), 2);
        assert!(rows[1].1.contains("Raven Suite Pro"));
        // No game: nothing to look for.
        fs.pro = true;
        assert!(room_part(&fs, &status(Phase::Starting, NetStatus::Local))[1].1.starts_with("Start a game"));
        assert_eq!(here(&st), Here { product: Some("ULUS10579".into()), title: Some("BlazBlue".into()), join: None });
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
