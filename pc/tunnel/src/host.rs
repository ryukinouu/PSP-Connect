//! The host's side: accepts joiners on one UDP port, checks the room secret, and connects each of
//! their streams to the game server on this PC. It also tells finders about the room while the
//! app lists it, and keeps out the players the app removed.

use std::collections::{HashMap, HashSet};
use std::net::{IpAddr, SocketAddr, UdpSocket};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use anyhow::{bail, Context, Result};
use quinn::{Connection, Endpoint, EndpointConfig, Incoming};
use socket2::{Domain, Protocol, Socket, Type};
use tokio::net::TcpStream;
use tokio::runtime::Runtime;
use tokio::time::timeout;

use crate::tls::{self, Identity};
use crate::wire;

pub struct HostConfig {
    /// UDP addresses to listen on, such as 0.0.0.0:27320 and [::]:27320. Port 0: any free port
    /// (the first address's port is then used for the others too).
    pub listen: Vec<SocketAddr>,
    pub identity: Identity,
    pub secret: [u8; 10],
    /// Shown to joiners.
    pub name: String,
    /// The ports joiners' PSPs may ask for, and where each goes (the game server).
    pub targets: Vec<(u16, SocketAddr)>,
    pub max_peers: usize,
    /// What the app decides about the room while it is hosted.
    pub controls: Arc<RoomControls>,
}

/// What the app decides about the room: whether finders are told about it (and what), whether it
/// takes new players, and who was removed. The app keeps it across hosts, so a removed player
/// stays out when hosting starts again.
#[derive(Debug, Default)]
pub struct RoomControls {
    name: Mutex<Option<String>>,
    listing: Mutex<Option<Vec<u8>>>,
    locked: AtomicBool,
    removed: Mutex<HashSet<IpAddr>>,
    to_remove: Mutex<Vec<String>>,
}

impl RoomControls {
    /// The name joiners are shown, in place of the one the host started with (None: that one).
    pub fn set_name(&self, name: Option<String>) {
        *self.name.lock().unwrap() = name;
    }

    pub fn name(&self) -> Option<String> {
        self.name.lock().unwrap().clone()
    }

    /// Listed (finders are told `listing`), or not (None).
    pub fn set_listing(&self, listing: Option<Vec<u8>>) {
        *self.listing.lock().unwrap() = listing;
    }

    pub fn listing(&self) -> Option<Vec<u8>> {
        self.listing.lock().unwrap().clone()
    }

    /// A locked room takes no new players, and finders are not told about it.
    pub fn set_locked(&self, locked: bool) {
        self.locked.store(locked, Ordering::Relaxed);
    }

    pub fn locked(&self) -> bool {
        self.locked.load(Ordering::Relaxed)
    }

    /// Removes the players of this name from the room; their addresses may not join again.
    pub fn remove(&self, name: &str) {
        self.to_remove.lock().unwrap().push(name.to_string());
    }

    fn is_removed(&self, ip: IpAddr) -> bool {
        self.removed.lock().unwrap().contains(&ip)
    }
}

/// A joined PC.
#[derive(Debug, Clone)]
pub struct Peer {
    pub name: String,
    pub addr: SocketAddr,
    pub rtt: Duration,
    pub since: Instant,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HostEvent {
    Joined(String),
    Left(String),
    /// Someone tried to join with an old or wrong code.
    Refused(SocketAddr),
}

struct Shared {
    controls: Arc<RoomControls>,
    secret: [u8; 10],
    name: String,
    targets: HashMap<u16, SocketAddr>,
    max_peers: usize,
    next_id: AtomicU64,
    peers: Mutex<HashMap<u64, (Peer, Connection)>>,
    events: Mutex<Vec<HostEvent>>,
}

impl Shared {
    fn event(&self, e: HostEvent) {
        self.events.lock().unwrap().push(e);
    }
}

pub struct Host {
    rt: Option<Runtime>,
    endpoints: Vec<Endpoint>,
    shared: Arc<Shared>,
    port: u16,
}

fn bind_udp(addr: SocketAddr) -> std::io::Result<UdpSocket> {
    let domain = if addr.is_ipv6() { Domain::IPV6 } else { Domain::IPV4 };
    let s = Socket::new(domain, Type::DGRAM, Some(Protocol::UDP))?;
    if addr.is_ipv6() {
        // Its own socket for IPv6, so IPv4 can have the same port.
        s.set_only_v6(true)?;
    }
    s.bind(&addr.into())?;
    Ok(s.into())
}

pub(crate) fn runtime() -> Result<Runtime> {
    Ok(tokio::runtime::Builder::new_multi_thread().worker_threads(2).enable_all().build()?)
}

impl Host {
    pub fn start(cfg: HostConfig) -> Result<Host> {
        let rt = runtime()?;
        let server = tls::server_config(&cfg.identity)?;
        let mut endpoints = Vec::new();
        let mut port = 0;
        let mut errors = Vec::new();
        {
            let _ctx = rt.enter();
            for mut addr in cfg.listen.iter().copied() {
                if addr.port() == 0 && port != 0 {
                    addr.set_port(port);
                }
                match bind_udp(addr) {
                    Ok(sock) => {
                        let actual = sock.local_addr()?.port();
                        let ep = Endpoint::new(EndpointConfig::default(), Some(server.clone()), sock, Arc::new(quinn::TokioRuntime))?;
                        port = actual;
                        endpoints.push(ep);
                    }
                    Err(e) => errors.push(format!("{addr}: {e}")),
                }
            }
        }
        if endpoints.is_empty() {
            bail!("could not listen for joiners ({})", errors.join("; "));
        }
        let shared = Arc::new(Shared {
            controls: cfg.controls,
            secret: cfg.secret,
            name: cfg.name,
            targets: cfg.targets.into_iter().collect(),
            max_peers: cfg.max_peers,
            next_id: AtomicU64::new(1),
            peers: Mutex::new(HashMap::new()),
            events: Mutex::new(Vec::new()),
        });
        for ep in &endpoints {
            let (ep, shared) = (ep.clone(), shared.clone());
            rt.spawn(async move {
                while let Some(incoming) = ep.accept().await {
                    tokio::spawn(serve_peer(incoming, shared.clone()));
                }
            });
        }
        rt.spawn(removing(Arc::downgrade(&shared)));
        Ok(Host { rt: Some(rt), endpoints, shared, port })
    }

    /// The UDP port joiners connect to.
    pub fn port(&self) -> u16 {
        self.port
    }

    pub fn peers(&self) -> Vec<Peer> {
        let peers = self.shared.peers.lock().unwrap();
        let mut list: Vec<Peer> = peers
            .values()
            .map(|(p, c)| Peer { rtt: c.rtt(), ..p.clone() })
            .collect();
        list.sort_by_key(|p| p.since);
        list
    }

    pub fn take_events(&self) -> Vec<HostEvent> {
        std::mem::take(&mut self.shared.events.lock().unwrap())
    }

    /// Tells the joiners the host is leaving, then stops.
    pub fn stop(mut self) {
        self.shutdown();
    }

    fn shutdown(&mut self) {
        let Some(rt) = self.rt.take() else { return };
        for ep in &self.endpoints {
            ep.close(wire::CLOSE_NORMAL.into(), b"the host stopped hosting");
        }
        let endpoints = std::mem::take(&mut self.endpoints);
        rt.block_on(async {
            for ep in endpoints {
                let _ = timeout(Duration::from_millis(500), ep.wait_idle()).await;
            }
        });
        rt.shutdown_timeout(Duration::from_millis(200));
    }
}

impl Drop for Host {
    fn drop(&mut self) {
        self.shutdown();
    }
}

/// Takes the players the app removes out of the room, while the host runs.
async fn removing(shared: std::sync::Weak<Shared>) {
    loop {
        tokio::time::sleep(Duration::from_millis(200)).await;
        let Some(shared) = shared.upgrade() else { return };
        let names = std::mem::take(&mut *shared.controls.to_remove.lock().unwrap());
        if names.is_empty() {
            continue;
        }
        let peers = shared.peers.lock().unwrap();
        for (peer, conn) in peers.values().filter(|(p, _)| names.contains(&p.name)) {
            shared.controls.removed.lock().unwrap().insert(peer.addr.ip());
            conn.close(wire::CLOSE_REMOVED.into(), b"the host removed you from the room");
        }
    }
}

/// Tells a finder about the room, if it is listed and takes players.
async fn tell_finder(conn: Connection, mut send: quinn::SendStream, shared: Arc<Shared>) {
    let players = shared.peers.lock().unwrap().len();
    let room = shared.controls.listing().filter(|_| !shared.controls.locked() && players < shared.max_peers).map(|listing| wire::Room {
        players: (players + 1).min(255) as u8,
        max: (shared.max_peers + 1).min(255) as u8,
        listing,
    });
    let _ = wire::write_room(&mut send, room.as_ref()).await;
    let _ = send.finish();
    // The finder closes once it has read the answer.
    let _ = timeout(Duration::from_secs(3), conn.closed()).await;
    conn.close(wire::CLOSE_NORMAL.into(), b"told");
}

async fn serve_peer(incoming: Incoming, shared: Arc<Shared>) {
    let addr = incoming.remote_address();
    let Ok(conn) = incoming.await else { return };
    let ask = timeout(Duration::from_secs(5), async {
        let (send, mut recv) = conn.accept_bi().await.map_err(std::io::Error::other)?;
        let ask = wire::read_ask(&mut recv).await?;
        std::io::Result::Ok((send, recv, ask))
    })
    .await;
    let (mut send, _recv, hello) = match ask {
        Ok(Ok((send, recv, wire::Ask::Join(hello)))) => (send, recv, hello),
        Ok(Ok((send, _, wire::Ask::Info(_)))) => return tell_finder(conn, send, shared).await,
        _ => {
            conn.close(wire::CLOSE_REFUSED.into(), b"no hello");
            return;
        }
    };
    let status = if hello.version != wire::VERSION {
        wire::WRONG_VERSION
    } else if hello.secret != shared.secret {
        wire::WRONG_SECRET
    } else if shared.controls.is_removed(addr.ip()) {
        wire::REMOVED
    } else if shared.controls.locked() || shared.peers.lock().unwrap().len() >= shared.max_peers {
        wire::FULL
    } else {
        wire::OK
    };
    let name = shared.controls.name().unwrap_or_else(|| shared.name.clone());
    let _ = wire::write_reply(&mut send, status, &name).await;
    if status != wire::OK {
        if status == wire::WRONG_SECRET {
            shared.event(HostEvent::Refused(addr));
        }
        let _ = send.finish();
        tokio::time::sleep(Duration::from_millis(300)).await;
        conn.close(wire::CLOSE_REFUSED.into(), b"refused");
        return;
    }
    let id = shared.next_id.fetch_add(1, Ordering::Relaxed);
    let name = if hello.name.trim().is_empty() { addr.ip().to_string() } else { hello.name.clone() };
    shared.peers.lock().unwrap().insert(
        id,
        (Peer { name: name.clone(), addr, rtt: conn.rtt(), since: Instant::now() }, conn.clone()),
    );
    shared.event(HostEvent::Joined(name.clone()));
    while let Ok((send, recv)) = conn.accept_bi().await {
        tokio::spawn(serve_stream(send, recv, shared.clone()));
    }
    shared.peers.lock().unwrap().remove(&id);
    shared.event(HostEvent::Left(name));
}

async fn serve_stream(mut send: quinn::SendStream, mut recv: quinn::RecvStream, shared: Arc<Shared>) {
    let refuse = |send: &mut quinn::SendStream, recv: &mut quinn::RecvStream| {
        let _ = send.reset(1u32.into());
        let _ = recv.stop(1u32.into());
    };
    let Ok(Ok(port)) = timeout(Duration::from_secs(5), wire::read_open(&mut recv)).await else {
        refuse(&mut send, &mut recv);
        return;
    };
    let Some(target) = shared.targets.get(&port).copied() else {
        refuse(&mut send, &mut recv);
        return;
    };
    match timeout(Duration::from_secs(5), TcpStream::connect(target)).await {
        Ok(Ok(tcp)) => {
            let _ = wire::pipe(tcp, send, recv).await;
        }
        _ => refuse(&mut send, &mut recv),
    }
}

/// A random room secret.
pub fn new_secret() -> Result<[u8; 10]> {
    use ring::rand::SecureRandom;
    let mut s = [0u8; 10];
    ring::rand::SystemRandom::new().fill(&mut s).ok().context("no random numbers")?;
    Ok(s)
}
