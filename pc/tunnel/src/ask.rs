//! A finder's side: asks hosts about their rooms. A finder knows only a host's address (from the
//! DHT), so it takes whichever certificate the host shows and says which one it was: the room's
//! join code has to name that certificate, or the answer is not the host's own.

use std::net::SocketAddr;
use std::time::Duration;

use anyhow::{bail, Context, Result};
use quinn::Endpoint;
use tokio::task::JoinSet;
use tokio::time::timeout;

use crate::{tls, wire};

/// A listed room that answered.
#[derive(Debug, Clone, PartialEq)]
pub struct Answer {
    pub addr: SocketAddr,
    /// The fingerprint of the certificate the host showed.
    pub fingerprint: [u8; 16],
    pub rtt: Duration,
    pub room: wire::Room,
}

/// Asks every address at once and returns the rooms that answered within `wait`. Rooms that are
/// not listed, and addresses that do not answer, are left out.
pub fn ask_all(addrs: &[SocketAddr], wait: Duration) -> Vec<Answer> {
    let (Ok(rt), Ok(config)) = (crate::host::runtime(), tls::finder_config()) else { return Vec::new() };
    let answers = rt.block_on(async {
        let mut asks = JoinSet::new();
        for &addr in addrs {
            let config = config.clone();
            asks.spawn(async move { timeout(wait, ask(addr, config)).await });
        }
        let mut answers = Vec::new();
        while let Some(r) = asks.join_next().await {
            if let Ok(Ok(Ok(a))) = r {
                answers.push(a);
            }
        }
        answers
    });
    rt.shutdown_timeout(Duration::from_millis(100));
    answers
}

async fn ask(addr: SocketAddr, config: quinn::ClientConfig) -> Result<Answer> {
    let bind: SocketAddr = if addr.is_ipv6() { "[::]:0".parse().unwrap() } else { "0.0.0.0:0".parse().unwrap() };
    let mut endpoint = Endpoint::client(bind)?;
    endpoint.set_default_client_config(config);
    let conn = endpoint.connect(addr, tls::SERVER_NAME)?.await?;
    let cert = conn
        .peer_identity()
        .and_then(|id| id.downcast::<Vec<rustls::pki_types::CertificateDer<'static>>>().ok())
        .and_then(|certs| certs.first().map(|c| tls::fingerprint(c.as_ref())))
        .context("the host showed no certificate")?;
    let (mut send, mut recv) = conn.open_bi().await?;
    wire::write_info_ask(&mut send).await?;
    let room = wire::read_room(&mut recv).await?;
    let rtt = conn.rtt();
    conn.close(wire::CLOSE_NORMAL.into(), b"thanks");
    endpoint.wait_idle().await;
    let Some(room) = room else { bail!("not listed") };
    Ok(Answer { addr, fingerprint: cert, rtt, room })
}
