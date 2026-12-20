//! Friends and invites, without a server: a friend code for this PC, a friends list that shows
//! who is online and what they play, and invites that a friend accepts with one click.
//!
//! Nothing is sent until the user switches friends on. Then this PC has an Ed25519 key, kept in
//! `%LOCALAPPDATA%\PSP-Connect\friends-key.txt`; its friend code is the public key itself, so a
//! friend's code is all it takes to find them. Friends find each other through BitTorrent's
//! Mainline DHT, a public network of millions of computers that keeps small records signed by a
//! key (BEP 44), each under that key and a "salt". This PC keeps two kinds there:
//!
//! - **Presence** (salt `presence`): the name friends see, the game the PSP plays, whether this PC
//!   hosts, the time, and the invites and asks it sends. Sealed with the *circle key*, which only
//!   this PC's friends have, and published again every minute while the app runs.
//! - **One record per friend** (a salt only the two of them can work out): the circle key, sealed
//!   with a key only the two share (X25519 of their two keys). It also says "I added you".
//!
//! Friends add each other: once each has found the other's record for them, they are friends.
//! Removing a friend makes a new circle key, which the others get in their records.
//!
//! The same thread lists this PC's room for players of the same game (rooms.rs), and in the Pro
//! version finds the rooms others list.

use std::collections::{HashMap, HashSet};
use std::net::{Ipv4Addr, SocketAddr};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use anyhow::{Context, Result};
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine;
use ed25519_dalek::{SigningKey, VerifyingKey};
use ring::aead::{Aad, LessSafeKey, Nonce, UnboundKey, CHACHA20_POLY1305};
use ring::rand::{SecureRandom, SystemRandom};
use ring::{hkdf, hmac};
use pspconnect_tunnel::host::RoomControls;
use serde::{Deserialize, Serialize};

use crate::rooms::{Here, Listing, OpenRoom, Rooms};

const KEY_FILE: &str = "friends-key.txt";
const SETTINGS_FILE: &str = "friends.json";
const PREFIX: &str = "PSPF";
const ALPHABET: &[u8; 32] = b"0123456789ABCDEFGHJKMNPQRSTVWXYZ";
/// The longest name friends see.
pub const NAME_MAX: usize = 24;
/// The salt of this PC's presence record.
const PRESENCE: &[u8] = b"presence";
/// The most a record may hold (BEP 44).
const RECORD_MAX: usize = 1000;
/// Invites kept in the presence record at once (each holds a join code).
const INVITES_MAX: usize = 4;
/// DHT lookups under way at once.
const READS_MAX: usize = 8;
/// Addresses announced for a game that a finder asks at most.
pub const ROOMS_MAX: usize = 40;
const UNREACHABLE: &str = "PSP-Connect cannot reach the friends network (BitTorrent's DHT) from this PC. \
Check the internet connection. Friends show as they were.";

/// How often things are done. The default is the app's; tests go faster.
#[derive(Debug, Clone)]
pub struct Timing {
    /// This PC's presence is published again.
    pub publish: Duration,
    /// This PC's record for each friend is published again (the DHT forgets a record after
    /// about two hours), and each friend's record for this PC read again.
    pub circles: Duration,
    /// A friend who is online is read again.
    pub read_online: Duration,
    /// A friend who is offline is read again.
    pub read_offline: Duration,
    /// Someone added who has not added this PC yet is looked for again.
    pub read_pending: Duration,
    /// A friend counts as online while their presence changed this long ago at most.
    pub online_for: Duration,
    /// An invite or an ask lasts this long.
    pub invite_for: Duration,
    /// A change of game or hosting is published after this.
    pub soon: Duration,
    /// The thread looks at what is due this often.
    pub tick: Duration,
    /// This PC's listed room is announced again (the DHT forgets an announcement after about
    /// half an hour).
    pub announce: Duration,
    /// The open rooms for the PSP's game are looked for again.
    pub find: Duration,
}

impl Default for Timing {
    fn default() -> Timing {
        Timing {
            publish: Duration::from_secs(60),
            circles: Duration::from_secs(40 * 60),
            read_online: Duration::from_secs(10),
            read_offline: Duration::from_secs(120),
            read_pending: Duration::from_secs(45),
            online_for: Duration::from_secs(150),
            invite_for: Duration::from_secs(600),
            soon: Duration::from_secs(1),
            tick: Duration::from_millis(500),
            announce: Duration::from_secs(15 * 60),
            find: Duration::from_secs(60),
        }
    }
}

fn now_unix() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

fn b64(bytes: &[u8]) -> String {
    URL_SAFE_NO_PAD.encode(bytes)
}

fn unb64(text: &str) -> Option<Vec<u8>> {
    URL_SAFE_NO_PAD.decode(text).ok()
}

// ---- the friend code -------------------------------------------------------------------------

/// CRC-16/CCITT-FALSE, as in join codes: catches a code cut short or mistyped.
fn crc16(data: &[u8]) -> u16 {
    let mut crc: u16 = 0xFFFF;
    for &b in data {
        crc ^= (b as u16) << 8;
        for _ in 0..8 {
            crc = if crc & 0x8000 != 0 { (crc << 1) ^ 0x1021 } else { crc << 1 };
        }
    }
    crc
}

fn base32(bytes: &[u8]) -> String {
    let (mut out, mut acc, mut bits) = (String::new(), 0u32, 0);
    for &b in bytes {
        acc = (acc << 8) | b as u32;
        bits += 8;
        while bits >= 5 {
            bits -= 5;
            out.push(ALPHABET[((acc >> bits) & 31) as usize] as char);
        }
    }
    if bits > 0 {
        out.push(ALPHABET[((acc << (5 - bits)) & 31) as usize] as char);
    }
    out
}

fn unbase32(text: &str) -> Option<Vec<u8>> {
    let (mut out, mut acc, mut bits) = (Vec::new(), 0u32, 0);
    for c in text.chars() {
        let c = match c {
            'O' => '0',
            'I' | 'L' => '1',
            c => c,
        };
        let v = ALPHABET.iter().position(|&a| a as char == c)?;
        acc = ((acc << 5) | v as u32) & 0xFFFF;
        bits += 5;
        if bits >= 8 {
            bits -= 8;
            out.push((acc >> bits) as u8);
        }
    }
    // What is left over is the padding of the last character: it must be zero.
    (acc & ((1 << bits) - 1) == 0).then_some(out)
}

/// The friend code of a public key: `PSPF-` and the key with a CRC-16, in Crockford's base32 in
/// groups of five.
pub fn friend_code(public: &[u8; 32]) -> String {
    let mut bytes = public.to_vec();
    bytes.extend_from_slice(&crc16(public).to_be_bytes());
    let text = base32(&bytes);
    let groups: Vec<&str> = text.as_bytes().chunks(5).map(|c| std::str::from_utf8(c).expect("base32 is ASCII")).collect();
    format!("{PREFIX}-{}", groups.join("-"))
}

/// The public key in a friend code as someone pasted or typed it (any case, with or without
/// dashes, spaces and the `PSPF` in front, O as 0, I and L as 1), or `None` if it is not one.
pub fn parse_code(text: &str) -> Option<[u8; 32]> {
    let chars: String = text.chars().filter(|c| !c.is_whitespace() && *c != '-').map(|c| c.to_ascii_uppercase()).collect();
    let body = match chars.len() {
        59 => chars.strip_prefix(PREFIX)?,
        55 => chars.as_str(),
        _ => return None,
    };
    let bytes = unbase32(body)?;
    if bytes.len() != 34 {
        return None;
    }
    let key: [u8; 32] = bytes[..32].try_into().ok()?;
    (crc16(&key).to_be_bytes() == bytes[32..]).then_some(key)
}

/// A friend code made regular, or `None` if it is not one.
pub fn clean_code(text: &str) -> Option<String> {
    parse_code(text).map(|k| friend_code(&k))
}

/// The start of a friend code, enough to tell codes apart on screen: `PSPF-ABCDE-FGHIJ…`.
pub fn short_code(code: &str) -> String {
    format!("{}\u{2026}", code.chars().take(16).collect::<String>())
}

/// A name as friends see it: trimmed, without control characters, at most 24 characters.
pub fn clean_name(name: &str) -> String {
    let kept: String = name.chars().filter(|c| !c.is_control()).collect();
    kept.trim().chars().take(NAME_MAX).collect::<String>().trim().to_string()
}

// ---- keys and sealing ------------------------------------------------------------------------

/// This PC to its friends: an Ed25519 key pair.
#[derive(Clone)]
pub struct Identity {
    signing: SigningKey,
}

impl Identity {
    pub fn from_seed(seed: &[u8; 32]) -> Identity {
        Identity { signing: SigningKey::from_bytes(seed) }
    }

    /// The key kept in `dir`, if there is a good one.
    pub fn load(dir: &Path) -> Option<Identity> {
        let text = std::fs::read_to_string(dir.join(KEY_FILE)).ok()?;
        let text = text.trim();
        if text.len() != 64 {
            return None;
        }
        let mut seed = [0u8; 32];
        for (i, b) in seed.iter_mut().enumerate() {
            *b = u8::from_str_radix(text.get(2 * i..2 * i + 2)?, 16).ok()?;
        }
        Some(Identity::from_seed(&seed))
    }

    /// A new key, kept in `dir`.
    pub fn create(dir: &Path) -> Result<Identity> {
        let seed: [u8; 32] = random()?;
        std::fs::create_dir_all(dir).with_context(|| format!("creating {}", dir.display()))?;
        let hex: String = seed.iter().map(|b| format!("{b:02x}")).collect();
        write_replacing(&dir.join(KEY_FILE), hex.as_bytes())?;
        Ok(Identity::from_seed(&seed))
    }

    pub fn public(&self) -> [u8; 32] {
        self.signing.verifying_key().to_bytes()
    }

    pub fn code(&self) -> String {
        friend_code(&self.public())
    }

    /// The key this PC shares with `friend` alone: X25519 of the two keys (their Ed25519 keys
    /// on the Montgomery curve), through HKDF-SHA256. `None` for a key that is no key.
    pub fn pair_key(&self, friend: &[u8; 32]) -> Option<[u8; 32]> {
        let theirs = VerifyingKey::from_bytes(friend).ok()?;
        let shared = theirs.to_montgomery().mul_clamped(self.signing.to_scalar_bytes()).to_bytes();
        if shared == [0; 32] {
            return None;
        }
        let me = self.public();
        let (a, b) = if me <= *friend { (me, *friend) } else { (*friend, me) };
        let info = [b"raven-suite friends pair ".as_slice(), &a, &b].concat();
        let prk = hkdf::Salt::new(hkdf::HKDF_SHA256, b"raven-suite-friends/1").extract(&shared);
        let parts = [info.as_slice()];
        let okm = prk.expand(&parts, hkdf::HKDF_SHA256).ok()?;
        let mut out = [0u8; 32];
        okm.fill(&mut out).ok()?;
        Some(out)
    }
}

fn random<const N: usize>() -> Result<[u8; N]> {
    let mut out = [0u8; N];
    SystemRandom::new().fill(&mut out).map_err(|_| anyhow::anyhow!("Windows gave no random numbers"))?;
    Ok(out)
}

fn mac(key: &[u8], label: &[u8]) -> [u8; 32] {
    let tag = hmac::sign(&hmac::Key::new(hmac::HMAC_SHA256, key), label);
    tag.as_ref().try_into().expect("SHA-256 is 32 bytes")
}

/// A short mark for a friend in a presence record (`invite` or `ask`): only that friend and
/// this PC can tell whom it is for.
fn mark(pair: &[u8; 32], what: &str) -> String {
    b64(&mac(pair, what.as_bytes())[..8])
}

/// The salt of the record each of a pair keeps for the other.
fn circle_salt(pair: &[u8; 32]) -> Vec<u8> {
    mac(pair, b"circle salt")[..16].to_vec()
}

/// ChaCha20-Poly1305 with a random nonce in front.
fn seal(key: &[u8; 32], aad: &[u8], plain: &[u8]) -> Vec<u8> {
    let k = LessSafeKey::new(UnboundKey::new(&CHACHA20_POLY1305, key).expect("a 32-byte key"));
    let nonce: [u8; 12] = random().expect("random numbers");
    let mut buf = plain.to_vec();
    k.seal_in_place_append_tag(Nonce::assume_unique_for_key(nonce), Aad::from(aad), &mut buf).expect("sealing");
    [nonce.as_slice(), &buf].concat()
}

fn open(key: &[u8; 32], aad: &[u8], sealed: &[u8]) -> Option<Vec<u8>> {
    if sealed.len() < 12 + 16 {
        return None;
    }
    let (nonce, body) = sealed.split_at(12);
    let k = LessSafeKey::new(UnboundKey::new(&CHACHA20_POLY1305, key).ok()?);
    let mut buf = body.to_vec();
    let plain = k.open_in_place(Nonce::try_assume_unique_for_key(nonce).ok()?, Aad::from(aad), &mut buf).ok()?;
    Some(plain.to_vec())
}

// ---- the records -----------------------------------------------------------------------------

/// An invite or an ask in a presence record.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct Sent {
    /// For whom: [`mark`].
    #[serde(rename = "m")]
    mark: String,
    #[serde(rename = "at")]
    at: u64,
    /// An invite's join code, sealed with the pair's key.
    #[serde(rename = "j", default, skip_serializing_if = "Option::is_none")]
    join: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
struct Presence {
    #[serde(rename = "n")]
    name: String,
    #[serde(rename = "g", default, skip_serializing_if = "Option::is_none")]
    game: Option<String>,
    #[serde(rename = "h", default)]
    hosting: bool,
    #[serde(rename = "t")]
    time: u64,
    /// Friends switched off, or the friend code removed: offline at once.
    #[serde(rename = "o", default)]
    off: bool,
    #[serde(rename = "i", default, skip_serializing_if = "Vec::is_empty")]
    invites: Vec<Sent>,
    #[serde(rename = "a", default, skip_serializing_if = "Vec::is_empty")]
    asks: Vec<Sent>,
}

/// A presence record: version 1, the circle key's epoch, the presence sealed with the circle key.
fn presence_record(circle: &[u8; 32], epoch: u32, p: &Presence) -> Vec<u8> {
    let json = serde_json::to_vec(p).expect("JSON");
    [&[1u8][..], &epoch.to_be_bytes(), &seal(circle, PRESENCE, &json)].concat()
}

/// The epoch of a presence record, and the presence if `circle` opens it.
fn read_presence(record: &[u8], circle: Option<&([u8; 32], u32)>) -> Option<(u32, Option<Presence>)> {
    if record.len() < 5 || record[0] != 1 {
        return None;
    }
    let epoch = u32::from_be_bytes(record[1..5].try_into().ok()?);
    let p = circle
        .filter(|(_, e)| *e == epoch)
        .and_then(|(k, _)| open(k, PRESENCE, &record[5..]))
        .and_then(|plain| serde_json::from_slice(&plain).ok());
    Some((epoch, p))
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct CircleNote {
    #[serde(rename = "k")]
    key: String,
    #[serde(rename = "e")]
    epoch: u32,
    #[serde(rename = "n")]
    name: String,
}

/// The record for one friend: version 1, the circle key, its epoch and the name, sealed with
/// the pair's key.
fn circle_record(pair: &[u8; 32], circle: &[u8; 32], epoch: u32, name: &str) -> Vec<u8> {
    let note = CircleNote { key: b64(circle), epoch, name: name.into() };
    [&[1u8][..], &seal(pair, b"circle", &serde_json::to_vec(&note).expect("JSON"))].concat()
}

fn read_circle(pair: &[u8; 32], record: &[u8]) -> Option<([u8; 32], u32, String)> {
    if record.first() != Some(&1) {
        return None;
    }
    let note: CircleNote = serde_json::from_slice(&open(pair, b"circle", &record[1..])?).ok()?;
    let key: [u8; 32] = unb64(&note.key)?.try_into().ok()?;
    Some((key, note.epoch, clean_name(&note.name)))
}

// ---- where the records are kept --------------------------------------------------------------

/// Where records are kept: BitTorrent's DHT, or memory in tests.
pub trait Store: Send + Sync {
    /// The newest record under `key` and `salt`, if there is one. May take a few seconds.
    fn get(&self, key: &[u8; 32], salt: Option<&[u8]>) -> Option<Vec<u8>>;
    /// Keeps a record signed by `id`; `seq` must grow from one record to the next.
    fn put(&self, id: &Identity, salt: Option<&[u8]>, value: &[u8], seq: i64) -> std::result::Result<(), String>;
    /// Says that a room for `topic` is at this PC's address, on `port`.
    fn announce(&self, topic: &[u8; 20], port: u16) -> std::result::Result<(), String>;
    /// The addresses announced for `topic`, at most [`ROOMS_MAX`]. May take a few seconds.
    fn lookup(&self, topic: &[u8; 20]) -> Vec<SocketAddr>;
}

/// BitTorrent's Mainline DHT, as a client (it asks, and answers no one).
pub struct Dht(mainline::Dht);

impl Dht {
    pub fn start() -> std::result::Result<Arc<dyn Store>, String> {
        mainline::Dht::client().map(|d| Arc::new(Dht(d)) as Arc<dyn Store>).map_err(|e| format!("could not start the DHT: {e}"))
    }

    /// A DHT that starts from these nodes only (a test network).
    pub fn with_bootstrap(nodes: &[String]) -> std::result::Result<Arc<dyn Store>, String> {
        mainline::Dht::builder()
            .bootstrap(nodes)
            .build()
            .map(|d| Arc::new(Dht(d)) as Arc<dyn Store>)
            .map_err(|e| format!("could not start the DHT: {e}"))
    }
}

impl Store for Dht {
    fn get(&self, key: &[u8; 32], salt: Option<&[u8]>) -> Option<Vec<u8>> {
        self.0.get_mutable_most_recent(key, salt).map(|item| item.value().to_vec())
    }

    fn put(&self, id: &Identity, salt: Option<&[u8]>, value: &[u8], seq: i64) -> std::result::Result<(), String> {
        let item = mainline::MutableItem::new(id.signing.clone(), value, seq, salt);
        self.0.put_mutable(item, None).map(|_| ()).map_err(|e| e.to_string())
    }

    fn announce(&self, topic: &[u8; 20], port: u16) -> std::result::Result<(), String> {
        let id = mainline::Id::from_bytes(topic).map_err(|e| e.to_string())?;
        self.0.announce_peer(id, Some(port)).map(|_| ()).map_err(|e| e.to_string())
    }

    fn lookup(&self, topic: &[u8; 20]) -> Vec<SocketAddr> {
        let Ok(id) = mainline::Id::from_bytes(topic) else { return Vec::new() };
        let mut found = Vec::new();
        for batch in self.0.get_peers(id) {
            for addr in batch.into_iter().map(SocketAddr::V4) {
                if !found.contains(&addr) && found.len() < ROOMS_MAX {
                    found.push(addr);
                }
            }
            if found.len() >= ROOMS_MAX {
                break;
            }
        }
        found
    }
}

/// Records in memory, for tests.
#[derive(Default)]
pub struct Memory {
    items: Mutex<HashMap<(Vec<u8>, Vec<u8>), (i64, Vec<u8>)>>,
    /// Rooms announced, all at 127.0.0.1.
    rooms: Mutex<HashMap<[u8; 20], Vec<SocketAddr>>>,
}

impl Store for Memory {
    fn get(&self, key: &[u8; 32], salt: Option<&[u8]>) -> Option<Vec<u8>> {
        let items = self.items.lock().unwrap();
        items.get(&(key.to_vec(), salt.unwrap_or_default().to_vec())).map(|(_, v)| v.clone())
    }

    fn put(&self, id: &Identity, salt: Option<&[u8]>, value: &[u8], seq: i64) -> std::result::Result<(), String> {
        if value.len() > RECORD_MAX {
            return Err("too big".into());
        }
        let mut items = self.items.lock().unwrap();
        let k = (id.public().to_vec(), salt.unwrap_or_default().to_vec());
        if items.get(&k).is_some_and(|(s, _)| *s >= seq) {
            return Err("an older seq".into());
        }
        items.insert(k, (seq, value.to_vec()));
        Ok(())
    }

    fn announce(&self, topic: &[u8; 20], port: u16) -> std::result::Result<(), String> {
        let addr = SocketAddr::from((Ipv4Addr::LOCALHOST, port));
        let mut rooms = self.rooms.lock().unwrap();
        let list = rooms.entry(*topic).or_default();
        if !list.contains(&addr) {
            list.push(addr);
        }
        Ok(())
    }

    fn lookup(&self, topic: &[u8; 20]) -> Vec<SocketAddr> {
        self.rooms.lock().unwrap().get(topic).cloned().unwrap_or_default()
    }
}

// ---- what is kept on this PC -----------------------------------------------------------------

/// Writes a file whole: a new file beside it, renamed over it.
fn write_replacing(path: &Path, bytes: &[u8]) -> Result<()> {
    let tmp = path.with_extension("tmp");
    std::fs::write(&tmp, bytes).with_context(|| format!("writing {}", tmp.display()))?;
    std::fs::rename(&tmp, path).with_context(|| format!("writing {}", path.display()))
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Saved {
    pub code: String,
    #[serde(default)]
    pub name: String,
    /// When they were last seen online (their clock).
    #[serde(default)]
    pub seen: Option<u64>,
    /// Their circle key (base64url) and its epoch, once they added this PC: friends stay friends
    /// while their PC is off and the DHT has forgotten their records.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub circle: Option<String>,
    #[serde(default)]
    pub epoch: u32,
    /// A circle epoch of theirs that no longer counts (they removed this PC): records up to it
    /// are left alone.
    #[serde(default)]
    pub revoked: u32,
}

/// `friends.json`.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Settings {
    pub on: bool,
    pub name: String,
    /// The circle key (base64url) and its epoch.
    #[serde(default)]
    pub circle: Option<String>,
    #[serde(default)]
    pub epoch: u32,
    /// Everyone this PC added: friends, and those who have not added it yet.
    #[serde(default)]
    pub friends: Vec<Saved>,
}

impl Settings {
    pub fn load(dir: &Path) -> Settings {
        std::fs::read(dir.join(SETTINGS_FILE)).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
    }

    pub fn save(&self, dir: &Path) -> Result<()> {
        std::fs::create_dir_all(dir).with_context(|| format!("creating {}", dir.display()))?;
        write_replacing(&dir.join(SETTINGS_FILE), &serde_json::to_vec_pretty(self).expect("JSON"))
    }
}

// ---- what the window sees --------------------------------------------------------------------

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Me {
    pub code: String,
    pub name: String,
    /// Raven Suite Pro unlocks finding rooms.
    pub pro: bool,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Friend {
    pub code: String,
    pub name: String,
    pub online: bool,
    /// What their PSP plays.
    pub game: Option<String>,
    pub hosting: bool,
    /// When they were last online (unix seconds), if known.
    pub seen: Option<u64>,
}

/// Someone added who has not added this PC yet.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Person {
    pub code: String,
    pub name: String,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Invite {
    pub id: String,
    pub from: String,
    pub name: String,
    pub game: Option<String>,
    pub join: String,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Ask {
    pub id: String,
    pub from: String,
    pub name: String,
}

/// What is known of friends now.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Synced {
    pub me: Me,
    /// Friends: both added each other.
    pub friends: Vec<Friend>,
    /// Added, waiting for them to add this PC.
    pub sent: Vec<Person>,
    pub invites: Vec<Invite>,
    pub asks: Vec<Ask>,
}

impl Synced {
    pub fn friend(&self, code: &str) -> Option<&Friend> {
        self.friends.iter().find(|f| f.code == code)
    }
}

/// Friends as the window shows them.
#[derive(Debug, Clone, Default)]
pub struct Status {
    /// Switched on.
    pub on: bool,
    /// The name friends see.
    pub name: String,
    /// This PC's friend code, once it has a key.
    pub code: Option<String>,
    /// This PC's Raven Suite Pro unlocks finding rooms.
    pub pro: bool,
    pub synced: Option<Synced>,
    /// Why the friends network cannot be reached (friends then show as they were).
    pub offline: Option<String>,
    /// Why the last thing asked for did not work.
    pub problem: Option<String>,
    /// Something asked for is under way.
    pub busy: bool,
    /// Short messages to show once (move to the caller with [`Friends::poll`]).
    pub toasts: Vec<String>,
    /// Invites, asks and new friends that came since the last poll: the window flashes.
    pub news: u32,
    /// This PC's room, and the open rooms for the PSP's game.
    pub rooms: Rooms,
}

/// What the window asks of friends.
#[derive(Debug, Clone, PartialEq)]
pub enum Do {
    /// Switch friends on with this name (the first time makes this PC's key).
    TurnOn { name: String },
    /// Switch friends off: friends see this PC offline. The key and friends stay.
    TurnOff,
    /// Remove this PC's friend code: the key and friends go, and friends see it offline.
    Forget,
    Rename(String),
    /// Add someone by their friend code.
    Add(String),
    /// A friend, or someone added who has not added this PC yet.
    Remove(String),
    /// Invite a friend into the game this PC hosts.
    Invite { code: String, join: String },
    /// Ask a friend who hosts to invite this PC.
    Ask(String),
    DismissInvite(String),
    DismissAsk(String),
    /// What the PSP plays and whether this PC hosts, as it is now.
    Presence { game: Option<String>, hosting: bool },
    /// The PSP's game and this PC's room, as they are now (for listing and finding rooms).
    Here(Here),
    /// List this PC's room while it hosts, or not. Hosting ends it: a room is listed only when
    /// asked for, each time.
    ListRoom(bool),
    /// Take no new players into this PC's room, or take them again.
    LockRoom(bool),
    /// Remove a player from this PC's room, by the name the room shows.
    RemovePlayer(String),
    Quit,
}

pub type MakeStore = Box<dyn Fn() -> std::result::Result<Arc<dyn Store>, String> + Send>;

/// How friends start: where this PC's files are, where records are kept, how Pro is checked,
/// and the controls of this PC's room.
pub struct Options {
    pub dir: PathBuf,
    pub store: MakeStore,
    pub pro: Box<dyn Fn() -> bool + Send>,
    pub timing: Timing,
    pub controls: Arc<RoomControls>,
}

impl Options {
    /// The app's: BitTorrent's DHT, Raven Suite Pro as this version has it, and the app's room.
    pub fn app(dir: PathBuf) -> Options {
        Options {
            dir,
            store: Box::new(Dht::start),
            pro: Box::new(crate::edition::find_players),
            timing: Timing::default(),
            controls: crate::rooms::controls(),
        }
    }
}

enum Event {
    Do(Do),
    Done(Job, Outcome),
}

#[derive(Debug, Clone)]
enum Job {
    Publish,
    PublishCircle([u8; 32]),
    ReadPresence([u8; 32]),
    ReadCircle([u8; 32]),
    /// This PC's listed room, announced.
    Announce,
    /// The open rooms for a game (its product code).
    #[cfg_attr(not(feature = "pro"), allow(dead_code))]
    Find(String),
}

enum Outcome {
    Got(Option<Vec<u8>>),
    Put(std::result::Result<(), String>),
    #[cfg_attr(not(feature = "pro"), allow(dead_code))]
    Rooms(Vec<OpenRoom>),
}

pub struct Friends {
    shared: Arc<Mutex<Status>>,
    events: Sender<Event>,
    worker: Option<JoinHandle<()>>,
}

impl Friends {
    /// Starts the thread. `notify` is called (from that thread) whenever the status changes.
    pub fn start(options: Options, notify: Box<dyn Fn() + Send>) -> Friends {
        let settings = Settings::load(&options.dir);
        let id = Identity::load(&options.dir);
        let shared = Arc::new(Mutex::new(Status {
            on: settings.on && id.is_some(),
            name: settings.name.clone(),
            code: id.as_ref().map(Identity::code),
            pro: (options.pro)(),
            ..Status::default()
        }));
        let (tx, rx) = mpsc::channel();
        let circle = settings.circle.as_deref().and_then(unb64).and_then(|k| k.try_into().ok()).map(|k| (k, settings.epoch));
        let mut worker = Worker {
            dir: options.dir,
            id,
            settings,
            circle,
            peers: Vec::new(),
            presence: (None, false),
            invites: Vec::new(),
            asks: Vec::new(),
            publish_at: None,
            publishing: false,
            seq: 0,
            store: None,
            make_store: options.store,
            pro: options.pro,
            timing: options.timing,
            controls: options.controls,
            list_room: false,
            here: Here::default(),
            announce_at: None,
            announcing: false,
            find_at: Instant::now(),
            finding: false,
            reads: 0,
            dismissed: HashSet::new(),
            first_seen: HashMap::new(),
            told: HashSet::new(),
            shared: shared.clone(),
            notify,
            events: rx,
            sender: tx.clone(),
        };
        worker.load_peers();
        let handle = thread::spawn(move || worker.run());
        Friends { shared, events: tx, worker: Some(handle) }
    }

    /// The status now; the toasts and the news move to the caller.
    pub fn poll(&self) -> Status {
        let mut s = self.shared.lock().unwrap();
        let copy = s.clone();
        s.toasts.clear();
        s.news = 0;
        copy
    }

    pub fn send(&self, d: Do) {
        let _ = self.events.send(Event::Do(d));
    }

    /// Tells friends this PC goes offline (if friends are on) and ends the thread, waiting up to
    /// two seconds.
    pub fn stop(mut self) {
        let _ = self.events.send(Event::Do(Do::Quit));
        if let Some(w) = self.worker.take() {
            let deadline = Instant::now() + Duration::from_secs(2);
            while !w.is_finished() && Instant::now() < deadline {
                thread::sleep(Duration::from_millis(20));
            }
            if w.is_finished() {
                let _ = w.join();
            }
        }
    }
}

// ---- the thread ------------------------------------------------------------------------------

/// Someone this PC added.
struct Peer {
    key: [u8; 32],
    code: String,
    name: String,
    pair: [u8; 32],
    salt: Vec<u8>,
    /// Their circle key and its epoch, from their record for this PC: they added this PC.
    circle: Option<([u8; 32], u32)>,
    presence: Option<Presence>,
    /// Their last presence record as read, and when (this PC's clock) it last changed.
    last: Vec<u8>,
    changed: Option<Instant>,
    seen: Option<u64>,
    /// Their presence could not be opened with the circle key known (a newer epoch).
    stale: u32,
    /// Reads of their record for this PC, while their presence was stale, that found nothing newer.
    missing: u32,
    /// Their circle epochs up to this one no longer count: they removed this PC.
    revoked: u32,
    next_presence: Instant,
    next_circle: Instant,
    next_publish: Instant,
    reading_presence: bool,
    reading_circle: bool,
    publishing: bool,
}

impl Peer {
    fn new(id: &Identity, key: [u8; 32], saved: &Saved) -> Option<Peer> {
        let pair = id.pair_key(&key)?;
        let now = Instant::now();
        let circle = saved.circle.as_deref().and_then(unb64).and_then(|k| k.try_into().ok()).map(|k| (k, saved.epoch));
        Some(Peer {
            key,
            code: friend_code(&key),
            name: saved.name.clone(),
            salt: circle_salt(&pair),
            pair,
            circle,
            presence: None,
            last: Vec::new(),
            changed: None,
            seen: saved.seen,
            stale: 0,
            missing: 0,
            revoked: saved.revoked,
            next_presence: now,
            next_circle: now,
            next_publish: now,
            reading_presence: false,
            reading_circle: false,
            publishing: false,
        })
    }

    fn shown_name(&self) -> String {
        if self.name.is_empty() {
            short_code(&self.code)
        } else {
            self.name.clone()
        }
    }

    fn online(&self, timing: &Timing) -> bool {
        self.circle.is_some()
            && self.presence.as_ref().is_some_and(|p| !p.off)
            && self.changed.is_some_and(|t| t.elapsed() < timing.online_for)
    }
}

struct Worker {
    dir: PathBuf,
    id: Option<Identity>,
    settings: Settings,
    /// This PC's circle key and its epoch.
    circle: Option<([u8; 32], u32)>,
    peers: Vec<Peer>,
    /// The game the PSP plays, and whether this PC hosts.
    presence: (Option<String>, bool),
    /// Invites and asks this PC sends, with when (this PC's clock).
    invites: Vec<(Sent, Instant)>,
    asks: Vec<(Sent, Instant)>,
    publish_at: Option<Instant>,
    publishing: bool,
    seq: i64,
    store: Option<Arc<dyn Store>>,
    make_store: MakeStore,
    pro: Box<dyn Fn() -> bool + Send>,
    timing: Timing,
    controls: Arc<RoomControls>,
    /// This PC's room is listed while it hosts (asked for each time).
    list_room: bool,
    /// The PSP's game and this PC's room, as the window says.
    here: Here,
    /// When this PC's listed room is announced next, and whether an announce is under way.
    announce_at: Option<Instant>,
    announcing: bool,
    /// When the open rooms for the PSP's game are looked for next, and whether that is under way.
    find_at: Instant,
    finding: bool,
    /// Lookups under way.
    reads: usize,
    dismissed: HashSet<String>,
    /// When each invite and ask was first seen (this PC's clock): they last `invite_for` from then.
    first_seen: HashMap<String, Instant>,
    /// Invites, asks and new friends already told about.
    told: HashSet<String>,
    shared: Arc<Mutex<Status>>,
    notify: Box<dyn Fn() + Send>,
    events: Receiver<Event>,
    sender: Sender<Event>,
}

impl Worker {
    fn load_peers(&mut self) {
        let Some(id) = &self.id else { return };
        self.peers = self
            .settings
            .friends
            .iter()
            .filter_map(|s| Peer::new(id, parse_code(&s.code)?, s))
            .collect();
    }

    fn run(mut self) {
        if self.on() {
            self.go_online();
        }
        self.update_listing();
        self.refresh();
        loop {
            match self.events.recv_timeout(self.timing.tick) {
                Ok(Event::Do(Do::Quit)) | Err(RecvTimeoutError::Disconnected) => break,
                Ok(Event::Do(d)) => self.handle(d),
                Ok(Event::Done(job, outcome)) => self.done(job, outcome),
                Err(RecvTimeoutError::Timeout) => {}
            }
            self.tick();
        }
        self.controls.set_listing(None);
        self.controls.set_name(None);
        if self.on() {
            self.save_peers();
            // Offline at once for friends, if the DHT takes it within the two seconds `stop` waits.
            if let (Some(store), Some(id), Some(record)) = (self.store.clone(), self.id.clone(), self.presence_record(true)) {
                let seq = self.next_seq();
                let _ = store.put(&id, Some(PRESENCE), &record, seq);
            }
        }
    }

    fn on(&self) -> bool {
        self.settings.on && self.id.is_some()
    }

    fn update(&self, f: impl FnOnce(&mut Status)) {
        f(&mut self.shared.lock().unwrap());
        (self.notify)();
    }

    fn toast(&self, t: impl Into<String>) {
        let t = t.into();
        self.update(|s| s.toasts.push(t));
    }

    fn problem(&self, p: Option<String>) {
        self.update(|s| {
            s.problem = p;
            s.busy = false;
        });
    }

    fn next_seq(&mut self) -> i64 {
        let now = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis() as i64).unwrap_or(0);
        self.seq = now.max(self.seq + 1);
        self.seq
    }

    /// Starts the DHT, and publishes presence and every friend's record at once.
    fn go_online(&mut self) {
        if self.store.is_none() {
            match (self.make_store)() {
                Ok(s) => self.store = Some(s),
                Err(e) => {
                    let message = format!("{UNREACHABLE} ({e})");
                    return self.update(|s| s.offline = Some(message));
                }
            }
        }
        if self.circle.is_none() {
            self.new_circle(1);
        }
        self.publish_at = Some(Instant::now());
        let now = Instant::now();
        for p in &mut self.peers {
            p.next_publish = now;
            p.next_circle = now;
            p.next_presence = now;
        }
    }

    fn new_circle(&mut self, epoch: u32) {
        let Ok(key) = random::<32>() else { return };
        self.circle = Some((key, epoch));
        self.settings.circle = Some(b64(&key));
        self.settings.epoch = epoch;
        let _ = self.settings.save(&self.dir);
    }

    fn save_peers(&mut self) {
        self.settings.friends = self
            .peers
            .iter()
            .map(|p| Saved {
                code: p.code.clone(),
                name: p.name.clone(),
                seen: p.seen,
                circle: p.circle.map(|(k, _)| b64(&k)),
                epoch: p.circle.map_or(0, |(_, e)| e),
                revoked: p.revoked,
            })
            .collect();
        let _ = self.settings.save(&self.dir);
    }

    fn peer(&mut self, key: &[u8; 32]) -> Option<&mut Peer> {
        self.peers.iter_mut().find(|p| p.key == *key)
    }

    fn soon(&mut self) {
        let soon = Instant::now() + self.timing.soon;
        self.publish_at = Some(self.publish_at.map_or(soon, |t| t.min(soon)));
    }

    /// This PC's presence record now, or offline (`off`).
    fn presence_record(&mut self, off: bool) -> Option<Vec<u8>> {
        let (circle, epoch) = self.circle?;
        let invite_for = self.timing.invite_for;
        self.invites.retain(|(_, t)| t.elapsed() < invite_for);
        self.asks.retain(|(_, t)| t.elapsed() < invite_for);
        let mut p = Presence {
            name: self.settings.name.clone(),
            game: if off { None } else { self.presence.0.clone() },
            hosting: !off && self.presence.1,
            time: now_unix(),
            off,
            invites: if off { Vec::new() } else { self.invites.iter().rev().take(INVITES_MAX).rev().map(|(s, _)| s.clone()).collect() },
            asks: if off { Vec::new() } else { self.asks.iter().map(|(s, _)| s.clone()).collect() },
        };
        loop {
            let record = presence_record(&circle, epoch, &p);
            if record.len() <= RECORD_MAX - 8 {
                return Some(record);
            }
            // Too much for one record: the oldest invites and asks give way.
            if !p.invites.is_empty() {
                p.invites.remove(0);
            } else if !p.asks.is_empty() {
                p.asks.remove(0);
            } else {
                p.game = None;
                p.name = p.name.chars().take(8).collect();
            }
        }
    }

    fn write(&mut self, job: Job, salt: Vec<u8>, value: Vec<u8>) {
        let (Some(store), Some(id)) = (self.store.clone(), self.id.clone()) else { return };
        let seq = self.next_seq();
        let tx = self.sender.clone();
        thread::spawn(move || {
            let r = store.put(&id, Some(&salt), &value, seq);
            let _ = tx.send(Event::Done(job, Outcome::Put(r)));
        });
    }

    fn read(&mut self, job: Job, key: [u8; 32], salt: Vec<u8>) {
        let Some(store) = self.store.clone() else { return };
        self.reads += 1;
        let tx = self.sender.clone();
        thread::spawn(move || {
            let v = store.get(&key, Some(&salt));
            let _ = tx.send(Event::Done(job, Outcome::Got(v)));
        });
    }

    /// What finders are told about this PC's room, while it is listed.
    fn listing(&self) -> Option<Listing> {
        if !self.on() || !self.list_room {
            return None;
        }
        let (game, join) = (self.here.product.clone()?, self.here.join.clone()?);
        Some(Listing { v: 1, name: self.settings.name.clone(), game, title: self.here.title.clone(), join })
    }

    /// Lists this PC's room (announced at once), or stops listing it, as things are now; and the
    /// name other PCs see.
    fn update_listing(&mut self) {
        self.controls.set_name(self.on().then(|| self.settings.name.clone()));
        let listing = self.listing();
        self.controls.set_listing(listing.as_ref().map(Listing::to_bytes));
        self.announce_at = listing.map(|_| Instant::now());
    }

    /// Announces this PC's listed room when it is time.
    fn announce(&mut self, now: Instant) {
        if self.announcing || !self.announce_at.is_some_and(|t| t <= now) {
            return;
        }
        let (Some(store), Some(product), Some(port)) = (self.store.clone(), self.here.product.clone(), self.here.port()) else { return };
        self.announcing = true;
        self.announce_at = Some(now + self.timing.announce);
        let tx = self.sender.clone();
        thread::spawn(move || {
            let r = store.announce(&crate::rooms::topic(&product), port);
            let _ = tx.send(Event::Done(Job::Announce, Outcome::Put(r)));
        });
    }

    /// Starts what is due: publishing, reading friends, and rooms.
    fn tick(&mut self) {
        if !self.on() || self.store.is_none() {
            return;
        }
        let now = Instant::now();
        self.announce(now);
        self.find_rooms(now);
        if !self.publishing && self.publish_at.is_some_and(|t| t <= now) {
            if let Some(record) = self.presence_record(false) {
                self.publishing = true;
                self.publish_at = Some(now + self.timing.publish);
                self.write(Job::Publish, PRESENCE.to_vec(), record);
            }
        }
        let (Some((circle, epoch)), Some(name)) = (self.circle, Some(self.settings.name.clone())) else { return };
        for i in 0..self.peers.len() {
            let p = &self.peers[i];
            if !p.publishing && p.next_publish <= now {
                let (key, salt, record) = (p.key, p.salt.clone(), circle_record(&p.pair, &circle, epoch, &name));
                let p = &mut self.peers[i];
                p.publishing = true;
                p.next_publish = now + self.timing.circles;
                self.write(Job::PublishCircle(key), salt, record);
            }
            let p = &self.peers[i];
            if self.reads < READS_MAX && !p.reading_circle && p.next_circle <= now {
                let (key, salt) = (p.key, p.salt.clone());
                let p = &mut self.peers[i];
                p.reading_circle = true;
                p.next_circle = now + if p.circle.is_some() { self.timing.circles } else { self.timing.read_pending };
                self.read(Job::ReadCircle(key), key, salt);
            }
            let p = &self.peers[i];
            if self.reads < READS_MAX && p.circle.is_some() && !p.reading_presence && p.next_presence <= now {
                let key = p.key;
                let p = &mut self.peers[i];
                p.reading_presence = true;
                self.read(Job::ReadPresence(key), key, PRESENCE.to_vec());
            }
        }
    }

    fn done(&mut self, job: Job, outcome: Outcome) {
        match (job, outcome) {
            (Job::Publish, Outcome::Put(r)) => {
                self.publishing = false;
                match r {
                    Ok(()) => self.update(|s| s.offline = None),
                    Err(_) => {
                        self.publish_at = Some(Instant::now() + self.timing.read_online);
                        self.update(|s| s.offline = Some(UNREACHABLE.into()));
                    }
                }
            }
            (Job::PublishCircle(key), Outcome::Put(r)) => {
                let retry = Instant::now() + self.timing.read_online;
                if let Some(p) = self.peer(&key) {
                    p.publishing = false;
                    if r.is_err() {
                        p.next_publish = retry;
                    }
                }
            }
            (Job::ReadCircle(key), Outcome::Got(v)) => {
                self.reads -= 1;
                self.circle_read(key, v);
            }
            (Job::ReadPresence(key), Outcome::Got(v)) => {
                self.reads -= 1;
                self.presence_read(key, v);
            }
            (Job::Announce, Outcome::Put(r)) => {
                self.announcing = false;
                if r.is_err() && self.listing().is_some() {
                    self.announce_at = Some(Instant::now() + self.timing.read_online);
                }
            }
            (Job::Find(game), Outcome::Rooms(found)) => {
                self.finding = false;
                if self.here.product.as_ref() == Some(&game) {
                    self.update(|s| {
                        s.rooms.found = found;
                        s.rooms.looked = true;
                    });
                }
            }
            _ => {}
        }
        self.refresh();
    }

    fn circle_read(&mut self, key: [u8; 32], v: Option<Vec<u8>>) {
        let read_pending = self.timing.read_pending;
        let Some(p) = self.peer(&key) else { return };
        p.reading_circle = false;
        let revoked = p.revoked;
        let found = v.and_then(|v| read_circle(&p.pair, &v)).filter(|(_, epoch, _)| *epoch > revoked);
        let known = p.circle.map(|(_, e)| e);
        let mut news = None;
        match found {
            Some((circle, epoch, name)) if known.is_none_or(|e| epoch > e) || p.stale == 0 => {
                if known.is_none() {
                    news = Some(format!("You and {} are friends now", if name.is_empty() { p.shown_name() } else { name.clone() }));
                }
                p.circle = Some((circle, epoch));
                p.missing = 0;
                p.stale = 0;
                p.next_presence = Instant::now();
                if !name.is_empty() {
                    p.name = name;
                }
            }
            // Their presence has a newer circle key, and their record for this PC does not: they
            // removed this PC (or it is still on its way). A missing record alone means nothing:
            // the DHT forgets the records of a PC that has been off for two hours.
            _ if p.stale > 0 => {
                p.missing += 1;
                p.next_circle = Instant::now() + read_pending;
                if p.missing >= 3 {
                    p.revoked = known.unwrap_or(0);
                    p.circle = None;
                    p.presence = None;
                    p.changed = None;
                    p.missing = 0;
                    p.stale = 0;
                }
            }
            _ => {}
        }
        self.save_peers();
        if let Some(n) = news {
            self.update(|s| {
                s.toasts.push(n);
                s.news += 1;
            });
        }
    }

    fn presence_read(&mut self, key: [u8; 32], v: Option<Vec<u8>>) {
        let timing = self.timing.clone();
        let Some(p) = self.peer(&key) else { return };
        p.reading_presence = false;
        let Some(record) = v else {
            p.next_presence = Instant::now() + timing.read_offline;
            return;
        };
        match read_presence(&record, p.circle.as_ref()) {
            Some((_, Some(presence))) => {
                p.stale = 0;
                if record != p.last {
                    // A new record: online as of now on this PC's clock. The first one read is
                    // trusted only as far as its own time says.
                    let fresh = !p.last.is_empty() || now_unix().abs_diff(presence.time) < timing.online_for.as_secs();
                    if fresh {
                        p.changed = Some(Instant::now());
                    }
                    p.last = record;
                }
                if !presence.off {
                    p.seen = Some(p.seen.unwrap_or(0).max(presence.time));
                }
                let name = clean_name(&presence.name);
                if !name.is_empty() {
                    p.name = name;
                }
                p.presence = Some(presence);
                p.next_presence = Instant::now() + if p.online(&timing) { timing.read_online } else { timing.read_offline };
            }
            Some((_, None)) => {
                // Sealed with a circle key this PC does not have: read their record for it.
                p.stale += 1;
                p.next_circle = Instant::now();
                p.next_presence = Instant::now() + timing.read_online;
            }
            None => p.next_presence = Instant::now() + timing.read_offline,
        }
    }

    fn handle(&mut self, d: Do) {
        match d {
            Do::Presence { game, hosting } => {
                if self.presence != (game.clone(), hosting) {
                    if !hosting {
                        self.invites.clear();
                    }
                    self.presence = (game, hosting);
                    if self.on() {
                        self.soon();
                    }
                }
            }
            Do::Here(here) => {
                if self.here != here {
                    if self.here.product != here.product {
                        self.find_at = Instant::now();
                        self.update(|s| {
                            s.rooms.found.clear();
                            s.rooms.looked = false;
                        });
                    }
                    if here.join.is_none() {
                        self.list_room = false;
                    }
                    self.here = here;
                    self.update_listing();
                }
            }
            Do::ListRoom(on) => {
                self.list_room = on && self.here.join.is_some();
                self.update_listing();
            }
            Do::LockRoom(on) => {
                self.controls.set_locked(on);
                self.toast(if on { "Your room takes no new players" } else { "Your room takes new players again" });
            }
            Do::RemovePlayer(name) => {
                self.controls.remove(&name);
                self.toast(format!("Removed {name} from your room"));
            }
            Do::TurnOn { name } => {
                let name = clean_name(&name);
                if name.is_empty() {
                    return self.problem(Some("Choose the name your friends will see.".into()));
                }
                if self.id.is_none() {
                    match Identity::create(&self.dir) {
                        Ok(id) => self.id = Some(id),
                        Err(e) => return self.problem(Some(format!("Could not make this PC's friend code: {e:#}"))),
                    }
                    self.load_peers();
                }
                self.settings.on = true;
                self.settings.name = name.clone();
                let _ = self.settings.save(&self.dir);
                self.update_listing();
                let code = self.id.as_ref().map(Identity::code);
                self.update(|s| {
                    s.on = true;
                    s.name = name;
                    s.code = code;
                    s.problem = None;
                });
                self.go_online();
            }
            Do::Rename(name) => {
                let name = clean_name(&name);
                if name.is_empty() {
                    return self.problem(Some("Choose the name your friends will see.".into()));
                }
                self.settings.name = name.clone();
                let _ = self.settings.save(&self.dir);
                self.update(|s| s.name = name);
                self.update_listing();
                // The name is in the presence and in every friend's record.
                let now = Instant::now();
                self.peers.iter_mut().for_each(|p| p.next_publish = now);
                self.soon();
            }
            Do::TurnOff | Do::Forget => {
                let forget = d == Do::Forget;
                if self.on() {
                    if let Some(record) = self.presence_record(true) {
                        self.write(Job::Publish, PRESENCE.to_vec(), record);
                    }
                }
                self.settings.on = false;
                if forget {
                    let _ = std::fs::remove_file(self.dir.join(KEY_FILE));
                    self.id = None;
                    self.peers.clear();
                    self.circle = None;
                    self.settings = Settings::default();
                    self.told.clear();
                }
                let _ = self.settings.save(&self.dir);
                self.store = None;
                self.publish_at = None;
                self.invites.clear();
                self.asks.clear();
                self.update_listing();
                self.update(|s| {
                    s.on = false;
                    s.offline = None;
                    s.problem = None;
                    if forget {
                        s.code = None;
                        s.synced = None;
                        s.toasts.push("Your friend code was removed".into());
                    }
                });
            }
            Do::Add(text) => {
                let Some(key) = parse_code(&text) else { return self.problem(Some(not_a_code())) };
                let Some(id) = self.id.clone() else { return self.problem(Some("Switch friends on first.".into())) };
                if key == id.public() {
                    return self.problem(Some("That is your own friend code: send it to your friend.".into()));
                }
                if self.peers.iter().any(|p| p.key == key) {
                    return self.problem(Some("You added them already.".into()));
                }
                let Some(p) = Peer::new(&id, key, &Saved::default()) else { return self.problem(Some(not_a_code())) };
                self.peers.push(p);
                self.save_peers();
                self.update(|s| s.problem = None);
                self.toast("Added. Send them your friend code too: you are friends once they add you");
            }
            Do::Remove(code) => {
                let Some(key) = parse_code(&code) else { return };
                let Some(i) = self.peers.iter().position(|p| p.key == key) else { return };
                let p = self.peers.remove(i);
                let (invite, ask) = (mark(&p.pair, "invite"), mark(&p.pair, "ask"));
                self.invites.retain(|(s, _)| s.mark != invite);
                self.asks.retain(|(s, _)| s.mark != ask);
                self.save_peers();
                // A new circle key, which only the friends left get: the one removed can no
                // longer read this PC's presence.
                let epoch = self.circle.map_or(1, |(_, e)| e + 1);
                self.new_circle(epoch);
                let now = Instant::now();
                self.peers.iter_mut().for_each(|p| p.next_publish = now);
                self.publish_at = Some(now);
            }
            Do::Invite { code, join } => self.invite(&code, &join),
            Do::Ask(code) => {
                let Some(key) = parse_code(&code) else { return };
                let Some(p) = self.peers.iter().find(|p| p.key == key && p.circle.is_some()) else { return };
                let sent = Sent { mark: mark(&p.pair, "ask"), at: now_unix(), join: None };
                let name = p.shown_name();
                self.asks.retain(|(s, _)| s.mark != sent.mark);
                self.asks.push((sent, Instant::now()));
                self.publish_at = Some(Instant::now());
                self.toast(format!("Asked {name} to invite you"));
            }
            Do::DismissInvite(id) => {
                self.dismissed.insert(id);
            }
            Do::DismissAsk(from) => {
                let prefix = ask_id(&from);
                let ids: Vec<String> = self.first_seen.keys().filter(|k| k.starts_with(&prefix)).cloned().collect();
                self.dismissed.extend(ids);
            }
            Do::Quit => {}
        }
        self.refresh();
    }

    /// The window's view of friends, with news for invites and asks not told about yet.
    fn refresh(&mut self) {
        let pro = (self.pro)();
        let (list, locked, game) = (self.list_room, self.controls.locked(), self.here.product.clone());
        self.update(|s| {
            s.pro = pro;
            s.rooms.list = list;
            s.rooms.locked = locked;
            s.rooms.game = game;
        });
        let Some(id) = self.id.clone().filter(|_| self.settings.on) else {
            return self.update(|s| s.synced = None);
        };
        let mut friends = Vec::new();
        let mut sent = Vec::new();
        let mut invites = Vec::new();
        let mut asks = Vec::new();
        let invite_for = self.timing.invite_for;
        for p in &self.peers {
            if p.circle.is_none() {
                sent.push(Person { code: p.code.clone(), name: p.shown_name() });
                continue;
            }
            let online = p.online(&self.timing);
            let presence = p.presence.as_ref().filter(|_| online);
            friends.push(Friend {
                code: p.code.clone(),
                name: p.shown_name(),
                online,
                game: presence.and_then(|x| x.game.clone()),
                hosting: presence.is_some_and(|x| x.hosting),
                seen: p.seen,
            });
            let Some(presence) = presence else { continue };
            let (invite, ask) = (mark(&p.pair, "invite"), mark(&p.pair, "ask"));
            for s in presence.invites.iter().filter(|s| s.mark == invite) {
                let Some(join) = s.join.as_deref().and_then(unb64).and_then(|j| open(&p.pair, b"invite", &j)) else { continue };
                let id = format!("{}{}", invite_id(&p.code), s.at);
                let first = *self.first_seen.entry(id.clone()).or_insert_with(Instant::now);
                if first.elapsed() < invite_for && !self.dismissed.contains(&id) {
                    invites.push(Invite {
                        id,
                        from: p.code.clone(),
                        name: p.shown_name(),
                        game: presence.game.clone(),
                        join: String::from_utf8_lossy(&join).into_owned(),
                    });
                }
            }
            for s in presence.asks.iter().filter(|s| s.mark == ask) {
                let id = format!("{}{}", ask_id(&p.code), s.at);
                let first = *self.first_seen.entry(id.clone()).or_insert_with(Instant::now);
                if first.elapsed() < invite_for && !self.dismissed.contains(&id) {
                    asks.push(Ask { id, from: p.code.clone(), name: p.shown_name() });
                }
            }
        }
        friends.sort_by(|a, b| b.online.cmp(&a.online).then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase())));
        let mut news = Vec::new();
        for i in &invites {
            if self.told.insert(i.id.clone()) {
                news.push(match &i.game {
                    Some(g) => format!("{} invites you to play {g}", i.name),
                    None => format!("{} invites you to their game", i.name),
                });
            }
        }
        for a in &asks {
            if self.told.insert(a.id.clone()) {
                news.push(format!("{} asks to join your game", a.name));
            }
        }
        let synced = Synced {
            me: Me { code: id.code(), name: self.settings.name.clone(), pro },
            friends,
            sent,
            invites,
            asks,
        };
        self.update(|s| {
            s.pro = pro;
            s.synced = Some(synced);
            s.news += news.len() as u32;
            s.toasts.extend(news);
        });
    }
}

fn invite_id(code: &str) -> String {
    format!("invite:{code}:")
}

fn ask_id(code: &str) -> String {
    format!("ask:{code}:")
}

fn not_a_code() -> String {
    "That is not a friend code. Copy your friend's code from the Friends page of their PSP-Connect: it starts with PSPF.".into()
}

impl Worker {
    /// Invites the friend with `code` into the game this PC hosts: the join code goes to them
    /// alone, in this PC's presence.
    fn invite(&mut self, code: &str, join: &str) {
        let Some(key) = parse_code(code) else { return };
        let Some(p) = self.peers.iter().find(|p| p.key == key && p.circle.is_some()) else { return };
        let sent = Sent { mark: mark(&p.pair, "invite"), at: now_unix(), join: Some(b64(&seal(&p.pair, b"invite", join.as_bytes()))) };
        let name = p.shown_name();
        let ask = ask_id(&p.code);
        self.invites.retain(|(s, _)| s.mark != sent.mark);
        self.invites.push((sent, Instant::now()));
        self.dismissed.extend(self.first_seen.keys().filter(|k| k.starts_with(&ask)).cloned().collect::<Vec<_>>());
        self.publish_at = Some(Instant::now());
        self.update(|s| s.problem = None);
        self.toast(format!("Invited {name}"));
    }
}

/// Finding rooms is the Pro version's.
#[cfg(not(feature = "pro"))]
impl Worker {
    fn find_rooms(&mut self, _now: Instant) {}
}

#[cfg(feature = "pro")]
#[path = "../../../pro/app/rooms_pro.rs"]
mod pro_side;

#[cfg(test)]
mod tests {
    use super::*;

    pub(super) fn dir_of(name: &str) -> PathBuf {
        std::env::temp_dir().join(format!("pspconnect-friends-{name}-{}", std::process::id()))
    }

    fn scratch(name: &str) -> PathBuf {
        let d = dir_of(name);
        let _ = std::fs::remove_dir_all(&d);
        d
    }

    pub(super) fn fast() -> Timing {
        Timing {
            publish: Duration::from_millis(300),
            circles: Duration::from_millis(600),
            read_online: Duration::from_millis(100),
            read_offline: Duration::from_millis(100),
            read_pending: Duration::from_millis(100),
            online_for: Duration::from_secs(2),
            invite_for: Duration::from_secs(5),
            soon: Duration::from_millis(20),
            tick: Duration::from_millis(20),
            announce: Duration::from_millis(300),
            find: Duration::from_millis(200),
        }
    }

    #[test]
    fn friend_codes_carry_the_key_and_forgive_typing() {
        let key = Identity::from_seed(&[7; 32]).public();
        let code = friend_code(&key);
        assert!(code.starts_with("PSPF-"), "{code}");
        assert_eq!(code.len(), 5 + 55 + 10, "{code}");
        assert_eq!(parse_code(&code), Some(key));
        let typed = code.to_lowercase().replace('-', " ").replace('0', "o").replace('1', "l");
        assert_eq!(parse_code(&typed), Some(key), "lower case, spaces, O for 0, L for 1");
        assert_eq!(parse_code(&code["PSPF-".len()..]), Some(key), "without PSPF");
        let mut wrong = code.clone().into_bytes();
        let last = wrong.len() - 3;
        wrong[last] = if wrong[last] == b'2' { b'3' } else { b'2' };
        assert_eq!(parse_code(std::str::from_utf8(&wrong).unwrap()), None, "a mistyped character");
        assert_eq!(parse_code(&code[..code.len() - 1]), None, "cut short");
        assert_eq!(clean_code(&typed), Some(code.clone()));
        assert_eq!(short_code(&code), format!("{}\u{2026}", &code[..16]));
        assert_eq!(parse_code("K7Q2M-9XDAB"), None, "a 0.3.0 code");
    }

    #[test]
    fn a_pair_shares_a_key_no_one_else_has() {
        let (a, b, c) = (Identity::from_seed(&[1; 32]), Identity::from_seed(&[2; 32]), Identity::from_seed(&[3; 32]));
        let ab = a.pair_key(&b.public()).unwrap();
        assert_eq!(ab, b.pair_key(&a.public()).unwrap());
        assert_ne!(ab, a.pair_key(&c.public()).unwrap());
        assert_ne!(ab, b.pair_key(&c.public()).unwrap());
        assert_eq!(a.pair_key(&[0; 32]), None, "a key of low order");
        // The same key as ring's from the same seed (the 0.3.0 key file reads the same).
        use ring::signature::{Ed25519KeyPair, KeyPair};
        let ring_key = Ed25519KeyPair::from_seed_unchecked(&[1; 32]).unwrap();
        assert_eq!(ring_key.public_key().as_ref(), a.public());
    }

    #[test]
    fn records_open_only_with_their_key() {
        let k: [u8; 32] = random().unwrap();
        let sealed = seal(&k, b"x", b"hello");
        assert_eq!(open(&k, b"x", &sealed).as_deref(), Some(&b"hello"[..]));
        assert_eq!(open(&k, b"y", &sealed), None, "another purpose");
        assert_eq!(open(&[9; 32], b"x", &sealed), None, "another key");
        let p = Presence { name: "Ana".into(), game: Some("BlazBlue".into()), hosting: true, time: 5, ..Presence::default() };
        let record = presence_record(&k, 3, &p);
        assert_eq!(read_presence(&record, Some(&(k, 3))), Some((3, Some(p))));
        assert_eq!(read_presence(&record, Some(&(k, 2))), Some((3, None)), "an older epoch");
        assert_eq!(read_presence(&record, None), Some((3, None)));
        let pair: [u8; 32] = random().unwrap();
        let r = circle_record(&pair, &k, 3, "Ana");
        assert_eq!(read_circle(&pair, &r), Some((k, 3, "Ana".into())));
        assert_eq!(read_circle(&[1; 32], &r), None);
    }

    #[test]
    fn a_full_presence_fits_in_a_record() {
        let mut w = worker(scratch("fits"));
        w.settings.name = "N".repeat(NAME_MAX);
        w.presence = (Some("G".repeat(120)), true);
        let pair = [5u8; 32];
        let join = "PSPC-041WP-03H0W-G023D-RGPHG-00000-252W0-VGECT-6NE2G-AD82T-GVFDS-Q6ARV-M41J6-AVBFC-HJPTV-SDE9Q-PYV91-WG1G";
        for i in 0..8 {
            let s = Sent { mark: format!("m{i}"), at: i, join: Some(b64(&seal(&pair, b"invite", join.as_bytes()))) };
            w.invites.push((s, Instant::now()));
            w.asks.push((Sent { mark: format!("a{i}"), at: i, join: None }, Instant::now()));
        }
        let record = w.presence_record(false).unwrap();
        assert!(record.len() <= RECORD_MAX - 8, "{}", record.len());
        let (_, p) = read_presence(&record, w.circle.as_ref()).unwrap();
        let p = p.unwrap();
        assert!(!p.invites.is_empty() && p.invites.last().unwrap().at == 7, "the newest invites stay");
    }

    fn worker(dir: PathBuf) -> Worker {
        let (tx, rx) = mpsc::channel();
        Worker {
            dir,
            id: Some(Identity::from_seed(&[4; 32])),
            settings: Settings { on: true, ..Settings::default() },
            circle: Some(([6; 32], 1)),
            peers: Vec::new(),
            presence: (None, false),
            invites: Vec::new(),
            asks: Vec::new(),
            publish_at: None,
            publishing: false,
            seq: 0,
            store: None,
            make_store: Box::new(|| Err("none".into())),
            pro: Box::new(|| false),
            timing: fast(),
            controls: Arc::new(RoomControls::default()),
            list_room: false,
            here: Here::default(),
            announce_at: None,
            announcing: false,
            find_at: Instant::now(),
            finding: false,
            reads: 0,
            dismissed: HashSet::new(),
            first_seen: HashMap::new(),
            told: HashSet::new(),
            shared: Arc::new(Mutex::new(Status::default())),
            notify: Box::new(|| {}),
            events: rx,
            sender: tx,
        }
    }

    /// One PC of a test: its friends thread on `store`, with Pro or without.
    pub(super) fn pc(test: &str, name: &str, store: Arc<dyn Store>, pro: bool, timing: Timing) -> Friends {
        pc_with(test, name, store, pro, timing, Arc::new(RoomControls::default()))
    }

    /// The same, with the controls of its room.
    pub(super) fn pc_with(test: &str, name: &str, store: Arc<dyn Store>, pro: bool, timing: Timing, controls: Arc<RoomControls>) -> Friends {
        let dir = scratch(&format!("{test}-{name}"));
        let f = Friends::start(
            Options { dir, store: Box::new(move || Ok(store.clone())), pro: Box::new(move || pro), timing, controls },
            Box::new(|| {}),
        );
        f.send(Do::TurnOn { name: name.into() });
        f
    }

    /// Waits up to `secs` for the status to be as asked, collecting toasts on the way.
    pub(super) fn wait(f: &Friends, secs: u64, what: &str, ok: impl Fn(&Status) -> bool) -> (Status, Vec<String>) {
        let deadline = Instant::now() + Duration::from_secs(secs);
        let mut toasts = Vec::new();
        loop {
            let s = f.poll();
            toasts.extend(s.toasts.clone());
            if ok(&s) {
                return (s, toasts);
            }
            assert!(Instant::now() < deadline, "{what}: {s:#?}");
            thread::sleep(Duration::from_millis(20));
        }
    }

    pub(super) fn code(f: &Friends) -> String {
        wait(f, 5, "a code", |s| s.code.is_some()).0.code.unwrap()
    }

    pub(super) fn friend(s: &Status, code: &str) -> Option<Friend> {
        s.synced.as_ref()?.friend(code).cloned()
    }

    /// Without Raven Suite Pro, a friend who added this PC is added back.
    #[test]
    fn a_friend_who_added_this_pc_is_added_back() {
        let store: Arc<dyn Store> = Arc::new(Memory::default());
        let ben = pc("back", "Ben", store.clone(), false, fast());
        let b = parse_code(&code(&ben)).unwrap();
        let ana = Identity::from_seed(&[9; 32]);
        let a = ana.code();
        // Ana's record for Ben is out there (she added him): he adds her back.
        let pair = ana.pair_key(&b).unwrap();
        store.put(&ana, Some(&circle_salt(&pair)), &circle_record(&pair, &[7; 32], 1, "Ana"), 1).unwrap();
        ben.send(Do::Add(a.clone()));
        let (_, toasts) = wait(&ben, 10, "Ben adds Ana back", |s| friend(s, &a).is_some_and(|f| f.name == "Ana"));
        assert!(toasts.iter().any(|t| t == "You and Ana are friends now"), "{toasts:?}");
        ben.stop();
    }

    /// Through BitTorrent's real DHT: how long publishing and reading back take from this PC.
    /// `cargo test -p pspconnect --lib -- --ignored real_dht --nocapture`
    #[test]
    #[ignore]
    fn real_dht() {
        let store = Dht::start().unwrap();
        let id = Identity::from_seed(&random().unwrap());
        let k: [u8; 32] = random().unwrap();
        for round in 0..3 {
            let p = Presence { name: "Test".into(), time: now_unix(), ..Presence::default() };
            let record = presence_record(&k, 1, &p);
            let t = Instant::now();
            store.put(&id, Some(PRESENCE), &record, 1000 + round).expect("published");
            let put = t.elapsed();
            let t = Instant::now();
            let got = store.get(&id.public(), Some(PRESENCE));
            println!("round {round}: published in {put:.1?}, read back in {:.1?}", t.elapsed());
            assert_eq!(got, Some(record));
        }
    }
}

/// Two or three PCs becoming friends and inviting each other.
#[cfg(test)]
mod two_pcs {
    use super::tests::{code, dir_of, fast, friend, pc, wait};
    use super::*;

    /// Ana and Ben become friends: Ana adds first, Ben adds back. Neither needs Pro.
    fn ana_and_ben(test: &str, stores: [Arc<dyn Store>; 2], secs: u64, timing: Timing) -> (Friends, Friends, String, String) {
        let [store, ben_store] = stores;
        let (ana, ben) = (pc(test, "Ana", store.clone(), true, timing.clone()), pc(test, "Ben", ben_store, false, timing));
        let (a, b) = (code(&ana), code(&ben));
        ana.send(Do::Add(b.clone()));
        let (s, toasts) = wait(&ana, secs, "Ana waits for Ben", |s| s.synced.as_ref().is_some_and(|y| y.sent.iter().any(|p| p.code == b)));
        assert!(friend(&s, &b).is_none());
        assert!(toasts.iter().any(|t| t.starts_with("Added")), "{toasts:?}");
        // Once Ana's record for Ben is out there, Ben adds her back.
        let ben_id = Identity::load(&dir_of(&format!("{test}-Ben"))).unwrap();
        let ana_key = parse_code(&a).unwrap();
        let salt = circle_salt(&ben_id.pair_key(&ana_key).unwrap());
        let deadline = Instant::now() + Duration::from_secs(secs);
        while store.get(&ana_key, Some(&salt)).is_none() {
            assert!(Instant::now() < deadline, "Ana's record for Ben");
            thread::sleep(Duration::from_millis(50));
        }
        ben.send(Do::Add(a.clone()));
        wait(&ben, secs, "Ben adds Ana back", |s| friend(s, &a).is_some());
        let (_, toasts) = wait(&ana, secs, "Ana sees Ben as a friend, online", |s| friend(s, &b).is_some_and(|f| f.online && f.name == "Ben"));
        assert!(toasts.iter().any(|t| t == "You and Ben are friends now"), "{toasts:?}");
        wait(&ben, secs, "Ben sees Ana online", |s| friend(s, &a).is_some_and(|f| f.online && f.name == "Ana"));
        (ana, ben, a, b)
    }

    #[test]
    fn friends_add_each_other_see_each_other_and_invite() {
        let store: Arc<dyn Store> = Arc::new(Memory::default());
        let (ana, ben, a, b) = ana_and_ben("invite", [store.clone(), store.clone()], 10, fast());

        // What Ana's PSP plays and that she hosts reach Ben.
        ana.send(Do::Presence { game: Some("BlazBlue".into()), hosting: true });
        wait(&ben, 10, "Ben sees Ana host", |s| friend(s, &a).is_some_and(|f| f.hosting && f.game.as_deref() == Some("BlazBlue")));

        // Ben asks, Ana invites; the invite carries the join code to Ben alone.
        ben.send(Do::Ask(a.clone()));
        let (s, toasts) = wait(&ana, 10, "Ana hears Ben ask", |s| s.synced.as_ref().is_some_and(|y| y.asks.len() == 1));
        assert!(toasts.contains(&"Ben asks to join your game".to_string()), "{toasts:?}");
        assert_eq!(s.synced.unwrap().asks[0].from, b);
        ana.send(Do::Invite { code: b.clone(), join: "PSPC-JOIN".into() });
        let (s, toasts) = wait(&ben, 10, "Ben gets the invite", |s| s.synced.as_ref().is_some_and(|y| y.invites.len() == 1));
        let invite = s.synced.unwrap().invites[0].clone();
        assert_eq!((invite.join.as_str(), invite.name.as_str(), invite.game.as_deref()), ("PSPC-JOIN", "Ana", Some("BlazBlue")));
        assert!(toasts.contains(&"Ana invites you to play BlazBlue".to_string()), "{toasts:?}");
        wait(&ana, 10, "the invite answered the ask", |s| s.synced.as_ref().is_some_and(|y| y.asks.is_empty()));
        ben.send(Do::DismissInvite(invite.id.clone()));
        wait(&ben, 10, "dismissed", |s| s.synced.as_ref().is_some_and(|y| y.invites.is_empty()));

        // Ben switches off: Ana sees him offline at once.
        ben.send(Do::TurnOff);
        wait(&ana, 10, "Ben offline", |s| friend(s, &b).is_some_and(|f| !f.online && f.seen.is_some()));
        ana.stop();
        ben.stop();
    }

    #[test]
    fn a_friend_removed_can_no_longer_read() {
        let store: Arc<dyn Store> = Arc::new(Memory::default());
        let (ana, ben, a, b) = ana_and_ben("remove", [store.clone(), store.clone()], 10, fast());
        let cai = pc("remove", "Cai", store.clone(), true, fast());
        let c = code(&cai);
        cai.send(Do::Add(a.clone()));
        ana.send(Do::Add(c.clone()));
        wait(&ana, 10, "Ana and Cai", |s| friend(s, &c).is_some_and(|f| f.online));
        wait(&cai, 10, "Cai sees Ana", |s| friend(s, &a).is_some_and(|f| f.online));

        ana.send(Do::Remove(b.clone()));
        wait(&ana, 10, "Ben gone from Ana's list", |s| s.synced.as_ref().is_some_and(|y| y.friend(&b).is_none() && y.sent.is_empty()));
        // Ben no longer has Ana's circle key: she becomes someone he waits for.
        wait(&ben, 20, "Ben waits for Ana again", |s| s.synced.as_ref().is_some_and(|y| y.sent.iter().any(|p| p.code == a)));
        // Cai got the new key and still sees Ana, hosting now.
        ana.send(Do::Presence { game: Some("MHFU".into()), hosting: true });
        wait(&cai, 10, "Cai still sees Ana", |s| friend(s, &a).is_some_and(|f| f.online && f.game.as_deref() == Some("MHFU")));
        for f in [ana, ben, cai] {
            f.stop();
        }
    }

    #[test]
    fn friends_kept_across_a_restart_and_forgotten() {
        let store: Arc<dyn Store> = Arc::new(Memory::default());
        let (ana, ben, a, b) = ana_and_ben("restart", [store.clone(), store.clone()], 10, fast());
        ana.stop();
        let dir = dir_of("restart-Ana");
        let s2 = store.clone();
        let again = Friends::start(
            Options {
                dir: dir.clone(),
                store: Box::new(move || Ok(s2.clone())),
                pro: Box::new(|| false),
                timing: fast(),
                controls: Arc::new(RoomControls::default()),
            },
            Box::new(|| {}),
        );
        assert_eq!(code(&again), a, "the same key");
        let (_, toasts) = wait(&again, 10, "Ben again", |s| friend(s, &b).is_some_and(|f| f.online));
        assert!(!toasts.iter().any(|t| t.contains("are friends now")), "not news: {toasts:?}");
        again.send(Do::Forget);
        wait(&again, 10, "forgotten", |s| s.code.is_none() && !s.on);
        assert!(!dir.join(KEY_FILE).exists());
        wait(&ben, 10, "Ana offline for Ben", |s| friend(s, &a).is_some_and(|f| !f.online));
        again.stop();
        ben.stop();
    }

    /// Two PCs through a DHT of ten nodes on this PC (mainline's test network).
    #[test]
    fn through_a_test_dht() {
        let net = mainline::Testnet::new(10).unwrap();
        let stores = [Dht::with_bootstrap(&net.bootstrap).unwrap(), Dht::with_bootstrap(&net.bootstrap).unwrap()];
        let (ana, ben, a, _) = ana_and_ben("dht", stores, 60, fast());
        ana.send(Do::Presence { game: Some("BlazBlue".into()), hosting: true });
        wait(&ben, 60, "Ben sees Ana host", |s| friend(s, &a).is_some_and(|f| f.hosting));
        ana.stop();
        ben.stop();
    }

    /// Through BitTorrent's real DHT: a room announced from one DHT client is found by another.
    /// `cargo test -p pspconnect --lib -- --ignored real_dht_rooms --nocapture`
    #[test]
    #[ignore]
    fn real_dht_rooms() {
        let (a, b) = (Dht::start().unwrap(), Dht::start().unwrap());
        let topic = crate::rooms::topic(&format!("TEST{}", now_unix()));
        let port = 20000 + (now_unix() % 20000) as u16;
        let t = Instant::now();
        a.announce(&topic, port).expect("announced");
        println!("announced in {:.1?}", t.elapsed());
        let t = Instant::now();
        let found = b.lookup(&topic);
        println!("found {found:?} in {:.1?}", t.elapsed());
        assert!(found.iter().any(|f| f.port() == port), "{found:?}");
    }

    /// Two PCs (two DHT clients on this one) become friends through BitTorrent's real DHT, and
    /// an invite goes from one to the other: how long each step takes.
    /// `cargo test -p pspconnect --lib -- --ignored real_dht_friends --nocapture`
    #[test]
    #[ignore]
    fn real_dht_friends() {
        let timing = Timing {
            publish: Duration::from_secs(10),
            circles: Duration::from_secs(60),
            read_online: Duration::from_secs(3),
            read_offline: Duration::from_secs(5),
            read_pending: Duration::from_secs(5),
            online_for: Duration::from_secs(40),
            invite_for: Duration::from_secs(120),
            soon: Duration::from_millis(200),
            tick: Duration::from_millis(100),
            ..Timing::default()
        };
        let t = Instant::now();
        let (ana, ben, _, b) = ana_and_ben("real", [Dht::start().unwrap(), Dht::start().unwrap()], 120, timing);
        println!("friends, both online, in {:.1?}", t.elapsed());
        let t = Instant::now();
        ana.send(Do::Presence { game: Some("BlazBlue".into()), hosting: true });
        ana.send(Do::Invite { code: b.clone(), join: "PSPC-REAL".into() });
        wait(&ben, 120, "Ben gets the invite", |s| s.synced.as_ref().is_some_and(|y| y.invites.iter().any(|i| i.join == "PSPC-REAL")));
        println!("the invite arrived in {:.1?}", t.elapsed());
        let t = Instant::now();
        ben.send(Do::TurnOff);
        wait(&ana, 120, "Ben offline", |s| friend(s, &b).is_some_and(|f| !f.online));
        println!("offline seen in {:.1?}", t.elapsed());
        ana.stop();
        ben.stop();
    }
}
