//! Whether friends can reach this PC when it hosts: its addresses, and the router (UPnP opens the
//! IPv4 port and, where the router supports it, an IPv6 firewall pinhole). Only the router on the
//! home network is asked; no outside service.

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, UdpSocket};
use std::time::Duration;

use anyhow::{anyhow, Result};

use crate::upnp::Gateway;

/// How long the router keeps the port open; renewed well before.
pub const LEASE: Duration = Duration::from_secs(3600);

/// The source address the operating system would use towards `probe`. Nothing is sent (a UDP
/// "connect" only picks the route).
fn source_for(bind: &str, probe: &str) -> Option<IpAddr> {
    let s = UdpSocket::bind(bind).ok()?;
    s.connect(probe).ok()?;
    Some(s.local_addr().ok()?.ip())
}

/// This PC's address on its home network.
pub fn lan_ipv4() -> Option<Ipv4Addr> {
    match source_for("0.0.0.0:0", "192.0.2.1:9")? {
        IpAddr::V4(ip) if !ip.is_unspecified() && !ip.is_loopback() => Some(ip),
        _ => None,
    }
}

/// This PC's public IPv6 address, if it has one.
pub fn global_ipv6() -> Option<Ipv6Addr> {
    match source_for("[::]:0", "[2001:db8::1]:9")? {
        IpAddr::V6(ip) if is_global_v6(ip) => Some(ip),
        _ => None,
    }
}

/// Global unicast (2000::/3).
pub fn is_global_v6(ip: Ipv6Addr) -> bool {
    ip.segments()[0] & 0xE000 == 0x2000
}

/// An address that is not this PC's own on the internet: private, or shared by the internet
/// provider among many customers (CGNAT, 100.64.0.0/10).
pub fn is_shared_v4(ip: Ipv4Addr) -> bool {
    let o = ip.octets();
    ip.is_private() || ip.is_loopback() || ip.is_link_local() || ip.is_unspecified() || (o[0] == 100 && o[1] & 0xC0 == 64)
}

/// A port the router opened for this PC; closed again by [`Router::close`].
pub struct Router {
    gateway: Gateway,
    port: u16,
    lan: Ipv4Addr,
    pinhole: Option<u16>,
}

/// Finds the home router (UPnP). Only asks; changes nothing.
pub fn find_router() -> Result<Gateway> {
    Gateway::find(lan_ipv4(), Duration::from_secs(3))
}

/// The router's internet address.
pub fn external_ipv4(gateway: &Gateway) -> Option<Ipv4Addr> {
    gateway.external_ipv4().ok()
}

const LEASE_SECS: u32 = LEASE.as_secs() as u32;

impl Router {
    /// Asks the router to forward UDP `port` to this PC (and to let IPv6 through to `v6`).
    pub fn open(gateway: Gateway, port: u16, v6: Option<Ipv6Addr>) -> Result<Router> {
        let lan = lan_ipv4().ok_or_else(|| anyhow!("this PC has no IPv4 address on a home network"))?;
        gateway
            .add_port(port, lan, LEASE_SECS, "PSP-Connect")
            .map_err(|e| anyhow!("the router did not open the port: {e:#}"))?;
        let pinhole = v6.and_then(|ip| gateway.add_pinhole(ip, port, LEASE_SECS).ok());
        Ok(Router { gateway, port, lan, pinhole })
    }

    /// Whether the router also let IPv6 through to this PC.
    pub fn ipv6_opened(&self) -> bool {
        self.pinhole.is_some()
    }

    pub fn renew(&self) -> Result<()> {
        self.gateway.add_port(self.port, self.lan, LEASE_SECS, "PSP-Connect")?;
        if let Some(id) = self.pinhole {
            let _ = self.gateway.update_pinhole(id, LEASE_SECS);
        }
        Ok(())
    }

    pub fn close(&self) {
        let _ = self.gateway.remove_port(self.port);
        if let Some(id) = self.pinhole {
            let _ = self.gateway.remove_pinhole(id);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classifies_addresses() {
        for ip in ["10.1.2.3", "192.168.1.20", "172.16.0.1", "100.64.0.1", "100.127.255.254", "127.0.0.1"] {
            assert!(is_shared_v4(ip.parse().unwrap()), "{ip}");
        }
        for ip in ["203.0.113.7", "100.128.0.1", "8.8.8.8"] {
            assert!(!is_shared_v4(ip.parse().unwrap()), "{ip}");
        }
        assert!(is_global_v6("2001:db8::1".parse().unwrap()));
        assert!(is_global_v6("2600:1700::5".parse().unwrap()));
        assert!(!is_global_v6("fe80::1".parse().unwrap()));
        assert!(!is_global_v6("fd00::1".parse().unwrap()));
        assert!(!is_global_v6("::1".parse().unwrap()));
    }
}
