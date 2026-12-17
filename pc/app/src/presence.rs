//! Tells the Raven Suite hub which game the PSP plays, so that the hub can show it in Discord
//! (Rich Presence).
//!
//! While a PSP is connected and its game's product code is known (the game logs in to the ad
//! hoc lobby with it), the file `presence/connect.json` in the hub's folder
//! ([`crate::system::hub_dir`], where the hub keeps its settings) holds one JSON object:
//!
//! ```json
//! {"v":1,"id":"ULUS10391","title":"Monster Hunter Freedom Unite","since":1797200000}
//! ```
//!
//! `id` is the product code as four capital letters and five digits, `title` the game's name
//! as the game server lists it (`null` until it is known), and `since` the time the game was
//! first seen, in Unix seconds: it stays while the same game runs. The file is there only
//! while the game is: it is removed when the PSP disconnects and when the app closes, and one
//! left by a run that ended some other way is removed at the next start.
//!
//! The hub is the only reader, so where its folder is missing nothing is written or made.
//! Nothing here goes online, and nothing that goes wrong is shown or stops anything: the worst
//! is that Discord does not show the game. A demo screen runs no engine, so it writes nothing.

use std::io::ErrorKind;
use std::path::{Path, PathBuf};

use serde::Serialize;

use crate::engine::Game;

/// The folder in the hub's folder, and PSP-Connect's file in it.
const FOLDER: &str = "presence";
const FILE: &str = "connect.json";
/// Seconds until a write or a removal that did not work is tried again.
const RETRY: u64 = 5;

/// A product code as the file has it: four capital letters and five digits (`ULUS10391`), also
/// from small letters or with the hyphen of `ULUS-10391`. None for anything else.
pub fn product_id(code: &str) -> Option<String> {
    let code = code.trim();
    let (letters, digits) = (code.get(..4)?, code.get(4..)?);
    let digits = digits.strip_prefix('-').unwrap_or(digits);
    let fits = letters.bytes().all(|b| b.is_ascii_alphabetic()) && digits.len() == 5 && digits.bytes().all(|b| b.is_ascii_digit());
    fits.then(|| format!("{}{digits}", letters.to_ascii_uppercase()))
}

/// The game server's name for the game with this product code, found as the Friends page
/// finds it ([`crate::friends_view::playing`]). The server lists a game it has no name for
/// under its code: that is not a name.
pub fn title(games: &[Game], product: &str) -> Option<String> {
    let game = games.iter().find(|g| g.ids.iter().any(|i| i == product))?;
    let name = game.name.trim();
    (!name.is_empty() && !game.ids.iter().any(|i| i == name)).then(|| name.to_string())
}

/// The file's fields, in the order they are written.
#[derive(Serialize)]
struct Fields<'a> {
    v: u32,
    id: &'a str,
    title: Option<&'a str>,
    since: u64,
}

/// The file's text (format 1), for a code from [`product_id`].
pub fn json(id: &str, title: Option<&str>, since: u64) -> String {
    serde_json::to_string(&Fields { v: 1, id, title, since }).expect("JSON")
}

/// The game the PSP plays, as the file has it.
struct Playing {
    id: String,
    title: Option<String>,
    since: u64,
}

/// Keeps the file as it should be. [`Presence::show`] is told what the PSP plays as often as
/// that is looked at; the file is touched only when what it says changes.
pub struct Presence {
    /// The hub's folder, if the system says where it would be.
    hub: Option<PathBuf>,
    game: Option<Playing>,
    /// The file's text as it is now (None: there is no file).
    written: Option<String>,
    /// When writing or removing the file last did not work.
    failed: Option<u64>,
}

impl Presence {
    /// For the hub's folder `hub`. A file left there by a run that did not end by itself (the
    /// PC switched off, the program ended from outside) is removed: no game is known yet.
    pub fn new(hub: Option<PathBuf>) -> Presence {
        if let Some(hub) = &hub {
            let _ = remove(hub);
        }
        Presence { hub, game: None, written: None, failed: None }
    }

    /// What holds now: the product code the PSP's game logged in with (None: no game is
    /// known), the game's name if it is known, and the time in Unix seconds. A code that is
    /// not a product code counts as no game.
    pub fn show(&mut self, product: Option<&str>, title: Option<&str>, now: u64) {
        let title = title.map(str::to_string);
        self.game = product.and_then(product_id).map(|id| match self.game.take() {
            // The same game still: it keeps its time, and its name once that was known (the
            // game server lists a game only while someone is in its lobby).
            Some(was) if was.id == id => Playing { title: title.or(was.title), ..was },
            _ => Playing { id, title, since: now },
        });
        let want = self.game.as_ref().map(|g| json(&g.id, g.title.as_deref(), g.since));
        if want == self.written || self.failed.is_some_and(|at| now.abs_diff(at) < RETRY) {
            return;
        }
        self.failed = if self.put(want) { None } else { Some(now) };
    }

    /// No game any more: the PSP disconnected, or the app closes. Removes the file at once.
    pub fn clear(&mut self) {
        self.game = None;
        self.failed = None;
        if self.written.is_some() {
            self.put(None);
        }
    }

    /// Makes the file say `want` (None: no file). False if that did not work.
    fn put(&mut self, want: Option<String>) -> bool {
        let Some(hub) = &self.hub else { return false };
        let done = match &want {
            Some(text) => write(hub, text),
            None => remove(hub),
        };
        if done.is_ok() {
            self.written = want;
        }
        done.is_ok()
    }
}

/// The file does not outlast the engine, however that ends.
impl Drop for Presence {
    fn drop(&mut self) {
        self.clear();
    }
}

/// Writes the file whole: a new file beside it, renamed over it, so that the hub never reads
/// half of one. The `presence` folder is made if it is missing, the hub's own folder never:
/// `create_dir` makes one folder only, so without the hub's it fails, and so does the write.
fn write(hub: &Path, text: &str) -> std::io::Result<()> {
    let dir = hub.join(FOLDER);
    let _ = std::fs::create_dir(&dir);
    let (file, tmp) = (dir.join(FILE), dir.join(format!("{FILE}.tmp")));
    std::fs::write(&tmp, text)?;
    std::fs::rename(&tmp, &file).inspect_err(|_| {
        let _ = std::fs::remove_file(&tmp);
    })
}

/// Removes the file; that there is none is as good.
fn remove(hub: &Path) -> std::io::Result<()> {
    match std::fs::remove_file(hub.join(FOLDER).join(FILE)) {
        Err(e) if e.kind() != ErrorKind::NotFound => Err(e),
        _ => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MHFU: &str = "Monster Hunter Freedom Unite";

    /// A folder that stands in for the hub's.
    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("pspconnect-presence-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn file(hub: &Path) -> PathBuf {
        hub.join("presence").join("connect.json")
    }

    fn read(hub: &Path) -> Option<String> {
        std::fs::read_to_string(file(hub)).ok()
    }

    /// The names of what is in the `presence` folder.
    fn listed(hub: &Path) -> Vec<String> {
        let mut names: Vec<String> = std::fs::read_dir(hub.join("presence"))
            .map(|entries| entries.flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect())
            .unwrap_or_default();
        names.sort();
        names
    }

    #[test]
    fn product_codes_are_four_capitals_and_five_digits() {
        assert_eq!(product_id("ULUS10391").as_deref(), Some("ULUS10391"));
        assert_eq!(product_id("ULUS-10391").as_deref(), Some("ULUS10391"));
        assert_eq!(product_id(" npjh50355\n").as_deref(), Some("NPJH50355"));
        for odd in ["", "ULUS", "ULUS1039", "ULUS103910", "ULU510391", "ULUS1039A", "ULUS--10391", "ULUS 10391", "UL-US10391"] {
            assert_eq!(product_id(odd), None, "{odd:?}");
        }
        // Letters and digits of other alphabets are not the PSP's.
        for odd in ["\u{dc}LUS10391", "ULU\u{e9}0391", "ULUS1039\u{661}", "ULUS\u{ff11}0391"] {
            assert_eq!(product_id(odd), None, "{odd:?}");
        }
    }

    #[test]
    fn the_file_is_one_json_object() {
        assert_eq!(
            json("ULUS10391", Some(MHFU), 1797200000),
            r#"{"v":1,"id":"ULUS10391","title":"Monster Hunter Freedom Unite","since":1797200000}"#
        );
        assert_eq!(json("ULES00982", None, 5), r#"{"v":1,"id":"ULES00982","title":null,"since":5}"#);
        // A name is written as JSON takes it, whatever is in it.
        let name = "\"Tales\" \\ \u{30e2}\u{30f3}\u{30cf}\u{30f3}\n";
        let read: serde_json::Value = serde_json::from_str(&json("NPJH50355", Some(name), 1)).unwrap();
        assert_eq!(read, serde_json::json!({ "v": 1, "id": "NPJH50355", "title": name, "since": 1 }));
    }

    #[test]
    fn the_title_is_the_game_servers_name_for_the_game() {
        let game = |name: &str, ids: &[&str]| Game {
            name: name.into(),
            ids: ids.iter().map(|i| i.to_string()).collect(),
            players: 1,
            rooms: Vec::new(),
        };
        let games = [
            game("BlazBlue: Continuum Shift II", &["NPJH50355", "ULUS10579"]),
            game("ULES00982", &["ULES00982", "ULUS10300"]),
            game(" ", &["NPJH50001"]),
        ];
        assert_eq!(title(&games, "ULUS10579").as_deref(), Some("BlazBlue: Continuum Shift II"));
        assert_eq!(title(&games, "ULES00982"), None, "listed under its code: the server has no name for it");
        assert_eq!(title(&games, "ULUS10300"), None, "the same game under its other code");
        assert_eq!(title(&games, "NPJH50001"), None);
        assert_eq!(title(&games, "ULUS10391"), None, "not listed");
        assert_eq!(title(&[], "ULUS10579"), None);
    }

    #[test]
    fn written_once_and_again_only_when_it_says_something_new() {
        let hub = scratch("writes");
        let mut p = Presence::new(Some(hub.clone()));
        p.show(None, None, 90);
        assert!(!hub.join("presence").exists(), "no game: nothing yet");

        p.show(Some("ULUS10391"), None, 100);
        assert_eq!(read(&hub).as_deref(), Some(r#"{"v":1,"id":"ULUS10391","title":null,"since":100}"#));
        assert_eq!(listed(&hub), ["connect.json"], "the file it was written as is gone");

        // The same, later: the file is left alone (a mark in it stays).
        std::fs::write(file(&hub), "mark").unwrap();
        p.show(Some("ULUS10391"), None, 101);
        p.show(Some("ULUS-10391"), None, 160);
        assert_eq!(read(&hub).as_deref(), Some("mark"));

        // The name is known now: written again, with the time the game was first seen.
        p.show(Some("ULUS10391"), Some(MHFU), 161);
        let named = r#"{"v":1,"id":"ULUS10391","title":"Monster Hunter Freedom Unite","since":100}"#;
        assert_eq!(read(&hub).as_deref(), Some(named));
        // The game leaves the lobby and the server lists it no longer: the name stays.
        std::fs::write(file(&hub), "mark").unwrap();
        p.show(Some("ULUS10391"), None, 200);
        p.show(Some("ULUS10391"), Some(MHFU), 201);
        assert_eq!(read(&hub).as_deref(), Some("mark"));

        // Another game: its own time, and no name yet.
        p.show(Some("NPJH50355"), None, 300);
        assert_eq!(read(&hub).as_deref(), Some(r#"{"v":1,"id":"NPJH50355","title":null,"since":300}"#));
        // The first one again is new again.
        p.show(Some("ULUS10391"), Some(MHFU), 400);
        assert_eq!(read(&hub).as_deref(), Some(named.replace("100", "400").as_str()));
        assert_eq!(listed(&hub), ["connect.json"]);
        drop(p);
        std::fs::remove_dir_all(hub).unwrap();
    }

    #[test]
    fn removed_when_the_game_is_not_known_any_more() {
        let hub = scratch("removes");
        let mut p = Presence::new(Some(hub.clone()));
        p.show(Some("ULUS10391"), Some(MHFU), 100);
        assert!(file(&hub).is_file());
        // No product code any more.
        p.show(None, None, 101);
        assert!(!file(&hub).exists());
        // The same game after that is seen anew.
        p.show(Some("ULUS10391"), None, 150);
        assert_eq!(read(&hub).as_deref(), Some(r#"{"v":1,"id":"ULUS10391","title":null,"since":150}"#));
        // Something that is not a product code is no game.
        p.show(Some("HOMEBREW"), Some("A homebrew"), 151);
        assert!(!file(&hub).exists());
        // The PSP disconnects.
        p.show(Some("ULUS10391"), None, 160);
        assert!(file(&hub).is_file());
        p.clear();
        assert!(!file(&hub).exists());
        p.clear();
        // The engine ends while a game is on.
        p.show(Some("ULUS10391"), None, 170);
        assert!(file(&hub).is_file());
        drop(p);
        assert!(!file(&hub).exists());
        assert!(hub.join("presence").is_dir(), "the folder stays for the next time");
        std::fs::remove_dir_all(hub).unwrap();
    }

    #[test]
    fn a_file_left_by_an_earlier_run_is_removed_at_the_start() {
        let hub = scratch("leftover");
        std::fs::create_dir(hub.join("presence")).unwrap();
        std::fs::write(file(&hub), json("ULUS10391", Some(MHFU), 100)).unwrap();
        // The hub's other files are not this module's.
        std::fs::write(hub.join("entitlement.json"), "{}").unwrap();
        std::fs::write(hub.join("presence").join("project.json"), "{}").unwrap();
        let p = Presence::new(Some(hub.clone()));
        assert!(!file(&hub).exists());
        drop(p);
        assert_eq!(listed(&hub), ["project.json"]);
        assert!(hub.join("entitlement.json").is_file());
        std::fs::remove_dir_all(hub).unwrap();
    }

    #[test]
    fn nothing_is_made_where_the_hub_is_not_installed() {
        let base = scratch("no-hub");
        let hub = base.join("Raven Suite");
        let mut p = Presence::new(Some(hub.clone()));
        p.show(Some("ULUS10391"), None, 100);
        p.show(Some("ULUS10391"), Some(MHFU), 100 + RETRY);
        assert!(!hub.exists(), "the hub's folder is not made");
        p.clear();
        assert!(!hub.exists());

        // The hub is installed while a game runs: the file comes with the next try.
        p.show(Some("ULUS10391"), None, 200);
        std::fs::create_dir(&hub).unwrap();
        p.show(Some("ULUS10391"), None, 200 + RETRY - 1);
        assert_eq!(read(&hub), None, "not tried again that soon");
        p.show(Some("ULUS10391"), None, 200 + RETRY);
        assert_eq!(read(&hub).as_deref(), Some(r#"{"v":1,"id":"ULUS10391","title":null,"since":200}"#));
        drop(p);

        // A system that does not say where the hub's folder is: nothing to do.
        let mut nowhere = Presence::new(None);
        nowhere.show(Some("ULUS10391"), Some(MHFU), 100);
        nowhere.clear();
        std::fs::remove_dir_all(base).unwrap();
    }

    #[test]
    fn what_goes_wrong_is_passed_over_and_tried_again_later() {
        let hub = scratch("in-the-way");
        // Something else where the folder should be: the file cannot be written.
        std::fs::write(hub.join("presence"), "in the way").unwrap();
        let mut p = Presence::new(Some(hub.clone()));
        p.show(Some("ULUS10391"), Some(MHFU), 100);
        assert_eq!(std::fs::read_to_string(hub.join("presence")).unwrap(), "in the way");
        // It is out of the way a moment later; the next try is a few seconds on.
        std::fs::remove_file(hub.join("presence")).unwrap();
        p.show(Some("ULUS10391"), Some(MHFU), 101);
        assert!(!hub.join("presence").exists());
        p.show(Some("ULUS10391"), Some(MHFU), 100 + RETRY);
        assert_eq!(read(&hub), Some(json("ULUS10391", Some(MHFU), 100)));
        // When the PSP disconnects there is no waiting.
        std::fs::remove_dir_all(hub.join("presence")).unwrap();
        std::fs::write(hub.join("presence"), "in the way").unwrap();
        p.show(Some("NPJH50355"), None, 300);
        std::fs::remove_file(hub.join("presence")).unwrap();
        std::fs::create_dir(hub.join("presence")).unwrap();
        std::fs::write(file(&hub), "the file of before").unwrap();
        p.clear();
        assert!(!file(&hub).exists());
        std::fs::remove_dir_all(hub).unwrap();
    }
}
