// Part of PSP-Connect Pro. Copyright (C) 2026 Mahir Hassan. Licensed under GPL-3.0-or-later (see LICENSE).

//! What Raven Suite Pro adds to rooms (pc/app/src/rooms.rs, run by the worker of
//! pc/app/src/friends.rs): Find players, the open rooms for the game the PSP plays. The DHT
//! gives the addresses announced for the game; each is asked about its room, and only an answer
//! for the same game, whose join code names the certificate the host showed, counts.

use pspconnect_tunnel::ask::{ask_all, Answer};
use pspconnect_tunnel::code::JoinCode;

use super::*;
use crate::rooms::{topic, OpenRoom};

/// How long rooms have to answer.
const ANSWER_WITHIN: Duration = Duration::from_secs(4);

impl Worker {
    /// Looks for the open rooms of the PSP's game when it is time: with Raven Suite Pro, while
    /// this PC does not host.
    pub(super) fn find_rooms(&mut self, now: Instant) {
        if self.finding || self.find_at > now || self.here.join.is_some() || !(self.pro)() {
            return;
        }
        let (Some(product), Some(store)) = (self.here.product.clone(), self.store.clone()) else { return };
        self.finding = true;
        self.find_at = now + self.timing.find;
        let tx = self.sender.clone();
        thread::spawn(move || {
            let addrs = store.lookup(&topic(&product));
            let found = open_rooms(&product, ask_all(&addrs, ANSWER_WITHIN));
            let _ = tx.send(Event::Done(Job::Find(product), Outcome::Rooms(found)));
        });
    }
}

/// The answers that are rooms for `product` with the host's own join code, nearest first. A join
/// code without an IPv4 address gets the one the room answered on.
pub(super) fn open_rooms(product: &str, answers: Vec<Answer>) -> Vec<OpenRoom> {
    let mut rooms: Vec<OpenRoom> = Vec::new();
    for a in answers {
        let Some(listing) = Listing::from_bytes(&a.room.listing) else { continue };
        if !listing.game.trim().eq_ignore_ascii_case(product.trim()) {
            continue;
        }
        let Ok(mut code) = JoinCode::parse(&listing.join) else { continue };
        if code.fingerprint != a.fingerprint {
            continue;
        }
        if let (None, SocketAddr::V4(v4)) = (code.v4, a.addr) {
            code.v4 = Some(*v4.ip());
        }
        let join = code.to_text();
        if rooms.iter().any(|r| r.join == join) {
            continue;
        }
        rooms.push(OpenRoom {
            name: clean_name(&listing.name),
            title: listing.title.map(|t| t.chars().take(120).collect()),
            players: a.room.players,
            max: a.room.max,
            ping: a.rtt.as_millis().min(9999) as u32,
            join,
        });
    }
    rooms.sort_by_key(|r| r.ping);
    rooms
}

#[cfg(test)]
mod tests {
    use std::net::Ipv4Addr;

    use pspconnect_tunnel::host::{new_secret, Host, HostConfig};
    use pspconnect_tunnel::tls::Identity as HostKey;
    use pspconnect_tunnel::wire::Room;

    use super::super::tests::{code, fast, pc, pc_with, wait};
    use super::super::*;
    use super::{open_rooms, Answer, JoinCode};

    fn answer(addr: &str, fingerprint: [u8; 16], listing: &Listing, ms: u64) -> Answer {
        Answer {
            addr: addr.parse().unwrap(),
            fingerprint,
            rtt: Duration::from_millis(ms),
            room: Room { players: 2, max: 16, listing: listing.to_bytes() },
        }
    }

    #[test]
    fn only_the_hosts_own_answers_for_the_game_count() {
        // A code with no IPv4 address has an IPv6 one.
        let v6 = |v4: Option<Ipv4Addr>| v4.is_none().then_some(std::net::Ipv6Addr::LOCALHOST);
        let join = |fingerprint, v4| JoinCode { v4, v6: v6(v4), port: 27320, fingerprint, secret: [3; 10] }.to_text();
        let listing = |name: &str, game: &str, join: String| Listing { v: 1, name: name.into(), game: game.into(), title: Some("BlazBlue".into()), join };
        let rooms = open_rooms(
            "ULUS10579",
            vec![
                answer("1.2.3.4:27320", [1; 16], &listing("Far", "ULUS10579", join([1; 16], Some(Ipv4Addr::new(1, 2, 3, 4)))), 120),
                answer("5.6.7.8:27320", [2; 16], &listing("Near", "ulus10579", join([2; 16], None)), 30),
                // Another game, a join code for another host, and no listing at all.
                answer("9.9.9.9:27320", [3; 16], &listing("Other", "NPJH50355", join([3; 16], None)), 10),
                answer("9.9.9.8:27320", [4; 16], &listing("Fake", "ULUS10579", join([1; 16], None)), 10),
                Answer { room: Room { players: 1, max: 2, listing: b"junk".to_vec() }, ..answer("9.9.9.7:1", [5; 16], &listing("x", "y", String::new()), 1) },
            ],
        );
        assert_eq!(rooms.iter().map(|r| (r.name.as_str(), r.ping)).collect::<Vec<_>>(), [("Near", 30), ("Far", 120)]);
        // The room with no IPv4 address in its code gets the one it answered on.
        assert_eq!(JoinCode::parse(&rooms[0].join).unwrap().v4, Some(Ipv4Addr::new(5, 6, 7, 8)));
        assert_eq!((rooms[1].players, rooms[1].max, rooms[1].title.as_deref()), (2, 16, Some("BlazBlue")));
    }

    /// Ana hosts and lists her room; Ben, with Pro, finds it and can join it; Cai, without Pro,
    /// finds nothing. Locked, Ana's room is no longer found.
    #[test]
    fn a_listed_room_is_found_with_pro() {
        let store: Arc<dyn Store> = Arc::new(Memory::default());
        let controls = Arc::new(RoomControls::default());
        let key = HostKey::generate().unwrap();
        let secret = new_secret().unwrap();
        let host = Host::start(HostConfig {
            listen: vec!["127.0.0.1:0".parse().unwrap()],
            identity: key.clone(),
            secret,
            name: "Ana's PC".into(),
            targets: Vec::new(),
            max_peers: 15,
            controls: controls.clone(),
        })
        .unwrap();
        let join = JoinCode { v4: Some(Ipv4Addr::LOCALHOST), v6: None, port: host.port(), fingerprint: key.fingerprint(), secret }.to_text();
        let ana = pc_with("rooms", "Ana", store.clone(), false, fast(), controls.clone());
        let ben = pc("rooms", "Ben", store.clone(), true, fast());
        let cai = pc("rooms", "Cai", store.clone(), false, fast());
        for f in [&ana, &ben, &cai] {
            code(f);
        }
        let here = Here { product: Some("ULUS10579".into()), title: Some("BlazBlue".into()), join: None };
        ben.send(Do::Here(here.clone()));
        cai.send(Do::Here(here.clone()));
        // Hosting, not listed yet: nothing is told.
        ana.send(Do::Here(Here { join: Some(join.clone()), ..here.clone() }));
        wait(&ben, 10, "Ben looked", |s| s.rooms.looked && s.rooms.found.is_empty());
        assert!(controls.listing().is_none());
        ana.send(Do::ListRoom(true));
        let (s, _) = wait(&ben, 10, "Ben finds Ana's room", |s| !s.rooms.found.is_empty());
        let room = &s.rooms.found[0];
        assert_eq!((room.name.as_str(), room.title.as_deref(), room.players, room.max), ("Ana", Some("BlazBlue"), 1, 16));
        assert_eq!(room.join, join);
        thread::sleep(Duration::from_millis(500));
        assert!(!cai.poll().rooms.looked, "no finding without Pro");
        // Locked: not found any more.
        ana.send(Do::LockRoom(true));
        wait(&ben, 10, "Ana's room gone", |s| s.rooms.looked && s.rooms.found.is_empty());
        ana.send(Do::LockRoom(false));
        wait(&ben, 10, "found again", |s| !s.rooms.found.is_empty());
        // Ana stops hosting: her room is not listed.
        ana.send(Do::Here(here));
        wait(&ana, 10, "Ana's listing gone", |_| controls.listing().is_none());
        for f in [ana, ben, cai] {
            f.stop();
        }
        host.stop();
    }
}
