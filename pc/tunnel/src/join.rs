//! The joiner's side: connects to the host in the join code (and reconnects if the connection
//! drops), and listens on local TCP ports. Each connection to one of them, from the PSP's relay
//! or from PPSSPP on this PC, becomes a stream to the host's game server.

use std::net::SocketAddr;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use anyhow::{bail, Result};
use quinn::{Connection, Endpoint};
use tokio::net::{TcpListener, TcpStream};
use tokio::runtime::Runtime;
use tokio::task::JoinSet;
use tokio::time::timeout;

use crate::code::JoinCode;
use crate::host::runtime;
use crate::tls;
use crate::wire;

pub struct JoinConfig {
    pub code: JoinCode,
    /// Shown to the host.
    pub name: String,
    /// The ports a PSP asks for, and the local address to listen on for each. If the address is
    /// taken, any free port on the same address is used instead (see [`Join::local_addr`]).
    pub forwards: Vec<(u16, SocketAddr)>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum JoinState {
    Connecting,
    Connected { host: String, addr: SocketAddr, rtt: Duration },
    /// Lost or not reached; trying again.
    Retrying(String),
    /// The host refused this code (it has a new one): not tried again.
    Refused(String),
}

struct Live {
    conn: Connection,
    host: String,
    endpoint: Endpoint,
    _control: (quinn::SendStream, quinn::RecvStream),
}

struct Shared {
    state: Mutex<JoinState>,
    live: Mutex<Option<Arc<Live>>>,
    stopping: AtomicBool,
}

pub struct Join {
    rt: Option<Runtime>,
    shared: Arc<Shared>,
    local: Vec<(u16, SocketAddr)>,
}

enum Fail {
    Retry(String),
    Refused(String),
}

impl Join {
    pub fn start(cfg: JoinConfig) -> Result<Join> {
        if cfg.code.addrs().is_empty() {
            bail!("the join code has no address");
        }
        let rt = runtime()?;
        let shared = Arc::new(Shared {
            state: Mutex::new(JoinState::Connecting),
            live: Mutex::new(None),
            stopping: AtomicBool::new(false),
        });
        let mut local = Vec::new();
        for (port, addr) in &cfg.forwards {
            let listener = rt.block_on(async {
                match TcpListener::bind(addr).await {
                    Ok(l) => Ok(l),
                    Err(_) if addr.port() != 0 => TcpListener::bind(SocketAddr::new(addr.ip(), 0)).await,
                    Err(e) => Err(e),
                }
            })?;
            local.push((*port, listener.local_addr()?));
            rt.spawn(listen(listener, *port, shared.clone()));
        }
        rt.spawn(manage(cfg.code, cfg.name, shared.clone()));
        Ok(Join { rt: Some(rt), shared, local })
    }

    /// Where to connect for the host's `port` (the lobby or relay).
    pub fn local_addr(&self, port: u16) -> Option<SocketAddr> {
        self.local.iter().find(|(p, _)| *p == port).map(|(_, a)| *a)
    }

    pub fn state(&self) -> JoinState {
        let mut st = self.shared.state.lock().unwrap().clone();
        if let JoinState::Connected { rtt, .. } = &mut st {
            if let Some(live) = self.shared.live.lock().unwrap().as_ref() {
                *rtt = live.conn.rtt();
            }
        }
        st
    }

    pub fn stop(mut self) {
        self.shutdown();
    }

    fn shutdown(&mut self) {
        let Some(rt) = self.rt.take() else { return };
        self.shared.stopping.store(true, Ordering::Relaxed);
        if let Some(live) = self.shared.live.lock().unwrap().take() {
            live.conn.close(wire::CLOSE_NORMAL.into(), b"left");
            let ep = live.endpoint.clone();
            rt.block_on(async {
                let _ = timeout(Duration::from_millis(500), ep.wait_idle()).await;
            });
        }
        rt.shutdown_timeout(Duration::from_millis(200));
    }
}

impl Drop for Join {
    fn drop(&mut self) {
        self.shutdown();
    }
}

fn set(shared: &Shared, st: JoinState) {
    *shared.state.lock().unwrap() = st;
}

/// Connects, waits while connected, and tries again after a pause when the connection is lost.
async fn manage(code: JoinCode, name: String, shared: Arc<Shared>) {
    let mut pause = Duration::from_secs(1);
    while !shared.stopping.load(Ordering::Relaxed) {
        match connect(&code, &name).await {
            Ok(live) => {
                let live = Arc::new(live);
                let addr = live.conn.remote_address();
                set(&shared, JoinState::Connected { host: live.host.clone(), addr, rtt: live.conn.rtt() });
                *shared.live.lock().unwrap() = Some(live.clone());
                pause = Duration::from_secs(1);
                let reason = live.conn.closed().await;
                shared.live.lock().unwrap().take();
                if shared.stopping.load(Ordering::Relaxed) {
                    return;
                }
                let why = match reason {
                    quinn::ConnectionError::ApplicationClosed(c) if c.error_code == wire::CLOSE_REMOVED.into() => {
                        set(&shared, JoinState::Refused(format!("{} removed you from the room", live.host)));
                        return;
                    }
                    quinn::ConnectionError::ApplicationClosed(c) => String::from_utf8_lossy(&c.reason).into_owned(),
                    quinn::ConnectionError::TimedOut => "the host stopped answering".into(),
                    other => other.to_string(),
                };
                set(&shared, JoinState::Retrying(format!("connection to {} lost: {why}", live.host)));
            }
            Err(Fail::Refused(why)) => {
                set(&shared, JoinState::Refused(why));
                return;
            }
            Err(Fail::Retry(why)) => set(&shared, JoinState::Retrying(why)),
        }
        tokio::time::sleep(pause).await;
        pause = (pause * 2).min(Duration::from_secs(10));
    }
}

/// Tries every address in the code at once; the first host to accept wins.
async fn connect(code: &JoinCode, name: &str) -> Result<Live, Fail> {
    let config = tls::client_config(code.fingerprint).map_err(|e| Fail::Retry(e.to_string()))?;
    let mut tries = JoinSet::new();
    for addr in code.addrs() {
        let (config, name, secret) = (config.clone(), name.to_string(), code.secret);
        tries.spawn(async move { connect_one(addr, config, &name, &secret).await });
    }
    let mut errors = Vec::new();
    while let Some(r) = tries.join_next().await {
        match r {
            Ok(Ok(live)) => return Ok(live),
            Ok(Err(Fail::Refused(why))) => return Err(Fail::Refused(why)),
            Ok(Err(Fail::Retry(why))) => errors.push(why),
            Err(e) => errors.push(e.to_string()),
        }
    }
    Err(Fail::Retry(errors.join("; ")))
}

async fn connect_one(addr: SocketAddr, config: quinn::ClientConfig, name: &str, secret: &[u8; 10]) -> Result<Live, Fail> {
    let retry = |what: &str, e: &dyn std::fmt::Display| Fail::Retry(format!("{addr}: {what}{e}"));
    let bind: SocketAddr = if addr.is_ipv6() { "[::]:0".parse().unwrap() } else { "0.0.0.0:0".parse().unwrap() };
    let mut endpoint = Endpoint::client(bind).map_err(|e| retry("", &e))?;
    endpoint.set_default_client_config(config);
    let connecting = endpoint.connect(addr, tls::SERVER_NAME).map_err(|e| retry("", &e))?;
    let conn = match timeout(Duration::from_secs(6), connecting).await {
        Ok(Ok(c)) => c,
        Ok(Err(e)) => return Err(retry("", &e)),
        Err(_) => return Err(retry("", &"no answer (is the host's port open?)")),
    };
    let hello = timeout(Duration::from_secs(5), async {
        let (mut send, mut recv) = conn.open_bi().await.map_err(std::io::Error::other)?;
        wire::write_hello(&mut send, secret, name).await?;
        let reply = wire::read_reply(&mut recv).await?;
        std::io::Result::Ok((send, recv, reply))
    })
    .await;
    let (send, recv, (status, host)) = match hello {
        Ok(Ok(x)) => x,
        Ok(Err(e)) => return Err(retry("hello: ", &e)),
        Err(_) => return Err(retry("", &"the host did not answer the hello")),
    };
    match status {
        wire::OK => Ok(Live { conn, host, endpoint, _control: (send, recv) }),
        wire::WRONG_SECRET => Err(Fail::Refused(format!(
            "{host} does not accept this join code any more: ask for the new one"
        ))),
        wire::WRONG_VERSION => Err(Fail::Refused(format!("{host} has another version of PSP-Connect"))),
        wire::FULL => Err(Fail::Retry(format!("{host}'s game is full"))),
        wire::REMOVED => Err(Fail::Refused(format!("{host} removed you from the room"))),
        other => Err(Fail::Retry(format!("{host} answered {other}"))),
    }
}

async fn listen(listener: TcpListener, port: u16, shared: Arc<Shared>) {
    loop {
        let Ok((tcp, _)) = listener.accept().await else {
            tokio::time::sleep(Duration::from_millis(100)).await;
            continue;
        };
        let live = shared.live.lock().unwrap().clone();
        // Not connected to the host: refused (the game tries again).
        let Some(live) = live else { continue };
        tokio::spawn(forward(tcp, live, port));
    }
}

async fn forward(tcp: TcpStream, live: Arc<Live>, port: u16) {
    let Ok((mut send, recv)) = live.conn.open_bi().await else { return };
    if wire::write_open(&mut send, port).await.is_err() {
        return;
    }
    let _ = wire::pipe(tcp, send, recv).await;
}
