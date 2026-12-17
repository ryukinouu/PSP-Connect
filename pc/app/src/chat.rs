//! The chat of the game's ad hoc lobby, for the window: what the player writes in the in-game
//! menu on the PSP, and what the others in the room write.
//!
//! Nothing is asked of the game server for this. The PSP's lobby connection passes through
//! this app anyway (see [`pspconnect_link::bridge`]), so the app reads along: the lobby
//! protocol (aemu's, PRO online's adhocctl protocol, version 1) is a row of packets that start
//! with a byte saying which, each kind of a fixed length. That works the same whether the
//! server is the one on this PC, a friend's through the tunnel, or another one.

use std::collections::HashMap;
use std::sync::mpsc::Sender;

use pspconnect_link::bridge::{Passing, Tap};

/// Who wrote a line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Who {
    /// The player on this PSP.
    Me,
    /// Someone else in the room, or the game server ("Server").
    Player(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Line {
    pub who: Who,
    pub text: String,
}

const OP_PING: u8 = 0;
const OP_LOGIN: u8 = 1;
const OP_CONNECT: u8 = 2;
const OP_DISCONNECT: u8 = 3;
const OP_SCAN: u8 = 4;
const OP_SCAN_COMPLETE: u8 = 5;
const OP_CONNECT_BSSID: u8 = 6;
const OP_CHAT: u8 = 7;

const MAC: usize = 6;
const NICKNAME: usize = 128;
const GROUP: usize = 8;
const PRODUCT: usize = 9;
const MESSAGE: usize = 64;

/// How long a packet from the PSP is, by its first byte (None: not a packet of this protocol).
fn from_psp_len(opcode: u8) -> Option<usize> {
    Some(match opcode {
        OP_PING | OP_DISCONNECT | OP_SCAN => 1,
        OP_LOGIN => 1 + MAC + NICKNAME + PRODUCT,
        OP_CONNECT => 1 + GROUP,
        OP_CHAT => 1 + MESSAGE,
        _ => return None,
    })
}

/// How long a packet for the PSP is.
fn to_psp_len(opcode: u8) -> Option<usize> {
    Some(match opcode {
        OP_CONNECT => 1 + NICKNAME + MAC + 4,
        OP_DISCONNECT => 1 + 4,
        OP_SCAN => 1 + GROUP + MAC,
        OP_SCAN_COMPLETE => 1,
        OP_CONNECT_BSSID => 1 + MAC,
        OP_CHAT => 1 + MESSAGE + NICKNAME,
        _ => return None,
    })
}

/// A name or a message as it lies in a packet: up to its first zero byte. The in-game menu
/// writes capitals, a few signs and a heart (byte 0x80); other programs may send UTF-8.
fn text(bytes: &[u8]) -> String {
    let bytes = &bytes[..bytes.iter().position(|&b| b == 0).unwrap_or(bytes.len())];
    let text: String = match std::str::from_utf8(bytes) {
        Ok(s) => s.to_string(),
        Err(_) => bytes
            .iter()
            .map(|&b| match b {
                0x80 => '\u{2665}',
                0x20..=0x7E => b as char,
                _ => '?',
            })
            .collect(),
    };
    text.chars().filter(|c| !c.is_control()).collect::<String>().trim().to_string()
}

/// One direction of a lobby connection, cut into its packets.
#[derive(Default)]
struct Stream {
    held: Vec<u8>,
    /// Something came that is not this protocol: nothing after it can be trusted.
    lost: bool,
}

impl Stream {
    fn push(&mut self, data: &[u8], len_of: fn(u8) -> Option<usize>, mut packet: impl FnMut(&[u8])) {
        if self.lost {
            return;
        }
        self.held.extend_from_slice(data);
        let mut at = 0;
        while at < self.held.len() {
            let Some(len) = len_of(self.held[at]) else {
                self.lost = true;
                self.held = Vec::new();
                return;
            };
            if self.held.len() - at < len {
                break;
            }
            packet(&self.held[at..at + len]);
            at += len;
        }
        self.held.drain(..at);
    }
}

/// Reads the chat out of the PSP's lobby connections.
pub struct Reader {
    /// For each connection: what the PSP sends, what it is sent.
    conns: HashMap<u64, (Stream, Stream)>,
    out: Sender<Line>,
    /// Where the game's product code goes (such as ULUS10391), from the PSP's login.
    game: Option<Sender<String>>,
}

impl Reader {
    pub fn new(out: Sender<Line>) -> Reader {
        Reader { conns: HashMap::new(), out, game: None }
    }

    /// Also tells the game the PSP logs in with: its product code, such as ULUS10391.
    pub fn with_game(mut self, game: Sender<String>) -> Reader {
        self.game = Some(game);
        self
    }

    pub fn passing(&mut self, conn: u64, what: Passing) {
        let out = &self.out;
        let game = &self.game;
        let say = |who: Who, message: &[u8]| {
            let text = text(message);
            if !text.is_empty() {
                let _ = out.send(Line { who, text });
            }
        };
        match what {
            Passing::Opened => {
                self.conns.insert(conn, Default::default());
            }
            Passing::Closed => {
                self.conns.remove(&conn);
            }
            Passing::FromPsp(data) => {
                if let Some((from, _)) = self.conns.get_mut(&conn) {
                    from.push(data, from_psp_len, |p| {
                        if p[0] == OP_CHAT {
                            say(Who::Me, &p[1..]);
                        } else if p[0] == OP_LOGIN {
                            let product = text(&p[1 + MAC + NICKNAME..]);
                            if let (Some(tx), false) = (game, product.is_empty()) {
                                let _ = tx.send(product);
                            }
                        }
                    });
                }
            }
            Passing::ToPsp(data) => {
                if let Some((_, to)) = self.conns.get_mut(&conn) {
                    to.push(data, to_psp_len, |p| {
                        if p[0] == OP_CHAT {
                            let name = text(&p[1 + MESSAGE..]);
                            say(Who::Player(if name.is_empty() { "?".into() } else { name }), &p[1..1 + MESSAGE]);
                        }
                    });
                }
            }
        }
    }

    /// A tap for the bridge that reads the chat of the connections to `port` (the lobby's).
    pub fn tap(out: Sender<Line>, port: u16) -> Tap {
        Reader::new(out).into_tap(port)
    }

    /// This reader as a tap for the bridge, on the connections to `port` (the lobby's).
    pub fn into_tap(self, port: u16) -> Tap {
        let mut reader = self;
        Box::new(move |conn, to_port, what| {
            if to_port == port {
                reader.passing(conn, what);
            }
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;

    fn padded(text: &[u8], len: usize) -> Vec<u8> {
        let mut v = text.to_vec();
        v.resize(len, 0);
        v
    }

    fn login() -> Vec<u8> {
        let mut p = vec![OP_LOGIN, 2, 1, 2, 3, 4, 5];
        p.extend(padded(b"MAHIR", NICKNAME));
        p.extend(b"ULUS10579");
        p
    }

    fn chat_from_psp(message: &[u8]) -> Vec<u8> {
        let mut p = vec![OP_CHAT];
        p.extend(padded(message, MESSAGE));
        p
    }

    fn chat_to_psp(name: &[u8], message: &[u8]) -> Vec<u8> {
        let mut p = chat_from_psp(message);
        p.extend(padded(name, NICKNAME));
        p
    }

    fn peer(name: &[u8]) -> Vec<u8> {
        let mut p = vec![OP_CONNECT];
        p.extend(padded(name, NICKNAME));
        p.extend([2, 9, 9, 9, 9, 9, 10, 0, 0, 7]);
        p
    }

    #[test]
    fn packets_are_as_long_as_the_protocol_says() {
        // packets_v1.h of aemu_postoffice, packed
        assert_eq!(from_psp_len(OP_LOGIN), Some(144));
        assert_eq!(from_psp_len(OP_CONNECT), Some(9));
        assert_eq!(from_psp_len(OP_CHAT), Some(65));
        assert_eq!(to_psp_len(OP_CONNECT), Some(139));
        assert_eq!(to_psp_len(OP_DISCONNECT), Some(5));
        assert_eq!(to_psp_len(OP_SCAN), Some(15));
        assert_eq!(to_psp_len(OP_CONNECT_BSSID), Some(7));
        assert_eq!(to_psp_len(OP_CHAT), Some(193));
        assert_eq!(from_psp_len(OP_SCAN_COMPLETE), None);
        assert_eq!(to_psp_len(OP_LOGIN), None);
    }

    #[test]
    fn reads_what_both_sides_write() {
        let (tx, rx) = mpsc::channel();
        let mut r = Reader::new(tx);
        r.passing(1, Passing::Opened);

        // The PSP: login, a ping, joining a room, a scan, a message with a heart
        let mut sent = login();
        sent.push(OP_PING);
        sent.push(OP_CONNECT);
        sent.extend(b"PSPCROOM");
        sent.push(OP_SCAN);
        sent.extend(chat_from_psp(b"READY \x80"));
        sent.push(OP_PING);
        // ... arriving in pieces of any size
        for piece in sent.chunks(37) {
            r.passing(1, Passing::FromPsp(piece));
        }
        assert_eq!(rx.try_recv(), Ok(Line { who: Who::Me, text: "READY \u{2665}".into() }));

        // The server: the room's address, a player, the scan's results, what the player says
        let mut got = vec![OP_CONNECT_BSSID, 2, 9, 9, 9, 9, 9];
        got.extend(peer(b"NOVA"));
        got.push(OP_SCAN);
        got.extend(b"PSPCROOM");
        got.extend([2, 9, 9, 9, 9, 9]);
        got.push(OP_SCAN_COMPLETE);
        got.extend(chat_to_psp(b"NOVA", b"GIVE ME A SEC"));
        got.extend([OP_DISCONNECT, 10, 0, 0, 7]);
        got.extend(chat_to_psp(b"Server", b"Chat is disabled"));
        for piece in got.chunks(50) {
            r.passing(1, Passing::ToPsp(piece));
        }
        assert_eq!(rx.try_recv(), Ok(Line { who: Who::Player("NOVA".into()), text: "GIVE ME A SEC".into() }));
        assert_eq!(rx.try_recv(), Ok(Line { who: Who::Player("Server".into()), text: "Chat is disabled".into() }));
        assert!(rx.try_recv().is_err());
    }

    #[test]
    fn a_message_fills_its_field_and_names_can_be_odd() {
        let (tx, rx) = mpsc::channel();
        let mut r = Reader::new(tx);
        r.passing(7, Passing::Opened);
        // 64 letters and no zero byte after them; a name that is not UTF-8; an empty message
        r.passing(7, Passing::ToPsp(&chat_to_psp(b"\xFFA\x01B", &[b'W'; MESSAGE])));
        r.passing(7, Passing::ToPsp(&chat_to_psp(b"", b"hello")));
        r.passing(7, Passing::ToPsp(&chat_to_psp(b"NOVA", b"   ")));
        assert_eq!(rx.try_recv(), Ok(Line { who: Who::Player("?A?B".into()), text: "W".repeat(MESSAGE) }));
        assert_eq!(rx.try_recv(), Ok(Line { who: Who::Player("?".into()), text: "hello".into() }));
        assert!(rx.try_recv().is_err());
    }

    #[test]
    fn stops_at_what_it_does_not_know_and_starts_over_with_a_new_connection() {
        let (tx, rx) = mpsc::channel();
        let mut r = Reader::new(tx);
        r.passing(1, Passing::Opened);
        // Not this protocol: nothing after it is taken for chat, though it looks like some
        r.passing(1, Passing::ToPsp(&[0x55]));
        r.passing(1, Passing::ToPsp(&chat_to_psp(b"NOVA", b"HELLO")));
        assert!(rx.try_recv().is_err());
        // The other direction is not touched by that
        r.passing(1, Passing::FromPsp(&chat_from_psp(b"HI")));
        assert_eq!(rx.try_recv(), Ok(Line { who: Who::Me, text: "HI".into() }));
        // A connection nobody opened is not read; a new one is
        r.passing(1, Passing::Closed);
        r.passing(1, Passing::FromPsp(&chat_from_psp(b"LOST")));
        r.passing(2, Passing::Opened);
        r.passing(2, Passing::ToPsp(&chat_to_psp(b"NOVA", b"BACK")));
        assert_eq!(rx.try_recv(), Ok(Line { who: Who::Player("NOVA".into()), text: "BACK".into() }));
        assert!(rx.try_recv().is_err());
    }

    #[test]
    fn the_tap_reads_the_lobby_port_only() {
        let (tx, rx) = mpsc::channel();
        let mut tap = Reader::tap(tx, 27312);
        tap(1, 27313, Passing::Opened);
        tap(1, 27313, Passing::FromPsp(&chat_from_psp(b"GAME DATA")));
        tap(2, 27312, Passing::Opened);
        tap(2, 27312, Passing::FromPsp(&chat_from_psp(b"CHAT")));
        assert_eq!(rx.try_recv(), Ok(Line { who: Who::Me, text: "CHAT".into() }));
        assert!(rx.try_recv().is_err());
    }

    #[test]
    fn tells_the_game_the_psp_logs_in_with() {
        let (tx, rx) = mpsc::channel();
        let (game_tx, game_rx) = mpsc::channel();
        let mut tap = Reader::new(tx).with_game(game_tx).into_tap(27312);
        tap(1, 27312, Passing::Opened);
        let login = login();
        // (in two pieces, as TCP may give it)
        tap(1, 27312, Passing::FromPsp(&login[..50]));
        assert!(game_rx.try_recv().is_err());
        tap(1, 27312, Passing::FromPsp(&login[50..]));
        assert_eq!(game_rx.try_recv(), Ok("ULUS10579".to_string()));
        assert!(rx.try_recv().is_err(), "a login is not chat");
    }
}
