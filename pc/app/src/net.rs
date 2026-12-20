//! Where the PSP's games go, by mode: the game server on this PC (for this PC's players only, or
//! hosting friends who join over the internet with a code), a friend's game (joined with their
//! code), or another aemu server. [`Net`] starts and stops what the mode needs.

use std::net::{Ipv4Addr, Ipv6Addr, SocketAddr};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use pspconnect_tunnel::code::JoinCode;
use pspconnect_tunnel::host::{new_secret, Host, HostConfig, HostEvent};
use pspconnect_tunnel::join::{Join, JoinConfig, JoinState};
use pspconnect_tunnel::tls::Identity;

use crate::reach::{self, Router};
use crate::server::{data_dir, Bundled, Target, LOBBY_PORT, RELAY_PORT, STATUS_PORT};

/// The UDP port the host listens on for friends.
pub const HOST_PORT: u16 = 27320;
/// Friends' PCs one host takes at most.
pub const MAX_JOINERS: usize = 15;
const RENEW: Duration = Duration::from_secs(30 * 60);

#[derive(Debug, Clone, PartialEq)]
pub enum Mode {
    /// The game server on this PC, for this PC's players (the PSP, PPSSPP).
    Local,
    /// The game server on this PC, and friends join over the internet with the join code.
    /// `upnp`: the user allowed asking the router to open the port.
    Host { upnp: bool },
    /// A friend's game, from the join code they sent.
    Join(String),
    /// Another aemu server (host name or address).
    Remote(String),
}

impl Mode {
    /// For the settings file.
    pub fn to_json(&self) -> serde_json::Value {
        match self {
            Mode::Local => serde_json::json!({ "mode": "local" }),
            Mode::Host { upnp } => serde_json::json!({ "mode": "host", "upnp": upnp }),
            Mode::Join(code) => serde_json::json!({ "mode": "join", "code": code }),
            Mode::Remote(h) => serde_json::json!({ "mode": "remote", "server": h }),
        }
    }

    pub fn from_json(v: &serde_json::Value) -> Option<Mode> {
        Some(match v["mode"].as_str()? {
            "local" => Mode::Local,
            "host" => Mode::Host { upnp: v["upnp"].as_bool().unwrap_or(false) },
            "join" => Mode::Join(v["code"].as_str()?.to_string()),
            "remote" => Mode::Remote(v["server"].as_str()?.to_string()),
            _ => return None,
        })
    }
}

/// While hosting: the code and how friends reach this PC.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Hosting {
    /// The join code, once this PC's addresses are known.
    pub code: Option<String>,
    /// Friends' PCs in the game: name and ping (ms).
    pub friends: Vec<(String, u32)>,
    /// How friends reach this PC, one short line each.
    pub reach: Vec<String>,
    /// Why friends may not be able to reach this PC.
    pub warning: Option<String>,
}

/// While joined to a friend's game.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Joined {
    /// The host's PC name, once connected.
    pub host: Option<String>,
    /// Ping to the host (ms), while connected.
    pub ping: Option<u32>,
    /// Why it is not connected (it keeps trying).
    pub trouble: Option<String>,
    /// Trying to connect (false: stopped, after a problem).
    pub connecting: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub enum NetStatus {
    Local,
    Hosting(Hosting),
    Joining(Joined),
    Remote(String),
}

/// Something wrong that needs the user: shown until [`Net::retry`] (or a new mode).
#[derive(Debug, Clone, PartialEq)]
pub struct Problem {
    pub title: String,
    pub detail: String,
    /// The join code was refused or does not work: a new one is needed.
    pub needs_new_code: bool,
}

impl Problem {
    fn new(title: &str, detail: impl Into<String>) -> Problem {
        Problem { title: title.into(), detail: detail.into(), needs_new_code: false }
    }
}

/// What the background check of this PC's addresses found.
struct ReachResult {
    v6: Option<Ipv6Addr>,
    lan: Option<Ipv4Addr>,
    external: Option<Ipv4Addr>,
    /// The router opened the port (when allowed), or why not.
    router: Option<Result<Router, String>>,
    /// A router answered UPnP.
    router_found: bool,
    /// What the router said, for the log.
    router_log: String,
}

/// What goes in the join code, and what to tell the host about reaching them.
#[derive(Debug, PartialEq)]
struct ReachPlan {
    /// The IPv4 address for the code.
    v4: Option<Ipv4Addr>,
    /// How friends reach this PC, one short line each.
    lines: Vec<String>,
    warnings: Vec<String>,
}

/// `upnp`: None if the user did not allow asking the router, else whether it opened the port.
fn plan_reach(
    external: Option<Ipv4Addr>,
    lan: Option<Ipv4Addr>,
    v6: Option<Ipv6Addr>,
    router_found: bool,
    upnp: Option<Result<(), &str>>,
    v6_opened: bool,
) -> ReachPlan {
    let mut lines = Vec::new();
    let mut warnings = Vec::new();
    let lan_text = lan.map(|ip| ip.to_string()).unwrap_or_else(|| "this PC".into());
    let v4 = match external {
        Some(ip) if reach::is_shared_v4(ip) => {
            warnings.push(format!(
                "Your router's internet address ({ip}) is shared with other customers by your internet \
                 provider (CGNAT), so friends cannot reach you over IPv4."
            ));
            None
        }
        Some(ip) => {
            lines.push(if upnp == Some(Ok(())) {
                format!("IPv4 {ip}, port {HOST_PORT} opened on the router")
            } else {
                format!("IPv4 {ip}")
            });
            Some(ip)
        }
        None => None,
    };
    if v4.is_some() {
        match upnp {
            Some(Err(e)) => warnings.push(format!(
                "The router did not open the port ({e}). Turn UPnP on in the router, or forward UDP port \
                 {HOST_PORT} to {lan_text} yourself, or let your friend host."
            )),
            None => warnings.push(format!(
                "You chose not to have the router open the port: forward UDP port {HOST_PORT} to {lan_text} \
                 yourself, or let your friend host."
            )),
            Some(Ok(())) => {}
        }
    }
    if let Some(ip) = v6 {
        lines.push(if v6_opened { format!("IPv6 {ip}, let through by the router") } else { format!("IPv6 {ip}") });
    }
    let mut code_v4 = v4;
    if v4.is_none() && v6.is_none() {
        // Nothing public: the home address at least works for a friend on the same network.
        code_v4 = lan;
        warnings.push(if external.is_some() {
            "This code only works on your home network: let your friend host.".to_string()
        } else if router_found {
            "Your router did not say its internet address, and this PC has no IPv6, so this code only \
             works on your home network. Let your friend host."
                .to_string()
        } else {
            "Your router did not answer PSP-Connect (UPnP may be off on it), and this PC has no IPv6, so \
             PSP-Connect cannot tell friends where to find you: this code only works on your home network. \
             Turn UPnP on in the router, or let your friend host."
                .to_string()
        });
    } else if v4.is_none() {
        warnings.push("Friends reach you over IPv6 only: they need IPv6 too.".into());
    }
    ReachPlan { v4: code_v4, lines, warnings }
}

pub struct Net {
    mode: Mode,
    name: String,
    server: Option<Bundled>,
    host: Option<Host>,
    host_key: Option<([u8; 16], [u8; 10])>,
    join: Option<Join>,
    reach_check: Option<Arc<Mutex<Option<ReachResult>>>>,
    router: Option<Router>,
    renewed: Instant,
    hosting: Hosting,
    problem: Option<Problem>,
    /// The joined game was connected at the last look.
    join_connected: bool,
    /// The players list starts again: Some(true) from an empty new server, Some(false) from
    /// whatever the next look finds.
    restarted: Option<bool>,
    log: Vec<String>,
    toasts: Vec<String>,
}

fn settings_path() -> PathBuf {
    data_dir().join("settings.json")
}

/// The mode chosen last time.
pub fn load_mode() -> Option<Mode> {
    let text = std::fs::read_to_string(settings_path()).ok()?;
    let v: serde_json::Value = serde_json::from_str(&text).ok()?;
    Mode::from_json(&v)
}

pub fn save_mode(mode: &Mode) -> std::io::Result<()> {
    std::fs::create_dir_all(data_dir())?;
    std::fs::write(settings_path(), serde_json::to_string_pretty(&mode.to_json())? + "
")
}

/// The name friends see for this PC.
pub fn pc_name() -> String {
    std::env::var("USERNAME")
        .or_else(|_| std::env::var("USER"))
        .or_else(|_| std::env::var("COMPUTERNAME"))
        .ok()
        .filter(|n| !n.trim().is_empty())
        .unwrap_or_else(|| "PSP-Connect".into())
}

/// The host's key (kept, so a join code stays good across restarts) and room secret.
fn host_identity(fresh_secret: bool) -> anyhow::Result<(Identity, [u8; 10])> {
    let dir = data_dir();
    let (identity, _) = pspconnect_tunnel::tls::load_or_generate(&dir.join("host.key"))?;
    let secret_path = dir.join("host.secret");
    let secret = match std::fs::read(&secret_path) {
        Ok(b) if b.len() == 10 && !fresh_secret => b.try_into().unwrap(),
        _ => {
            let s = new_secret()?;
            std::fs::write(&secret_path, s)?;
            s
        }
    };
    Ok((identity, secret))
}

impl Net {
    pub fn new(mode: Mode) -> Net {
        Net {
            mode,
            name: pc_name(),
            server: None,
            host: None,
            host_key: None,
            join: None,
            reach_check: None,
            router: None,
            renewed: Instant::now(),
            hosting: Hosting::default(),
            problem: None,
            join_connected: false,
            restarted: None,
            log: Vec::new(),
            toasts: Vec::new(),
        }
    }

    pub fn mode(&self) -> &Mode {
        &self.mode
    }

    /// The name other PCs are shown: the one chosen for friends while friends are on, else this
    /// PC's.
    fn shown_name(&self) -> String {
        crate::rooms::controls().name().unwrap_or_else(|| self.name.clone())
    }

    /// Switches mode, stopping what the new one does not use.
    pub fn set_mode(&mut self, mode: Mode) {
        if mode == self.mode {
            return;
        }
        let keep_server = matches!(mode, Mode::Local | Mode::Host { .. });
        let keep_host = matches!((&self.mode, &mode), (Mode::Host { upnp: a }, Mode::Host { upnp: b }) if a == b);
        if !keep_host {
            self.stop_hosting();
        }
        self.join = None;
        self.join_connected = false;
        if !keep_server {
            self.server = None;
            self.restarted = Some(false);
        }
        self.problem = None;
        self.mode = mode;
    }

    /// See [`Net::restarted`].
    pub fn take_restart(&mut self) -> Option<bool> {
        self.restarted.take()
    }

    /// Tries again after a problem.
    pub fn retry(&mut self) {
        self.problem = None;
    }

    /// A new room secret: the old code stops working (friends who joined with it are dropped).
    pub fn new_code(&mut self) {
        if matches!(self.mode, Mode::Host { .. }) {
            self.stop_hosting();
            match host_identity(true) {
                Ok(_) => self.log.push("New join code made; the old one no longer works.".into()),
                Err(e) => self.problem = Some(Problem::new("Could not make a new join code", format!("{e:#}"))),
            }
        }
    }

    fn stop_hosting(&mut self) {
        if let Some(r) = self.router.take() {
            r.close();
        }
        self.host = None;
        self.host_key = None;
        self.reach_check = None;
        self.hosting = Hosting::default();
    }

    pub fn problem(&self) -> Option<&Problem> {
        self.problem.as_ref()
    }

    /// Lines for the log, and short messages for the window, since the last call.
    pub fn take_news(&mut self) -> (Vec<String>, Vec<String>) {
        (std::mem::take(&mut self.log), std::mem::take(&mut self.toasts))
    }

    /// Starts or checks what the mode needs. False while there is a problem.
    pub fn ensure(&mut self) -> bool {
        if self.problem.is_some() {
            return false;
        }
        let ok = match self.mode.clone() {
            Mode::Local => self.ensure_server(),
            Mode::Host { upnp } => self.ensure_server() && self.ensure_host(upnp),
            Mode::Join(code) => self.ensure_join(&code),
            Mode::Remote(_) => true,
        };
        ok && self.problem.is_none()
    }

    fn ensure_server(&mut self) -> bool {
        if let Some(server) = self.server.as_mut() {
            match server.exited() {
                None => return true,
                Some(e) => {
                    self.log.push(e.clone());
                    self.server = None;
                    self.problem = Some(Problem::new("The game server is not running", e));
                    return false;
                }
            }
        }
        match Bundled::start() {
            Ok(b) => {
                self.log.push(format!("Game server running on this PC; its log: {}", b.log_path().display()));
                self.server = Some(b);
                // A new server has no one on it: everyone it lists later has joined.
                self.restarted = Some(true);
                true
            }
            Err(e) => {
                let e = format!("{e:#}");
                self.log.push(format!("The game server did not start: {e}"));
                self.problem = Some(Problem::new("The game server is not running", e));
                false
            }
        }
    }

    fn ensure_host(&mut self, upnp: bool) -> bool {
        if self.host.is_none() {
            let started = host_identity(false).and_then(|(identity, secret)| {
                let fingerprint = identity.fingerprint();
                let local = |p: u16| (p, SocketAddr::from((Ipv4Addr::LOCALHOST, p)));
                let host = Host::start(HostConfig {
                    listen: vec![
                        SocketAddr::from((Ipv4Addr::UNSPECIFIED, HOST_PORT)),
                        SocketAddr::from((Ipv6Addr::UNSPECIFIED, HOST_PORT)),
                    ],
                    identity,
                    secret,
                    name: self.shown_name(),
                    targets: vec![local(LOBBY_PORT), local(RELAY_PORT), local(STATUS_PORT)],
                    max_peers: MAX_JOINERS,
                    controls: crate::rooms::controls(),
                })?;
                Ok((host, fingerprint, secret))
            });
            match started {
                Ok((host, fingerprint, secret)) => {
                    self.log.push(format!("Hosting on UDP port {}.", host.port()));
                    self.host = Some(host);
                    self.host_key = Some((fingerprint, secret));
                    self.start_reach_check(upnp);
                }
                Err(e) => {
                    self.problem = Some(Problem::new(
                        "Could not host",
                        format!("{e:#}. Is another program using UDP port {HOST_PORT}?"),
                    ));
                    return false;
                }
            }
        }
        self.finish_reach_check();
        if let Some(r) = &self.router {
            if self.renewed.elapsed() >= RENEW {
                self.renewed = Instant::now();
                if let Err(e) = r.renew() {
                    self.log.push(format!("Renewing the router's port failed: {e:#}"));
                }
            }
        }
        if let Some(host) = &self.host {
            for e in host.take_events() {
                match e {
                    HostEvent::Joined(n) => {
                        self.log.push(format!("{n} joined your game."));
                        self.toasts.push(format!("{n} joined your game"));
                    }
                    HostEvent::Left(n) => {
                        self.log.push(format!("{n} left your game."));
                        self.toasts.push(format!("{n} left your game"));
                    }
                    HostEvent::Refused(addr) => {
                        self.log.push(format!("Refused {addr}: an old or wrong join code."));
                        self.toasts.push("Someone tried an old join code".into());
                    }
                }
            }
            self.hosting.friends =
                host.peers().into_iter().map(|p| (p.name, p.rtt.as_millis().min(9999) as u32)).collect();
        }
        true
    }

    /// Looks up this PC's addresses and asks the router for the port, in the background (the
    /// router can take a few seconds to answer).
    fn start_reach_check(&mut self, upnp: bool) {
        let slot = Arc::new(Mutex::new(None));
        self.reach_check = Some(slot.clone());
        std::thread::spawn(move || {
            let v6 = reach::global_ipv6();
            let lan = reach::lan_ipv4();
            let (external, router, router_found, router_log) = match reach::find_router() {
                Ok(gw) => {
                    let external = reach::external_ipv4(&gw);
                    let log = format!(
                        "UPnP: {}, internet address {}",
                        gw.describe(),
                        external.map(|ip| ip.to_string()).unwrap_or_else(|| "not given".into())
                    );
                    let router = upnp.then(|| Router::open(gw, HOST_PORT, v6).map_err(|e| format!("{e:#}")));
                    (external, router, true, log)
                }
                Err(e) => (None, upnp.then(|| Err(format!("{e:#}"))), false, format!("UPnP: {e:#}")),
            };
            *slot.lock().unwrap() = Some(ReachResult { v6, lan, external, router, router_found, router_log });
        });
    }

    fn finish_reach_check(&mut self) {
        let Some(slot) = &self.reach_check else { return };
        let Some(r) = slot.lock().unwrap().take() else { return };
        self.reach_check = None;
        let Some((fingerprint, secret)) = self.host_key else { return };
        let upnp = r.router.as_ref().map(|o| o.as_ref().map(|_| ()).map_err(String::as_str));
        let v6_opened = matches!(&r.router, Some(Ok(router)) if router.ipv6_opened());
        self.log.push(r.router_log.clone());
        let plan = plan_reach(r.external, r.lan, r.v6, r.router_found, upnp, v6_opened);
        if let Some(Ok(router)) = r.router {
            self.router = Some(router);
            self.renewed = Instant::now();
        }
        if plan.v4.is_none() && r.v6.is_none() {
            self.problem = Some(Problem::new("Could not host", "this PC has no network address"));
            return;
        }
        let code = JoinCode { v4: plan.v4, v6: r.v6, port: HOST_PORT, fingerprint, secret };
        let text = code.to_text();
        self.log.push(format!("Join code: {text}"));
        for l in &plan.lines {
            self.log.push(format!("  {l}"));
        }
        for w in &plan.warnings {
            self.log.push(format!("  {w}"));
        }
        self.hosting.code = Some(text);
        self.hosting.reach = plan.lines;
        self.hosting.warning = (!plan.warnings.is_empty()).then(|| plan.warnings.join(" "));
    }

    fn ensure_join(&mut self, text: &str) -> bool {
        if self.join.is_none() {
            let code = match JoinCode::parse(text) {
                Ok(c) => c,
                Err(e) => {
                    self.problem = Some(Problem { needs_new_code: true, ..Problem::new("This join code does not work", format!("{e:#}")) });
                    return false;
                }
            };
            let local = |p: u16| (p, SocketAddr::from((Ipv4Addr::LOCALHOST, p)));
            match Join::start(JoinConfig {
                code,
                name: self.shown_name(),
                // The usual ports when free, so PPSSPP on this PC can join too.
                forwards: vec![local(LOBBY_PORT), local(RELAY_PORT), (STATUS_PORT, SocketAddr::from((Ipv4Addr::LOCALHOST, 0)))],
            }) {
                Ok(j) => {
                    self.log.push(format!(
                        "Joining; the host's lobby is at {} on this PC.",
                        j.local_addr(LOBBY_PORT).map(|a| a.to_string()).unwrap_or_default()
                    ));
                    self.join = Some(j);
                }
                Err(e) => {
                    self.problem = Some(Problem::new("Could not join", format!("{e:#}")));
                    return false;
                }
            }
        }
        match self.join.as_ref().map(Join::state) {
            Some(JoinState::Refused(why)) => {
                self.log.push(why.clone());
                self.join = None;
                self.join_connected = false;
                self.problem = Some(Problem { needs_new_code: true, ..Problem::new("Could not join", why) });
                return false;
            }
            Some(JoinState::Connected { host, addr, .. }) if !self.join_connected => {
                self.join_connected = true;
                self.restarted = Some(false);
                self.log.push(format!("Joined {host}'s game ({addr})."));
                self.toasts.push(format!("Joined {host}'s game"));
            }
            Some(JoinState::Retrying(why)) if self.join_connected => {
                self.join_connected = false;
                self.restarted = Some(false);
                self.log.push(format!("Lost the host: {why}. Trying again."));
                self.toasts.push("Lost the host; trying again".into());
            }
            _ => {}
        }
        true
    }

    /// Where the PSP's lobby and relay connections go now.
    pub fn target(&self) -> Option<Target> {
        match &self.mode {
            Mode::Local | Mode::Host { .. } => self.server.as_ref().map(|_| Target::Local),
            Mode::Remote(h) => Some(Target::Remote(h.clone())),
            Mode::Join(_) => {
                let j = self.join.as_ref()?;
                Some(Target::Tunnel { lobby: j.local_addr(LOBBY_PORT)?, relay: j.local_addr(RELAY_PORT)? })
            }
        }
    }

    /// The game server's status page (on this PC, or the host's through the tunnel).
    pub fn status_addr(&self) -> Option<SocketAddr> {
        match &self.mode {
            Mode::Local | Mode::Host { .. } => self.server.as_ref().map(|_| SocketAddr::from((Ipv4Addr::LOCALHOST, STATUS_PORT))),
            Mode::Join(_) => {
                let j = self.join.as_ref()?;
                matches!(j.state(), JoinState::Connected { .. }).then(|| j.local_addr(STATUS_PORT)).flatten()
            }
            Mode::Remote(_) => None,
        }
    }

    pub fn server_log(&self) -> Option<PathBuf> {
        self.server.as_ref().map(|s| s.log_path().clone())
    }

    pub fn status(&self) -> NetStatus {
        match &self.mode {
            Mode::Local => NetStatus::Local,
            Mode::Remote(h) => NetStatus::Remote(h.clone()),
            Mode::Host { .. } => NetStatus::Hosting(self.hosting.clone()),
            Mode::Join(_) => NetStatus::Joining(match self.join.as_ref().map(Join::state) {
                Some(JoinState::Connected { host, rtt, .. }) => Joined {
                    host: Some(host),
                    ping: Some(rtt.as_millis().min(9999) as u32),
                    trouble: None,
                    connecting: false,
                },
                Some(JoinState::Retrying(why)) => Joined { trouble: Some(why), connecting: true, ..Joined::default() },
                Some(JoinState::Refused(_)) | None => Joined::default(),
                Some(JoinState::Connecting) => Joined { connecting: true, ..Joined::default() },
            }),
        }
    }

    pub fn describe(&self) -> String {
        match &self.mode {
            Mode::Local => "this PC (127.0.0.1)".into(),
            Mode::Host { .. } => "this PC, hosting friends".into(),
            Mode::Join(_) => "the host's PC (joined with a code)".into(),
            Mode::Remote(h) => h.clone(),
        }
    }
}

impl Drop for Net {
    fn drop(&mut self) {
        self.stop_hosting();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn modes_round_trip_through_the_settings_file() {
        for m in [Mode::Local, Mode::Host { upnp: true }, Mode::Join("PSPC-ABC".into()), Mode::Remote("example.org".into())] {
            assert_eq!(Mode::from_json(&m.to_json()), Some(m));
        }
        assert_eq!(Mode::from_json(&serde_json::json!({"mode": "nope"})), None);
    }

    #[test]
    fn says_how_friends_reach_the_host() {
        let lan: Ipv4Addr = "192.168.1.20".parse().unwrap();
        let public: Ipv4Addr = "203.0.113.7".parse().unwrap();
        let v6: Ipv6Addr = "2001:db8::7".parse().unwrap();

        // The router opened the port.
        let p = plan_reach(Some(public), Some(lan), None, true, Some(Ok(())), false);
        assert_eq!(p.v4, Some(public));
        assert_eq!(p.lines, vec!["IPv4 203.0.113.7, port 27320 opened on the router".to_string()]);
        assert!(p.warnings.is_empty());

        // Not allowed to ask: the port must be forwarded by hand.
        let p = plan_reach(Some(public), Some(lan), None, true, None, false);
        assert_eq!(p.v4, Some(public));
        assert!(p.warnings[0].contains("forward UDP port 27320 to 192.168.1.20"));

        // No router answered, no IPv6: only the home network.
        let p = plan_reach(None, Some(lan), None, false, None, false);
        assert_eq!(p.v4, Some(lan));
        assert!(p.warnings[0].starts_with("Your router did not answer"));

        // CGNAT, but IPv6.
        let p = plan_reach(Some("100.72.1.2".parse().unwrap()), Some(lan), Some(v6), true, Some(Ok(())), true);
        assert_eq!(p.v4, None);
        assert_eq!(p.lines, vec!["IPv6 2001:db8::7, let through by the router".to_string()]);
        assert!(p.warnings[0].contains("CGNAT"));
        assert!(p.warnings[1].contains("IPv6 only"));
    }
}
