//! The command line, the same as the Windows window's:
//!
//!   PSP-Connect [--server HOST] [--demo SCREEN]
//!
//! `--server HOST` relays to another aemu server instead of the one built in.
//! `--demo SCREEN` shows one screen with made-up data (the library's demo.rs) and does nothing
//! else: no game server, no USB, no files changed.

use pspconnect::demo::{self, Demo};
use pspconnect::net::Mode;

/// What the window shows: the engine's work, or a demo screen.
pub enum Start {
    /// The mode: from the command line, else as chosen last time.
    Engine(Option<Mode>),
    Demo(Box<Demo>),
}

pub const USAGE: &str = "Usage: PSP-Connect [--server HOST] [--demo SCREEN]";

pub fn parse(args: impl IntoIterator<Item = String>) -> Result<Start, String> {
    let mut start = Start::Engine(None);
    let mut it = args.into_iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--server" => match it.next() {
                Some(h) if !h.is_empty() => start = Start::Engine(Some(Mode::Remote(h))),
                _ => return Err(format!("--server needs a host name or address.\n\n{USAGE}")),
            },
            "--demo" => match it.next().and_then(|s| demo::status(&s)) {
                Some(demo) => start = Start::Demo(Box::new(demo)),
                None => return Err(format!("--demo needs one of: {}.\n\n{USAGE}", demo::SCREENS)),
            },
            // What macOS adds when the app is opened from Finder.
            psn if psn.starts_with("-psn_") => {}
            other => return Err(format!("Unknown option {other}.\n\n{USAGE}")),
        }
    }
    Ok(start)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse_words(words: &[&str]) -> Result<Start, String> {
        parse(words.iter().map(|w| w.to_string()))
    }

    #[test]
    fn reads_the_options() {
        assert!(matches!(parse_words(&[]), Ok(Start::Engine(None))));
        assert!(matches!(parse_words(&["--server", "example.org"]), Ok(Start::Engine(Some(Mode::Remote(h)))) if h == "example.org"));
        assert!(matches!(parse_words(&["--demo", "friends"]), Ok(Start::Demo(d)) if d.friends_page));
        assert!(matches!(parse_words(&["-psn_0_12345"]), Ok(Start::Engine(None))));
    }

    #[test]
    fn says_what_is_wrong() {
        let said = |words: &[&str]| parse_words(words).err().unwrap();
        assert!(said(&["--server"]).starts_with("--server needs"));
        assert!(said(&["--demo", "nothing"]).contains("waiting, usb, setup"));
        assert!(said(&["--demo"]).contains("--demo needs one of"));
        assert!(said(&["--what"]).starts_with("Unknown option --what."));
        assert!(said(&["--what"]).ends_with(USAGE));
    }
}
