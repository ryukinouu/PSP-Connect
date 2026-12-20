//! PSP-Connect, PC side: the USB link to the PSP, the setup of its USB device (a driver on
//! Windows, a udev rule on Linux) and of its memory stick, the relay that turns the PSP's
//! channels into TCP connections, and hosting or joining friends' games over the internet.
//! Used by `PSP-Connect` (the app window: src/bin/window on Windows, desktop/ on Linux and
//! macOS), `pspconnect` (the console app) and `pspconnect-usbtest` (the USB link test).

pub mod chat;
pub mod console;
pub mod demo;
pub mod driver;
pub mod edition;
pub mod engine;
pub mod friends;
pub mod friends_view;
pub mod mounts;
pub mod net;
pub mod presence;
/// Raven Suite Pro's entitlement, which the Pro version checks.
#[cfg(feature = "pro")]
#[path = "../../../pro/app/entitlement.rs"]
pub mod pro;
pub mod psp;
pub mod reach;
pub mod relay;
pub mod rooms;
pub mod server;
pub mod setup;
pub mod streamtest;
pub mod system;
#[cfg(unix)]
pub mod unix;
pub mod upnp;
pub mod usb;
pub mod view;
