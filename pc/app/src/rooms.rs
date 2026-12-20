//! Rooms that players can find. A host lists its room for the game its PSP plays, and finders
//! look it up. There is no server: the room's address is announced in BitTorrent's DHT under a
//! key made from the game's product code, the way a torrent client says it has a file, and a
//! finder asks each address about its room directly (`pspconnect_tunnel::ask`). The friends
//! thread (friends.rs) does both, while friends are on. Listing a room is free; finding rooms is
//! part of Raven Suite Pro, in the Pro version (pro/app/rooms_pro.rs).

use std::sync::{Arc, OnceLock};

use pspconnect_tunnel::code::JoinCode;
use pspconnect_tunnel::host::RoomControls;
use serde::{Deserialize, Serialize};

/// The room controls of this app's host: what finders are told, the lock, who was removed.
pub fn controls() -> Arc<RoomControls> {
    static CONTROLS: OnceLock<Arc<RoomControls>> = OnceLock::new();
    CONTROLS.get_or_init(Default::default).clone()
}

/// The DHT key that rooms for a game are announced under: the same on every PC for the same
/// product code (such as ULUS10579).
pub fn topic(product: &str) -> [u8; 20] {
    let text = format!("raven-suite/connect/rooms/1/{}", product.trim().to_ascii_uppercase());
    let digest = ring::digest::digest(&ring::digest::SHA256, text.as_bytes());
    digest.as_ref()[..20].try_into().unwrap()
}

/// What the window tells the friends thread: the PSP's game, and this PC's room while it hosts.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Here {
    /// The game's product code, once the PSP plays one.
    pub product: Option<String>,
    /// The game's name, when the game server knows it.
    pub title: Option<String>,
    /// This PC's join code, while it hosts.
    pub join: Option<String>,
}

impl Here {
    /// The UDP port this PC's room is reached on, while it hosts.
    pub fn port(&self) -> Option<u16> {
        JoinCode::parse(self.join.as_deref()?).ok().map(|c| c.port)
    }
}

/// What a listed room tells finders, besides how many play.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Listing {
    pub v: u32,
    /// The host's name (the one friends see).
    pub name: String,
    /// The game's product code.
    pub game: String,
    #[serde(default)]
    pub title: Option<String>,
    /// The room's join code.
    pub join: String,
}

impl Listing {
    pub fn to_bytes(&self) -> Vec<u8> {
        serde_json::to_vec(self).expect("JSON")
    }

    pub fn from_bytes(bytes: &[u8]) -> Option<Listing> {
        serde_json::from_slice(bytes).ok()
    }
}

/// An open room found for the PSP's game.
#[derive(Debug, Clone, PartialEq)]
pub struct OpenRoom {
    pub name: String,
    pub title: Option<String>,
    /// PCs in the room and the most it takes, the host's included.
    pub players: u8,
    pub max: u8,
    /// Milliseconds.
    pub ping: u32,
    pub join: String,
}

/// Rooms as the window shows them.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Rooms {
    /// This PC lists its room: asked each time it hosts, and off once it stops.
    pub list: bool,
    /// This PC's room takes no new players.
    pub locked: bool,
    /// The product code of the game the open rooms are for.
    pub game: Option<String>,
    pub found: Vec<OpenRoom>,
    /// A look for the game's rooms has finished.
    pub looked: bool,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_game_has_one_key_on_every_pc() {
        assert_eq!(topic("ULUS10579"), topic(" ulus10579 "));
        assert_ne!(topic("ULUS10579"), topic("NPJH50355"));
    }

    #[test]
    fn a_listing_reads_back() {
        let l = Listing { v: 1, name: "Ana".into(), game: "ULUS10579".into(), title: Some("BlazBlue".into()), join: "PSPC-X".into() };
        assert_eq!(Listing::from_bytes(&l.to_bytes()), Some(l));
        assert_eq!(Listing::from_bytes(b"not json"), None);
    }
}
