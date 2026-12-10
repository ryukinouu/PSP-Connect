//! PSP-Connect, PC side: the USB link to the PSP, Windows driver and memory stick
//! setup, the relay that turns the PSP's channels into TCP connections, and hosting or
//! joining friends' games over the internet.
//! Used by `PSP-Connect` (the app window), `pspconnect` (the console app) and
//! `pspconnect-usbtest` (the USB link test).

pub mod chat;
pub mod console;
pub mod driver;
pub mod engine;
pub mod friends;
pub mod net;
pub mod pro;
pub mod psp;
pub mod reach;
pub mod relay;
pub mod server;
pub mod setup;
pub mod streamtest;
pub mod upnp;
pub mod usb;
