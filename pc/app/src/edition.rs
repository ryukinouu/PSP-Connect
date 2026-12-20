//! Which version of PSP-Connect this is: the base version, or the Pro version, which has what
//! Raven Suite Pro adds (finding open rooms for the PSP's game) built in.

/// Whether this is the Pro version.
pub const PRO: bool = cfg!(feature = "pro");

/// The version as the program shows it: "1.1.0", or "1.1.0 Pro".
pub const VERSION: &str = if PRO { concat!(env!("CARGO_PKG_VERSION"), " Pro") } else { env!("CARGO_PKG_VERSION") };

/// Whether finding rooms is on: in the Pro version, on a PC whose Raven Suite has Pro. An
/// entitlement from before Find players names friends, which were Pro then: it counts too.
pub fn find_players() -> bool {
    #[cfg(feature = "pro")]
    return crate::pro::unlocked(crate::pro::FIND_PLAYERS) || crate::pro::unlocked(crate::pro::FRIENDS);
    #[cfg(not(feature = "pro"))]
    return false;
}

/// How Raven Suite Pro's part gets onto this PC, said after what it is.
pub const HOW: &str = if PRO {
    "Raven Suite Pro is switched on in the Raven Suite hub, which shows the way to get it."
} else {
    "Raven Suite installs the Pro version of PSP-Connect once Pro is on."
};

/// The last paragraph of "About PSP-Connect".
#[cfg(not(feature = "pro"))]
pub const LICENCE: &str = "PSP-Connect is free software under the GNU GPL, version 3 or later. It includes aemu \
(its ad hoc modules and the aemu_postoffice server) by Kethen and contributors.";
#[cfg(feature = "pro")]
pub use crate::pro::LICENCE;
