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
//! `--demo SCREEN` shows one screen with made-up data (see demo.rs) and does nothing else;
//! with `--shot FILE.png` it draws that screen into a picture file instead of showing it.

#![cfg_attr(windows, windows_subsystem = "windows")]

#[cfg_attr(not(windows), allow(dead_code))]
mod view;

#[cfg_attr(not(windows), allow(dead_code))]
mod friends_view;

#[cfg(windows)]
mod demo;
#[cfg(windows)]
mod ui;

#[cfg(windows)]
fn main() {
    ui::main();
}

#[cfg(not(windows))]
fn main() {
    eprintln!("PSP-Connect's window runs on Windows. Use pspconnect (the console app) here.");
    std::process::exit(1);
}
