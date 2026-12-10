//! Friends and invites, through Raven Suite's friends service (Raven Suite's `docs/friends.md`
//! is the contract): a friend code for this PC, a friends list that shows who is online and
//! what they play, friend requests, and invites that a friend accepts with one click.
//!
//! Nothing is sent until the user switches friends on. Then this PC has an Ed25519 key, kept in
//! `%LOCALAPPDATA%\PSP-Connect\friends-key.txt`, which signs every request; its friend code is
//! made from the public key. A thread of its own says "online" every half minute or so while the
//! app runs, with the game the PSP plays and whether this PC hosts, and hears what is new.
//! Adding friends and inviting them is Raven Suite Pro (`connect.friends`); everything else is
//! free, so the friends a supporter adds need no Pro.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use anyhow::{Context, Result};
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine;
use ring::rand::{SecureRandom, SystemRandom};
use ring::signature::{Ed25519KeyPair, KeyPair};
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};

use crate::pro;

/// Raven Suite's friends service.
pub const SERVICE: &str = "https://raven-suite-friends.raven-suite.workers.dev";
/// In debug builds only: the address of another copy of the service (a local one, for tests).
pub const SERVICE_VAR: &str = "PSP_CONNECT_FRIENDS_URL";

const KEY_FILE: &str = "friends-key.txt";
const SETTINGS_FILE: &str = "friends.json";
const ALPHABET: &[u8; 32] = b"0123456789ABCDEFGHJKMNPQRSTVWXYZ";
/// The longest name the service takes.
pub const NAME_MAX: usize = 24;
/// After a sync that did not work, the next try.
const RETRY: Duration = Duration::from_secs(30);
/// How soon a change of game or hosting is told.
const SOON: Duration = Duration::from_secs(1);

pub fn service_url() -> String {
    #[cfg(debug_assertions)]
    if let Some(url) = std::env::var(SERVICE_VAR).ok().filter(|u| !u.trim().is_empty()) {
        return url.trim().trim_end_matches('/').to_string();
    }
    SERVICE.to_string()
}

// ---- the friend code -------------------------------------------------------------------------

/// The friend code of a public key: SHA-256 over `raven-suite-friend:` and the key's 32 bytes,
/// its first 50 bits in Crockford's base32, as `XXXXX-XXXXX`.
pub fn friend_code(public: &[u8]) -> String {
    let mut text = b"raven-suite-friend:".to_vec();
    text.extend_from_slice(public);
    let h = ring::digest::digest(&ring::digest::SHA256, &text);
    let b = h.as_ref();
    let n = u64::from_be_bytes([0, b[0], b[1], b[2], b[3], b[4], b[5], b[6]]) >> 6;
    let chars: String = (0..10).map(|i| ALPHABET[((n >> (45 - 5 * i)) & 31) as usize] as char).collect();
    format!("{}-{}", &chars[..5], &chars[5..])
}

/// A friend code as someone typed it, made regular (upper case, no spaces or dashes, O as 0,
/// I and L as 1), or `None` if it is not one.
pub fn clean_code(text: &str) -> Option<String> {
    let chars: String = text
        .chars()
        .filter(|c| !c.is_whitespace() && *c != '-')
        .map(|c| match c.to_ascii_uppercase() {
            'O' => '0',
            'I' | 'L' => '1',
            c => c,
        })
        .collect();
    (chars.len() == 10 && chars.bytes().all(|c| ALPHABET.contains(&c))).then(|| format!("{}-{}", &chars[..5], &chars[5..]))
}

/// A name as the service keeps it: trimmed, without control characters, at most 24 characters.
pub fn clean_name(name: &str) -> String {
    let kept: String = name.chars().filter(|c| !c.is_control()).collect();
    kept.trim().chars().take(NAME_MAX).collect::<String>().trim().to_string()
}

// ---- this PC's key ---------------------------------------------------------------------------

/// This PC to the friends service: an Ed25519 key pair.
pub struct Identity {
    pair: Ed25519KeyPair,
}

fn b64(bytes: &[u8]) -> String {
    URL_SAFE_NO_PAD.encode(bytes)
}

fn now_unix() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

impl Identity {
    pub fn from_seed(seed: &[u8; 32]) -> Identity {
        Identity { pair: Ed25519KeyPair::from_seed_unchecked(seed).expect("a seed is 32 bytes") }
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
        let mut seed = [0u8; 32];
        SystemRandom::new().fill(&mut seed).map_err(|_| anyhow::anyhow!("Windows gave no random numbers"))?;
        std::fs::create_dir_all(dir).with_context(|| format!("creating {}", dir.display()))?;
        let hex: String = seed.iter().map(|b| format!("{b:02x}")).collect();
        write_replacing(&dir.join(KEY_FILE), hex.as_bytes())?;
        Ok(Identity::from_seed(&seed))
    }

    pub fn public(&self) -> &[u8] {
        self.pair.public_key().as_ref()
    }

    pub fn code(&self) -> String {
        friend_code(self.public())
    }

    /// The body of a request: the payload (`v`, `op`, `key`, `time` and the op's fields) as
    /// base64url, and its signature.
    pub fn request(&self, op: &str, fields: &Map<String, Value>, time: u64) -> String {
        let mut payload = Map::new();
        payload.insert("v".into(), json!(1));
        payload.insert("op".into(), json!(op));
        payload.insert("key".into(), json!(b64(self.public())));
        payload.insert("time".into(), json!(time));
        for (k, v) in fields {
            payload.insert(k.clone(), v.clone());
        }
        let bytes = serde_json::to_vec(&Value::Object(payload)).expect("JSON");
        let signature = self.pair.sign(&bytes);
        json!({ "payload": b64(&bytes), "signature": b64(signature.as_ref()) }).to_string()
    }
}

/// Writes a file whole: a new file beside it, renamed over it.
fn write_replacing(path: &Path, bytes: &[u8]) -> Result<()> {
    let tmp = path.with_extension("tmp");
    std::fs::write(&tmp, bytes).with_context(|| format!("writing {}", tmp.display()))?;
    std::fs::rename(&tmp, path).with_context(|| format!("writing {}", path.display()))
}

// ---- settings --------------------------------------------------------------------------------

/// `friends.json`: whether friends are on, and the name friends see.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Settings {
    #[serde(default)]
    pub on: bool,
    #[serde(default)]
    pub name: String,
}

impl Settings {
    pub fn load(dir: &Path) -> Settings {
        std::fs::read(dir.join(SETTINGS_FILE)).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
    }

    pub fn save(&self, dir: &Path) -> Result<()> {
        std::fs::create_dir_all(dir)?;
        write_replacing(&dir.join(SETTINGS_FILE), &serde_json::to_vec_pretty(self)?)
    }
}

// ---- what the service says -------------------------------------------------------------------

#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
pub struct Me {
    pub code: String,
    pub name: String,
    #[serde(default)]
    pub pro: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
pub struct Friend {
    pub code: String,
    pub name: String,
    #[serde(default)]
    pub online: bool,
    #[serde(default)]
    pub game: Option<String>,
    #[serde(default)]
    pub hosting: bool,
    /// Their last sync (Unix seconds), if the service has seen them since it started.
    #[serde(default)]
    pub seen: Option<u64>,
}

/// Someone who asked to be friends, or whom this PC asked.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
pub struct Person {
    pub code: String,
    pub name: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
pub struct Invite {
    pub id: String,
    pub from: String,
    pub name: String,
    #[serde(default)]
    pub game: Option<String>,
    /// The join code to join with.
    pub join: String,
    pub expires: u64,
}

/// A friend asking this PC, while it hosts, to invite them.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
pub struct Ask {
    pub from: String,
    pub name: String,
    #[serde(default)]
    pub at: u64,
}

fn default_next() -> u64 {
    25
}

/// The answer to `sync`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
pub struct Synced {
    pub me: Me,
    #[serde(default)]
    pub friends: Vec<Friend>,
    #[serde(default)]
    pub requests: Vec<Person>,
    #[serde(default)]
    pub sent: Vec<Person>,
    #[serde(default)]
    pub invites: Vec<Invite>,
    #[serde(default)]
    pub asks: Vec<Ask>,
    #[serde(default = "default_next")]
    pub next: u64,
}

impl Synced {
    pub fn friend(&self, code: &str) -> Option<&Friend> {
        self.friends.iter().find(|f| f.code == code)
    }
}

/// Why a request did not work.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Failure {
    /// The service answered with an error: its code (`pro-needed`, …) and its sentence.
    Refused { error: String, message: String },
    /// The service could not be reached, or answered nonsense.
    Unreachable(String),
}

impl Failure {
    /// In words for the window.
    pub fn message(&self) -> String {
        match self {
            Failure::Refused { message, .. } => message.clone(),
            Failure::Unreachable(_) => "Raven Suite's friends service could not be reached. Is this PC online?".into(),
        }
    }

    pub fn is(&self, error: &str) -> bool {
        matches!(self, Failure::Refused { error: e, .. } if e == error)
    }
}

/// What the friends service is to the thread: something that answers signed requests.
pub trait Service: Send {
    fn call(&self, id: &Identity, op: &str, fields: Map<String, Value>) -> std::result::Result<Value, Failure>;
}

/// The friends service over HTTPS.
pub struct Http {
    base: String,
    agent: ureq::Agent,
}

impl Http {
    pub fn new(base: &str) -> Http {
        let agent: ureq::Agent = ureq::Agent::config_builder()
            .timeout_global(Some(Duration::from_secs(12)))
            .http_status_as_error(false)
            .build()
            .into();
        Http { base: base.trim_end_matches('/').to_string(), agent }
    }
}

impl Service for Http {
    fn call(&self, id: &Identity, op: &str, fields: Map<String, Value>) -> std::result::Result<Value, Failure> {
        let body = id.request(op, &fields, now_unix());
        let reply = self
            .agent
            .post(&format!("{}/v1/{op}", self.base))
            .header("Content-Type", "application/json")
            .header("User-Agent", concat!("PSP-Connect/", env!("CARGO_PKG_VERSION")))
            .send(body.as_str());
        let mut reply = reply.map_err(|e| Failure::Unreachable(e.to_string()))?;
        let status = reply.status().as_u16();
        let text = reply.body_mut().read_to_string().map_err(|e| Failure::Unreachable(e.to_string()))?;
        let v: Value = serde_json::from_str(&text).map_err(|_| Failure::Unreachable(format!("HTTP {status}: not JSON")))?;
        if status == 200 {
            return Ok(v);
        }
        match (v["error"].as_str(), v["message"].as_str()) {
            (Some(e), Some(m)) => Err(Failure::Refused { error: e.into(), message: m.into() }),
            _ => Err(Failure::Unreachable(format!("HTTP {status}"))),
        }
    }
}

// ---- the thread ------------------------------------------------------------------------------

/// Friends as the window shows them.
#[derive(Debug, Clone, Default)]
pub struct Status {
    /// Switched on.
    pub on: bool,
    /// The name friends see.
    pub name: String,
    /// This PC's friend code, once it has a key.
    pub code: Option<String>,
    /// This PC's Raven Suite Pro unlocks adding friends and inviting them.
    pub pro: bool,
    /// What the service said last.
    pub synced: Option<Synced>,
    /// Why the service cannot be reached (friends then show as they were).
    pub offline: Option<String>,
    /// Why the last thing asked for did not work.
    pub problem: Option<String>,
    /// Something asked for is under way.
    pub busy: bool,
    /// Short messages to show once (move to the caller with [`Friends::poll`]).
    pub toasts: Vec<String>,
    /// Invites, asks and friend requests that came since the last poll: the window flashes.
    pub news: u32,
}

/// What the window asks of friends.
#[derive(Debug, Clone, PartialEq)]
pub enum Do {
    /// Switch friends on with this name (the first time makes this PC's key).
    TurnOn { name: String },
    /// Switch friends off: friends see this PC offline. The key and friends stay.
    TurnOff,
    /// Remove this PC from the friends service: friends, requests and the friend code go.
    Forget,
    Rename(String),
    /// Ask someone to be friends, by their friend code (Pro).
    Add(String),
    Answer { code: String, accept: bool },
    /// A friend, or a request sent or received.
    Remove(String),
    /// Invite a friend into the game this PC hosts (Pro).
    Invite { code: String, join: String, game: Option<String> },
    /// Ask a friend who hosts to invite this PC.
    Ask(String),
    DismissInvite(String),
    DismissAsk(String),
    /// What the PSP plays and whether this PC hosts, as it is now.
    Presence { game: Option<String>, hosting: bool },
    Quit,
}

pub struct Friends {
    shared: Arc<Mutex<Status>>,
    commands: Sender<Do>,
    worker: Option<JoinHandle<()>>,
}

impl Friends {
    /// Starts the thread, with this PC's files in `dir`. `notify` is called (from that thread)
    /// whenever the status changes.
    pub fn start(dir: PathBuf, service: Box<dyn Service>, notify: Box<dyn Fn() + Send>) -> Friends {
        let settings = Settings::load(&dir);
        let id = Identity::load(&dir);
        let shared = Arc::new(Mutex::new(Status {
            on: settings.on && id.is_some(),
            name: settings.name.clone(),
            code: id.as_ref().map(Identity::code),
            pro: pro::unlocked(pro::FRIENDS),
            ..Status::default()
        }));
        let (tx, rx) = mpsc::channel();
        let worker = Worker {
            dir,
            service,
            id,
            settings,
            presence: (None, false),
            next_sync: None,
            known: HashSet::new(),
            first: true,
            shared: shared.clone(),
            notify,
            commands: rx,
        };
        let worker = thread::spawn(move || worker.run());
        Friends { shared, commands: tx, worker: Some(worker) }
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
        let _ = self.commands.send(d);
    }

    /// Says "offline" to the service (if friends are on) and ends the thread, waiting up to
    /// two seconds.
    pub fn stop(mut self) {
        let _ = self.commands.send(Do::Quit);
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

struct Worker {
    dir: PathBuf,
    service: Box<dyn Service>,
    id: Option<Identity>,
    settings: Settings,
    /// The game the PSP plays, and whether this PC hosts.
    presence: (Option<String>, bool),
    next_sync: Option<Instant>,
    /// Invites, asks and requests already told about.
    known: HashSet<String>,
    /// The first sync of this start: what is waiting is news only once.
    first: bool,
    shared: Arc<Mutex<Status>>,
    notify: Box<dyn Fn() + Send>,
    commands: Receiver<Do>,
}

impl Worker {
    fn run(mut self) {
        if self.on() {
            self.next_sync = Some(Instant::now());
        }
        loop {
            let wait = match self.next_sync {
                Some(t) => t.saturating_duration_since(Instant::now()),
                None => Duration::from_secs(3600),
            };
            match self.commands.recv_timeout(wait) {
                Ok(Do::Quit) | Err(RecvTimeoutError::Disconnected) => break,
                Ok(d) => self.handle(d),
                Err(RecvTimeoutError::Timeout) => {
                    if self.on() {
                        self.sync();
                    } else {
                        self.next_sync = None;
                    }
                }
            }
        }
        if self.on() {
            if let Some(id) = &self.id {
                let _ = self.service.call(id, "bye", Map::new());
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
        self.update(|s| s.problem = p);
    }

    fn call(&self, op: &str, fields: Map<String, Value>) -> std::result::Result<Value, Failure> {
        let Some(id) = &self.id else {
            return Err(Failure::Refused { error: "bad-request".into(), message: "Switch friends on first.".into() });
        };
        self.service.call(id, op, fields)
    }

    /// Fields with this PC's entitlement, if the hub has put one here.
    fn with_entitlement(mut fields: Map<String, Value>) -> Map<String, Value> {
        if let Some(sealed) = pro::read_sealed() {
            fields.insert("entitlement".into(), json!({ "payload": sealed.payload, "signature": sealed.signature }));
        }
        fields
    }

    fn friend_name(&self, code: &str) -> String {
        let s = self.shared.lock().unwrap();
        s.synced
            .as_ref()
            .and_then(|y| {
                y.friends
                    .iter()
                    .map(|f| (&f.code, &f.name))
                    .chain(y.requests.iter().map(|p| (&p.code, &p.name)))
                    .chain(y.sent.iter().map(|p| (&p.code, &p.name)))
                    .find(|(c, _)| *c == code)
                    .map(|(_, n)| n.clone())
            })
            .unwrap_or_else(|| code.to_string())
    }

    /// Runs an action: busy meanwhile, its failure as the problem, then a sync to show the result.
    fn act(&mut self, op: &str, fields: Map<String, Value>, done: impl FnOnce(&Worker, &Value)) {
        self.update(|s| {
            s.busy = true;
            s.problem = None;
        });
        let result = self.call(op, fields);
        self.update(|s| s.busy = false);
        match result {
            Ok(v) => {
                done(self, &v);
                self.sync();
            }
            Err(f) => self.problem(Some(f.message())),
        }
    }

    fn handle(&mut self, d: Do) {
        match d {
            Do::Presence { game, hosting } => {
                if self.presence != (game.clone(), hosting) {
                    self.presence = (game, hosting);
                    if self.on() {
                        let soon = Instant::now() + SOON;
                        self.next_sync = Some(self.next_sync.map_or(soon, |t| t.min(soon)));
                    }
                }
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
                }
                self.settings = Settings { on: true, name: name.clone() };
                let _ = self.settings.save(&self.dir);
                let code = self.id.as_ref().map(Identity::code);
                self.update(|s| {
                    s.on = true;
                    s.name = name;
                    s.code = code;
                    s.problem = None;
                });
                self.sync();
            }
            Do::Rename(name) => {
                let name = clean_name(&name);
                if name.is_empty() {
                    return self.problem(Some("Choose the name your friends will see.".into()));
                }
                self.settings.name = name.clone();
                let _ = self.settings.save(&self.dir);
                self.update(|s| s.name = name);
                if self.on() {
                    self.sync();
                }
            }
            Do::TurnOff => {
                if self.on() {
                    let _ = self.call("bye", Map::new());
                }
                self.settings.on = false;
                let _ = self.settings.save(&self.dir);
                self.next_sync = None;
                self.update(|s| {
                    s.on = false;
                    s.synced = None;
                    s.offline = None;
                    s.problem = None;
                });
            }
            Do::Forget => {
                if self.id.is_some() {
                    if let Err(f) = self.call("forget", Map::new()) {
                        return self.problem(Some(f.message()));
                    }
                }
                let _ = std::fs::remove_file(self.dir.join(KEY_FILE));
                self.id = None;
                self.settings.on = false;
                let _ = self.settings.save(&self.dir);
                self.next_sync = None;
                self.known.clear();
                self.update(|s| {
                    s.on = false;
                    s.code = None;
                    s.synced = None;
                    s.offline = None;
                    s.problem = None;
                    s.toasts.push("Your friend code was removed".into());
                });
            }
            Do::Add(text) => {
                let Some(code) = clean_code(&text) else {
                    return self.problem(Some(
                        "That is not a friend code. A friend code has ten letters and digits, such as K7Q2M-9XDAB.".into(),
                    ));
                };
                if Some(&code) == self.id.as_ref().map(Identity::code).as_ref() {
                    return self.problem(Some("That is your own friend code: send it to your friend.".into()));
                }
                let fields = Self::with_entitlement(Map::from_iter([("friend".to_string(), json!(code))]));
                self.act("add", fields, |w, v| {
                    let name = w.friend_name(&code);
                    w.toast(if v["result"] == "friends" {
                        format!("You and {name} are friends")
                    } else {
                        "Asked. They show up here once they accept".to_string()
                    });
                });
            }
            Do::Answer { code, accept } => {
                let name = self.friend_name(&code);
                let fields = Map::from_iter([("friend".to_string(), json!(code)), ("accept".to_string(), json!(accept))]);
                self.act("answer", fields, |w, v| {
                    if v["result"] == "friends" {
                        w.toast(format!("You and {name} are friends"));
                    }
                });
            }
            Do::Remove(code) => {
                self.act("remove", Map::from_iter([("friend".to_string(), json!(code))]), |_, _| {});
            }
            Do::Invite { code, join, game } => {
                let name = self.friend_name(&code);
                let fields = Self::with_entitlement(Map::from_iter([
                    ("friend".to_string(), json!(code)),
                    ("join".to_string(), json!(join)),
                    ("game".to_string(), json!(game)),
                ]));
                self.act("invite", fields, |w, _| w.toast(format!("Invited {name}")));
            }
            Do::Ask(code) => {
                let name = self.friend_name(&code);
                self.act("ask", Map::from_iter([("friend".to_string(), json!(code))]), |w, _| {
                    w.toast(format!("Asked {name} to invite you"))
                });
            }
            Do::DismissInvite(id) => {
                self.update(|s| {
                    if let Some(y) = &mut s.synced {
                        y.invites.retain(|i| i.id != id);
                    }
                });
                self.act("dismiss", Map::from_iter([("invite".to_string(), json!(id))]), |_, _| {});
            }
            Do::DismissAsk(code) => {
                self.update(|s| {
                    if let Some(y) = &mut s.synced {
                        y.asks.retain(|a| a.from != code);
                    }
                });
                self.act("dismiss", Map::from_iter([("ask".to_string(), json!(code))]), |_, _| {});
            }
            Do::Quit => {}
        }
    }

    /// Says this PC is online (with its game and hosting) and takes what is new.
    fn sync(&mut self) {
        if !self.on() {
            return;
        }
        let (game, hosting) = self.presence.clone();
        let fields = Self::with_entitlement(Map::from_iter([
            ("name".to_string(), json!(self.settings.name)),
            ("game".to_string(), json!(game)),
            ("hosting".to_string(), json!(hosting)),
        ]));
        let pro = pro::unlocked(pro::FRIENDS);
        match self.call("sync", fields).and_then(|v| {
            serde_json::from_value::<Synced>(v).map_err(|e| Failure::Unreachable(format!("an answer it did not expect: {e}")))
        }) {
            Ok(y) => {
                self.next_sync = Some(Instant::now() + Duration::from_secs(y.next.clamp(10, 300)));
                let mut news = Vec::new();
                let mut seen = HashSet::new();
                for i in &y.invites {
                    let key = format!("invite:{}", i.id);
                    if !self.known.contains(&key) {
                        news.push(match &i.game {
                            Some(g) => format!("{} invites you to play {g}", i.name),
                            None => format!("{} invites you to their game", i.name),
                        });
                    }
                    seen.insert(key);
                }
                for a in &y.asks {
                    let key = format!("ask:{}:{}", a.from, a.at);
                    if !self.known.contains(&key) {
                        news.push(format!("{} asks to join your game", a.name));
                    }
                    seen.insert(key);
                }
                for r in &y.requests {
                    let key = format!("request:{}", r.code);
                    if !self.known.contains(&key) {
                        news.push(format!("{} wants to be friends", r.name));
                    }
                    seen.insert(key);
                }
                let first = std::mem::replace(&mut self.first, false);
                self.known = seen;
                self.update(|s| {
                    s.pro = pro;
                    s.synced = Some(y);
                    s.offline = None;
                    if !news.is_empty() {
                        s.news += news.len() as u32;
                        if first && news.len() > 1 {
                            s.toasts.push("New in Friends".into());
                        } else {
                            s.toasts.extend(news);
                        }
                    }
                });
            }
            Err(f) => {
                self.next_sync = Some(Instant::now() + RETRY);
                let offline = f.message();
                self.update(|s| {
                    s.pro = pro;
                    s.offline = Some(offline);
                });
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ring::signature::{UnparsedPublicKey, ED25519};

    fn scratch(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("pspconnect-friends-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        d
    }

    #[test]
    fn friend_codes_as_documented() {
        let counting: Vec<u8> = (0..32).collect();
        assert_eq!(friend_code(&counting), "JE5D0-ZXT1A");
        assert_eq!(friend_code(&[0xff; 32]), "NHM9B-PEY2D");
    }

    #[test]
    fn typed_codes_are_made_regular() {
        assert_eq!(clean_code("JE5D0-ZXT1A").as_deref(), Some("JE5D0-ZXT1A"));
        assert_eq!(clean_code(" je5do zxtia ").as_deref(), Some("JE5D0-ZXT1A"), "O as 0, I as 1, spaces");
        assert_eq!(clean_code("je5d0zxt1a").as_deref(), Some("JE5D0-ZXT1A"));
        assert_eq!(clean_code("JE5D0-ZXTLA").as_deref(), Some("JE5D0-ZXT1A"), "L as 1");
        assert_eq!(clean_code("JE5D0-ZXT1"), None, "too short");
        assert_eq!(clean_code("JE5D0-ZXT1AA"), None, "too long");
        assert_eq!(clean_code("JE5D0-ZXTUA"), None, "U is not in the alphabet");
        assert_eq!(clean_code("PSPC-ABCDE"), None);
    }

    #[test]
    fn names_are_cleaned() {
        assert_eq!(clean_name("  Mahir \n"), "Mahir");
        assert_eq!(clean_name("a\u{7}b"), "ab");
        assert_eq!(clean_name(&"x".repeat(40)).chars().count(), NAME_MAX);
        assert_eq!(clean_name("   "), "");
    }

    #[test]
    fn requests_are_signed_as_the_contract_says() {
        let id = Identity::from_seed(&[7; 32]);
        let fields = Map::from_iter([("friend".to_string(), json!("JE5D0-ZXT1A"))]);
        let body: Value = serde_json::from_str(&id.request("add", &fields, 1796817600)).unwrap();
        let payload = URL_SAFE_NO_PAD.decode(body["payload"].as_str().unwrap()).unwrap();
        let signature = URL_SAFE_NO_PAD.decode(body["signature"].as_str().unwrap()).unwrap();
        assert_eq!(signature.len(), 64);
        UnparsedPublicKey::new(&ED25519, id.public()).verify(&payload, &signature).expect("verifies");
        let p: Value = serde_json::from_slice(&payload).unwrap();
        assert_eq!(p["v"], 1);
        assert_eq!(p["op"], "add");
        assert_eq!(p["time"], 1796817600u64);
        assert_eq!(p["friend"], "JE5D0-ZXT1A");
        assert_eq!(URL_SAFE_NO_PAD.decode(p["key"].as_str().unwrap()).unwrap(), id.public());
        assert_eq!(body.as_object().unwrap().len(), 2);
    }

    #[test]
    fn the_key_is_kept_and_read_back() {
        let dir = scratch("key");
        assert!(Identity::load(&dir).is_none());
        let made = Identity::create(&dir).unwrap();
        let read = Identity::load(&dir).unwrap();
        assert_eq!(made.public(), read.public());
        assert_eq!(made.code(), read.code());
        std::fs::write(dir.join(KEY_FILE), "not hex").unwrap();
        assert!(Identity::load(&dir).is_none());
        let s = Settings { on: true, name: "Mahir".into() };
        s.save(&dir).unwrap();
        assert_eq!(Settings::load(&dir), s);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn reads_the_documented_sync_answer() {
        let y: Synced = serde_json::from_str(
            r#"{
              "me": { "code": "K7Q2M-9XDAB", "name": "Mahir", "pro": true },
              "friends": [ { "code": "4FJ8R-20MZQ", "name": "Sam", "online": true, "game": "Monster Hunter Freedom Unite", "hosting": false, "seen": 1796817590 },
                           { "code": "Z0P4N-6YHC2", "name": "Robin", "online": false, "game": null, "hosting": false, "seen": null } ],
              "requests": [ { "code": "8BWQE-1KTT3", "name": "Alex" } ],
              "sent": [],
              "invites": [ { "id": "c1f0", "from": "4FJ8R-20MZQ", "name": "Sam", "game": null, "join": "PSPC-X", "expires": 1796818200 } ],
              "asks": [ { "from": "4FJ8R-20MZQ", "name": "Sam", "at": 1796817580 } ],
              "next": 25
            }"#,
        )
        .unwrap();
        assert!(y.me.pro);
        assert_eq!(y.friends.len(), 2);
        assert_eq!(y.friend("4FJ8R-20MZQ").unwrap().game.as_deref(), Some("Monster Hunter Freedom Unite"));
        assert_eq!(y.friends[1].seen, None);
        assert_eq!(y.invites[0].join, "PSPC-X");
        assert_eq!(y.asks[0].at, 1796817580);
        let bare: Synced = serde_json::from_str(r#"{ "me": { "code": "K7Q2M-9XDAB", "name": "M" } }"#).unwrap();
        assert_eq!((bare.next, bare.friends.len(), bare.me.pro), (25, 0, false));
    }

    /// A stand-in service: answers from a list, and keeps what was asked.
    struct Fake {
        asked: Arc<Mutex<Vec<(String, Map<String, Value>)>>>,
        answers: Arc<Mutex<Vec<std::result::Result<Value, Failure>>>>,
    }

    impl Service for Fake {
        fn call(&self, _id: &Identity, op: &str, fields: Map<String, Value>) -> std::result::Result<Value, Failure> {
            self.asked.lock().unwrap().push((op.to_string(), fields));
            let mut answers = self.answers.lock().unwrap();
            if op == "sync" {
                // The next sync answer, or an empty one.
                if let Some(i) = answers.iter().position(|a| matches!(a, Ok(v) if v.get("me").is_some())) {
                    return answers.remove(i);
                }
                return Ok(json!({ "me": { "code": "JE5D0-ZXT1A", "name": "Me" }, "next": 25 }));
            }
            if let Some(i) = answers.iter().position(|a| !matches!(a, Ok(v) if v.get("me").is_some())) {
                return answers.remove(i);
            }
            Ok(json!({ "result": "ok" }))
        }
    }

    fn wait_for(friends: &Friends, what: impl Fn(&Status) -> bool) -> Status {
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            let s = friends.shared.lock().unwrap().clone();
            if what(&s) || Instant::now() > deadline {
                return s;
            }
            thread::sleep(Duration::from_millis(10));
        }
    }

    #[test]
    fn the_thread_switches_on_syncs_tells_news_and_forgets() {
        let dir = scratch("thread");
        let asked = Arc::new(Mutex::new(Vec::new()));
        let answers = Arc::new(Mutex::new(Vec::new()));
        let fake = Fake { asked: asked.clone(), answers: answers.clone() };
        let friends = Friends::start(dir.clone(), Box::new(fake), Box::new(|| {}));
        assert!(!friends.poll().on, "off until switched on");
        assert!(asked.lock().unwrap().is_empty(), "nothing is sent before that");

        friends.send(Do::TurnOn { name: "   ".into() });
        let s = wait_for(&friends, |s| s.problem.is_some());
        assert!(!s.on && s.problem.is_some(), "a name is needed");

        friends.send(Do::TurnOn { name: " Mahir ".into() });
        let s = wait_for(&friends, |s| s.synced.is_some());
        assert!(s.on && s.code.is_some() && s.problem.is_none());
        assert!(dir.join(KEY_FILE).exists());
        assert_eq!(Settings::load(&dir), Settings { on: true, name: "Mahir".into() });
        let (op, fields) = asked.lock().unwrap().last().cloned().unwrap();
        assert_eq!((op.as_str(), &fields["name"], &fields["hosting"]), ("sync", &json!("Mahir"), &json!(false)));

        // A change of game is told about at once.
        friends.send(Do::Presence { game: Some("BlazBlue".into()), hosting: true });
        let deadline = Instant::now() + Duration::from_secs(5);
        while Instant::now() < deadline && !asked.lock().unwrap().iter().any(|(_, f)| f["game"] == "BlazBlue") {
            thread::sleep(Duration::from_millis(10));
        }
        assert!(asked.lock().unwrap().iter().any(|(_, f)| f["game"] == "BlazBlue" && f["hosting"] == true));

        // An invite is news once.
        let invite = json!({ "me": { "code": "JE5D0-ZXT1A", "name": "Mahir" },
            "invites": [ { "id": "i1", "from": "NHM9B-PEY2D", "name": "Sam", "game": "BlazBlue", "join": "PSPC-X", "expires": 9 } ] });
        answers.lock().unwrap().push(Ok(invite.clone()));
        answers.lock().unwrap().push(Ok(json!({ "result": "ok" })));
        friends.send(Do::Ask("NHM9B-PEY2D".into()));
        let s = wait_for(&friends, |s| s.synced.as_ref().is_some_and(|y| !y.invites.is_empty()));
        assert!(s.toasts.iter().any(|t| t == "Sam invites you to play BlazBlue"), "{:?}", s.toasts);
        assert_eq!(s.news, 1);
        let polled = friends.poll();
        assert_eq!(polled.news, 1);
        answers.lock().unwrap().push(Ok(invite));
        friends.send(Do::Remove("NHM9B-PEY2D".into()));
        let deadline = Instant::now() + Duration::from_secs(5);
        let removed_and_synced = || {
            let asked = asked.lock().unwrap();
            asked.iter().position(|(op, _)| op == "remove").is_some_and(|i| asked[i..].iter().any(|(op, _)| op == "sync"))
        };
        while Instant::now() < deadline && !(removed_and_synced() && answers.lock().unwrap().is_empty()) {
            thread::sleep(Duration::from_millis(10));
        }
        let s = wait_for(&friends, |s| !s.busy);
        assert_eq!(s.news, 0, "the same invite is not news again");

        // A refusal is the problem, in the service's words.
        answers.lock().unwrap().push(Err(Failure::Refused { error: "pro-needed".into(), message: "Pro, please.".into() }));
        friends.send(Do::Add("NHM9B-PEY2D".into()));
        let s = wait_for(&friends, |s| s.problem.is_some());
        assert_eq!(s.problem.as_deref(), Some("Pro, please."));
        friends.send(Do::Add("not a code".into()));
        let s = wait_for(&friends, |s| s.problem.as_deref().is_some_and(|p| p.starts_with("That is not")));
        assert!(s.problem.unwrap().contains("ten letters and digits"));

        friends.send(Do::Forget);
        let s = wait_for(&friends, |s| s.code.is_none());
        assert!(!s.on && s.synced.is_none());
        assert!(!dir.join(KEY_FILE).exists());
        assert!(asked.lock().unwrap().iter().any(|(op, _)| op == "forget"));
        friends.stop();
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// HTTPS from this client to a Cloudflare Worker (Raven Suite's support service, which has a
    /// health check): rustls, its root certificates and the agent's settings work.
    #[test]
    #[ignore]
    fn https_reaches_cloudflare() {
        let http = Http::new("https://raven-suite-support.raven-suite.workers.dev");
        let mut reply = http.agent.get(&format!("{}/v1/health", http.base)).call().expect("HTTPS works");
        assert_eq!(reply.status().as_u16(), 200);
        assert!(reply.body_mut().read_to_string().unwrap().contains("ok"));
    }

    /// Against the deployed friends service, without Pro (no entitlement is needed): two made-up
    /// PCs are seen, adding is refused for want of Pro, and both are taken out again.
    #[test]
    #[ignore]
    fn deployed_service_without_pro() {
        let service = Http::new(&service_url());
        let (a, b) = (Identity::from_seed(&[7; 32]), Identity::from_seed(&[8; 32]));
        let f = |pairs: &[(&str, Value)]| Map::from_iter(pairs.iter().map(|(k, v)| (k.to_string(), v.clone())));
        for (id, name) in [(&a, "Test A"), (&b, "Test B")] {
            let v = service.call(id, "sync", f(&[("name", json!(name)), ("hosting", json!(false))])).unwrap();
            let y: Synced = serde_json::from_value(v).unwrap();
            assert_eq!((y.me.code.as_str(), y.me.pro), (id.code().as_str(), false));
        }
        let refused = service.call(&a, "add", f(&[("friend", json!(b.code()))])).unwrap_err();
        assert!(refused.is("pro-needed"), "{refused:?}");
        for id in [&a, &b] {
            assert_eq!(service.call(id, "forget", Map::new()).unwrap()["result"], "forgotten");
        }
    }

    /// Against a running copy of the friends service (`node tools/serve.mjs` in Raven Suite's
    /// friends-service, which prints the two variables):
    ///   PSP_CONNECT_FRIENDS_URL=http://127.0.0.1:8790 PSP_CONNECT_FRIENDS_ENTITLEMENT='{…}' cargo test -- --ignored service
    #[test]
    #[ignore]
    fn against_a_running_service() {
        let url = std::env::var(SERVICE_VAR).expect("PSP_CONNECT_FRIENDS_URL");
        let sealed: Value = serde_json::from_str(&std::env::var("PSP_CONNECT_FRIENDS_ENTITLEMENT").expect("an entitlement")).unwrap();
        let service = Http::new(&url);
        let (a, b) = (Identity::from_seed(&[1; 32]), Identity::from_seed(&[2; 32]));
        let f = |pairs: &[(&str, Value)]| Map::from_iter(pairs.iter().map(|(k, v)| (k.to_string(), v.clone())));
        let sync = |id: &Identity, name: &str, hosting: bool| -> Synced {
            let v = service.call(id, "sync", f(&[("name", json!(name)), ("game", json!("BlazBlue")), ("hosting", json!(hosting))])).unwrap();
            serde_json::from_value(v).unwrap()
        };
        let me_a = sync(&a, "Ana", true);
        assert_eq!(me_a.me.code, a.code());
        sync(&b, "Ben", false);

        let refused = service.call(&a, "add", f(&[("friend", json!(b.code()))])).unwrap_err();
        assert!(refused.is("pro-needed"), "{refused:?}");
        let v = service.call(&a, "add", f(&[("friend", json!(b.code())), ("entitlement", sealed.clone())])).unwrap();
        assert_eq!(v["result"], "asked");
        let y = sync(&b, "Ben", false);
        assert_eq!(y.requests, vec![Person { code: a.code(), name: "Ana".into() }]);
        assert_eq!(service.call(&b, "answer", f(&[("friend", json!(a.code())), ("accept", json!(true))])).unwrap()["result"], "friends");

        let y = sync(&a, "Ana", true);
        let ben = y.friend(&b.code()).unwrap();
        assert!(ben.online && !ben.hosting && ben.game.as_deref() == Some("BlazBlue"));
        let v = service.call(&b, "ask", f(&[("friend", json!(a.code()))])).unwrap();
        assert_eq!(v["result"], "asked");
        assert_eq!(sync(&a, "Ana", true).asks.len(), 1);
        service
            .call(&a, "invite", f(&[("friend", json!(b.code())), ("join", json!("PSPC-TEST")), ("game", json!("BlazBlue")), ("entitlement", sealed)]))
            .unwrap();
        let y = sync(&b, "Ben", false);
        assert_eq!((y.invites[0].join.as_str(), y.invites[0].name.as_str()), ("PSPC-TEST", "Ana"));
        assert!(sync(&a, "Ana", true).asks.is_empty(), "the invite answered the ask");
        service.call(&b, "dismiss", f(&[("invite", json!(y.invites[0].id))])).unwrap();
        assert!(sync(&b, "Ben", false).invites.is_empty());

        service.call(&b, "bye", Map::new()).unwrap();
        assert!(!sync(&a, "Ana", true).friend(&b.code()).unwrap().online);
        for id in [&a, &b] {
            assert_eq!(service.call(id, "forget", Map::new()).unwrap()["result"], "forgotten");
        }
    }
}
