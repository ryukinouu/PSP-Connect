//! PSP-Connect: the app window.
//!
//! PSP ad hoc multiplayer over the internet through the USB cable. The window shows what
//! PSP-Connect is doing (the engine in the library does the work) in the style of the other
//! Raven Suite apps: one card at a time, with one action, and the players on the game
//! server while a PSP is connected.
//!
//!   PSP-Connect.exe [--server HOST] [--demo SCREEN [--shot FILE.png]]
//!
//! `--server HOST` relays to another aemu server instead of the one built in.
//! `--demo SCREEN` shows one screen with made-up data (the library's demo.rs) and does nothing else;
//! with `--shot FILE.png` it draws that screen into a picture file instead of showing it.

#![cfg_attr(windows, windows_subsystem = "windows")]

// What it says (view, friends_view) and the demo screens are in the library, shared with the
// window for Linux and macOS (desktop/).
#[cfg(windows)]
mod ui;

#[cfg(windows)]
fn main() {
    ui::main();
}

#[cfg(not(windows))]
fn main() {
    eprintln!("This is PSP-Connect's window for Windows. The one for Linux and macOS is in desktop/.");
    std::process::exit(1);
}
