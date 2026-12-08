//! The host's side: accepts joiners on one UDP port, checks the room secret, and connects each of
//! their streams to the game server on this PC.

use std::collections::HashMap;
use std::net::{SocketAddr, UdpSocket};
use std::sync::atomic::{AtomicU64, Ordering};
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

async fn serve_peer(incoming: Incoming, shared: Arc<Shared>) {
    let addr = incoming.remote_address();
    let Ok(conn) = incoming.await else { return };
    let hello = timeout(Duration::from_secs(5), async {
        let (send, mut recv) = conn.accept_bi().await.map_err(std::io::Error::other)?;
        let hello = wire::read_hello(&mut recv).await?;
        std::io::Result::Ok((send, recv, hello))
    })
    .await;
    let Ok(Ok((mut send, _recv, hello))) = hello else {
        conn.close(wire::CLOSE_REFUSED.into(), b"no hello");
        return;
    };
    let status = if hello.version != wire::VERSION {
        wire::WRONG_VERSION
    } else if hello.secret != shared.secret {
        wire::WRONG_SECRET
    } else if shared.peers.lock().unwrap().len() >= shared.max_peers {
        wire::FULL
    } else {
        wire::OK
    };
    let _ = wire::write_reply(&mut send, status, &shared.name).await;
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
