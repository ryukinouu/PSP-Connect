//! What the window shows, as one value for the page to draw: the engine's and the friends'
//! status put through the library's `view` and `friends_view` (the words are the same as in the
//! Windows window), with what the menu offers. No window is needed to make one, so it is tested
//! here on every demo screen.

use pspconnect::demo::EntryKind;
use pspconnect::engine::{Phase, Status};
use pspconnect::friends::{self, Status as Friends};
use pspconnect::friends_view::{self, Banner, Page};
use pspconnect::net::{Mode, NetStatus, HOST_PORT};
use pspconnect::setup::PluginState;
use pspconnect::system::Os;
use pspconnect::view::{self, Card, Dot, Footer, Row, Said};
use serde::Serialize;

/// The players and the chat while a PSP is connected.
#[derive(Debug, Clone, Serialize)]
pub struct Connected {
    pub title: String,
    pub body: String,
    pub rows: Vec<Row>,
    pub chat: Vec<Said>,
}

/// The Friends page, the banners over every page, and what the menu needs of friends.
#[derive(Debug, Clone, Serialize)]
pub struct FriendsPart {
    pub on: bool,
    /// The name friends see.
    pub name: String,
    pub page: Page,
    /// The friend code as the page shows it (the whole one is copied).
    pub short_code: Option<String>,
    pub banners: Vec<Banner>,
    /// Invites and asks that wait for an answer.
    pub waiting: usize,
}

/// The menu at the top right (and on a right-click).
#[derive(Debug, Clone, Serialize)]
pub struct Menu {
    /// Where the game server is.
    pub server: String,
    pub status_page: bool,
    pub server_log: bool,
    /// Which of the three ways to play is chosen: "local", "host" or "join" ("remote": none,
    /// the game server was named on the command line).
    pub mode: &'static str,
    /// While hosting: whether there is a join code to copy yet, and how friends reach this PC.
    pub hosting: Option<HostingMenu>,
    /// "Set up PSP" can be chosen: a memory stick that is not ready.
    pub set_up: bool,
    /// "Switch PSP-Connect off on the PSP" can be chosen.
    pub give_back: bool,
    /// The plugins that switching off turns back on.
    pub restorable: Vec<String>,
    /// The entry that makes the PSP's USB device usable, where the system has such a step,
    /// and whether it can be chosen now.
    pub driver: Option<(&'static str, bool)>,
}

#[derive(Debug, Clone, Serialize)]
pub struct HostingMenu {
    pub has_code: bool,
    pub reach: Vec<String>,
    /// Friends in this PC's game: they are disconnected if it stops hosting.
    pub friends: usize,
}

/// A demo screen's extras: the page starts with these.
#[derive(Debug, Clone, Serialize)]
pub struct DemoStart {
    pub entry: Option<EntryKind>,
    pub friends_page: bool,
    /// A toast that stays up.
    pub toast: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct Snapshot {
    pub version: &'static str,
    /// Set when the window shows a demo screen: nothing runs behind it.
    pub demo: Option<DemoStart>,
    pub dot: Dot,
    pub bar: String,
    /// The status screen; none while a PSP is connected.
    pub card: Option<Card>,
    /// The last thing that went wrong, under the card.
    pub notice: Option<String>,
    pub connected: Option<Connected>,
    pub footer: Footer,
    /// The footer as the Friends page has it: the join code goes with each invite there.
    pub friends_footer: Footer,
    pub friends: FriendsPart,
    pub menu: Menu,
    /// Short messages to show once each.
    pub toasts: Vec<String>,
    /// This PC's join code (while it hosts) and friend code (while friends are on): what the
    /// Copy buttons copy.
    pub join_code: Option<String>,
    pub friend_code: Option<String>,
    /// What Raven Suite Pro adds to friends, and how it gets onto this PC, for the dialog about it.
    pub pro_note: &'static str,
    pub pro_how: &'static str,
    /// The last paragraph of the About dialog.
    pub licence: &'static str,
    /// For the words of the Host dialog.
    pub host_port: u16,
    /// The longest name for friends.
    pub name_max: usize,
}

fn menu(st: &Status, os: Os) -> Menu {
    let stick = match &st.phase {
        Phase::MemoryStick(m) => Some(m),
        _ => None,
    };
    Menu {
        server: st.server.clone(),
        status_page: st.status_page.is_some(),
        server_log: st.server_log.is_some(),
        mode: match st.mode {
            Mode::Local => "local",
            Mode::Host { .. } => "host",
            Mode::Join(_) => "join",
            Mode::Remote(_) => "remote",
        },
        hosting: match &st.net {
            NetStatus::Hosting(h) => Some(HostingMenu { has_code: h.code.is_some(), reach: h.reach.clone(), friends: h.friends.len() }),
            _ => None,
        },
        set_up: stick.is_some_and(|m| m.embedded && !m.ready()),
        give_back: stick.is_some_and(|m| m.plugin == PluginState::Enabled || !m.restorable.is_empty()),
        restorable: stick.map(|m| m.restorable.clone()).unwrap_or_default(),
        driver: view::driver_menu_label(os).map(|label| (label, matches!(st.phase, Phase::DriverNeeded { .. }))),
    }
}

impl Snapshot {
    /// The window for the engine's status `st` and the friends' `fst` at the time `now`
    /// (seconds since 1970), as the window for `os` words it.
    pub fn of(st: &Status, fst: &Friends, now: u64, os: Os, demo: Option<DemoStart>, toasts: Vec<String>) -> Snapshot {
        let footer = view::footer(st);
        let mut friends_footer = footer.clone();
        if let Footer::Panel { code: code @ Some(_), lines, .. } = &mut friends_footer {
            *code = None;
            *lines = vec!["Invite friends from the list, or copy the join code from the menu at the top right.".into()];
        }
        Snapshot {
            version: pspconnect::edition::VERSION,
            demo,
            dot: view::dot(&st.phase),
            bar: view::bar_text_on(st, os),
            card: view::card_on(st, os),
            notice: st.notice.clone(),
            connected: match &st.phase {
                Phase::Connected(s) => {
                    let (title, body) = view::connected_text(s);
                    Some(Connected { title, body, rows: view::rows(st), chat: view::chat(st) })
                }
                _ => None,
            },
            footer,
            friends_footer,
            friends: FriendsPart {
                on: fst.on,
                name: fst.name.clone(),
                page: friends_view::page(fst, st, now),
                short_code: fst.code.as_deref().filter(|_| fst.on).map(friends::short_code),
                banners: friends_view::banners(fst, st),
                waiting: friends_view::waiting(fst),
            },
            menu: menu(st, os),
            toasts,
            join_code: own_join_code(st),
            friend_code: own_friend_code(fst),
            pro_note: friends_view::PRO_NOTE,
            pro_how: pspconnect::edition::HOW,
            licence: pspconnect::edition::LICENCE,
            host_port: HOST_PORT,
            name_max: friends::NAME_MAX,
        }
    }
}

/// This PC's join code, while it hosts and has one.
pub fn own_join_code(st: &Status) -> Option<String> {
    friends_view::join_code(st)
}

/// This PC's friend code, while friends are on.
pub fn own_friend_code(fst: &Friends) -> Option<String> {
    fst.code.clone().filter(|_| fst.on)
}

#[cfg(test)]
mod tests {
    use super::*;
    use pspconnect::demo;

    fn snapshot(screen: &str, os: Os) -> Snapshot {
        let d = demo::status(screen).unwrap_or_else(|| panic!("no demo screen {screen}"));
        Snapshot::of(&d.status, &d.friends, pspconnect::system::now(), os, None, Vec::new())
    }

    fn screens() -> Vec<&'static str> {
        demo::SCREENS.split(',').map(str::trim).collect()
    }

    /// Every demo screen becomes something the page can draw: a card or the connected view,
    /// and text that goes through as JSON.
    #[test]
    fn every_demo_screen_has_a_snapshot() {
        assert_eq!(screens().len(), 23);
        for screen in screens() {
            for os in [Os::Linux, Os::Macos, Os::Windows] {
                let s = snapshot(screen, os);
                assert!(s.card.is_some() != s.connected.is_some(), "{screen}");
                assert!(!s.bar.is_empty(), "{screen}");
                let json = serde_json::to_value(&s).unwrap();
                assert!(json["menu"]["server"].is_string() && json["friends"]["page"].is_object(), "{screen}");
            }
        }
    }

    #[test]
    fn the_page_gets_the_shapes_it_reads() {
        // A card's action: its label and what it does.
        let json = serde_json::to_value(snapshot("setup", Os::Linux)).unwrap();
        assert_eq!(json["card"]["action"], serde_json::json!(["Set up PSP", "SetUpPsp"]));
        assert_eq!(json["dot"], "Amber");
        assert_eq!(json["footer"]["Hint"].as_str().map(|t| t.starts_with("Playing on this PC")), Some(true));
        // Hosting: the footer's panel with the join code, the players, the chat.
        let json = serde_json::to_value(snapshot("chat", Os::Linux)).unwrap();
        let panel = &json["footer"]["Panel"];
        assert_eq!(panel["title"], "Hosting for friends");
        assert!(panel["code"].as_str().unwrap().starts_with("PSPC-"));
        assert_eq!(json["connected"]["rows"][0]["Game"], serde_json::json!(["BlazBlue: Continuum Shift II", "2 players"]));
        assert_eq!(json["connected"]["rows"][1]["Room"][0], "PSPCROOM");
        assert_eq!(json["connected"]["chat"][1], serde_json::json!({ "name": "You", "text": "GIVE ME A SEC", "own": true }));
        assert_eq!(json["menu"]["mode"], "host");
        assert_eq!(json["menu"]["hosting"]["has_code"], true);
        assert_eq!(json["menu"]["hosting"]["friends"], 1);
        // Friends: the page's rows with their buttons, and the footer without the code.
        let json = serde_json::to_value(snapshot("friends", Os::Linux)).unwrap();
        let on = &json["friends"]["page"]["On"];
        assert_eq!(on["add_locked"], false);
        assert!(on["rows"][0]["Section"].as_str().unwrap().starts_with("Friends"));
        assert_eq!(on["rows"][1]["Person"]["name"], "Sam");
        assert_eq!(on["rows"][1]["Person"]["buttons"][0]["label"], "Invite");
        assert_eq!(on["rows"][1]["Person"]["buttons"][0]["act"], "Invite");
        assert!(json["friends"]["short_code"].as_str().unwrap().starts_with("PSPF-"));
        assert!(json["friend_code"].as_str().unwrap().len() > json["friends"]["short_code"].as_str().unwrap().len());
        assert_eq!(json["join_code"], json["footer"]["Panel"]["code"]);
        assert!(json["friends_footer"]["Panel"]["code"].is_null());
        assert!(json["footer"]["Panel"]["code"].is_string());
        let json = serde_json::to_value(snapshot("friends-off", Os::Linux)).unwrap();
        assert_eq!(json["friends"]["page"]["Off"]["button"], "Turn on friends");
        assert!(json["friend_code"].is_null() && json["join_code"].is_null());
        // Banners: an invite to accept, and a friend asking.
        let json = serde_json::to_value(snapshot("invite", Os::Linux)).unwrap();
        assert!(json["friends"]["banners"][0]["Invite"]["join"].as_str().unwrap().starts_with("PSPC-"));
        assert_eq!(json["friends"]["waiting"], 1);
        let json = serde_json::to_value(snapshot("ask", Os::Linux)).unwrap();
        assert_eq!(json["friends"]["banners"][0]["Ask"]["can_invite"], true);
    }

    #[test]
    fn the_menu_offers_what_the_state_allows() {
        let m = snapshot("setup", Os::Linux).menu;
        assert!(m.set_up && m.give_back);
        assert_eq!(m.restorable, ["psp-projector.prx"]);
        assert_eq!(m.driver, Some(("Allow USB access", false)));
        assert_eq!((m.mode, m.status_page, m.server_log), ("local", true, false));
        let m = snapshot("ready", Os::Linux).menu;
        assert!(!m.set_up && m.give_back);
        assert_eq!(snapshot("driver", Os::Linux).menu.driver, Some(("Allow USB access", true)));
        assert_eq!(snapshot("driver", Os::Windows).menu.driver, Some(("Set up USB driver", true)));
        // A Mac has no such step.
        assert_eq!(snapshot("driver", Os::Macos).menu.driver, None);
        assert_eq!(snapshot("join", Os::Linux).menu.mode, "join");
        assert!(snapshot("waiting", Os::Linux).menu.hosting.is_none());
        assert!(!snapshot("waiting", Os::Linux).menu.set_up);
    }

    /// The demo screens that show a system's own step show this system's words.
    #[test]
    fn the_driver_screens_are_worded_for_linux() {
        let s = snapshot("driver", Os::Linux);
        assert_eq!(s.bar, "No USB access");
        assert!(s.card.unwrap().title.contains("this user may not use it yet"));
        let usb = snapshot("usb", Os::Macos).card.unwrap();
        assert!(usb.body.contains("Finder"));
    }
}
