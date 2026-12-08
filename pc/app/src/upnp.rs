//! A small UPnP client for the home router (an Internet Gateway Device): finds it, asks for its
//! internet address, and opens or closes a port, plus an IPv6 firewall pinhole where the router
//! offers that. The search asks for every gateway name: some routers (Bell's Giga Hub, for one)
//! only answer a search for exactly the version they are.

use std::io::{Read, Write};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr, TcpStream, UdpSocket};
use std::time::{Duration, Instant};

use anyhow::{anyhow, bail, Context, Result};

const SSDP: &str = "239.255.255.250:1900";
const SEARCH_TARGETS: &[&str] = &[
    "urn:schemas-upnp-org:device:InternetGatewayDevice:2",
    "urn:schemas-upnp-org:device:InternetGatewayDevice:1",
    "urn:schemas-upnp-org:service:WANIPConnection:2",
    "urn:schemas-upnp-org:service:WANIPConnection:1",
    "urn:schemas-upnp-org:service:WANPPPConnection:1",
];
/// The services that open ports, best first.
const WAN_SERVICES: &[&str] = &[
    "urn:schemas-upnp-org:service:WANIPConnection:2",
    "urn:schemas-upnp-org:service:WANIPConnection:1",
    "urn:schemas-upnp-org:service:WANPPPConnection:1",
];
const FIREWALL_SERVICE: &str = "urn:schemas-upnp-org:service:WANIPv6FirewallControl:1";
const HTTP_TIMEOUT: Duration = Duration::from_secs(4);

/// A service on the router: its type and control path.
#[derive(Debug, Clone, PartialEq)]
struct Service {
    kind: String,
    control: String,
}

/// The home router.
#[derive(Debug, Clone)]
pub struct Gateway {
    /// The router's UPnP web server.
    pub addr: SocketAddr,
    /// What the router calls itself.
    pub name: String,
    wan: Service,
    firewall: Option<Service>,
}

impl Gateway {
    /// Looks for the router for up to `timeout`, on the network of `via` (this PC's address
    /// there). Without it, Windows may send the search out another adapter (a virtual one for
    /// WSL or Docker, say) and the router never hears it.
    pub fn find(via: Option<Ipv4Addr>, timeout: Duration) -> Result<Gateway> {
        let sock = search_socket(via).context("could not search for the router")?;
        sock.set_read_timeout(Some(Duration::from_millis(200)))?;
        let search = |sock: &UdpSocket| {
            for st in SEARCH_TARGETS {
                let msg = format!(
                    "M-SEARCH * HTTP/1.1\r\nHOST: {SSDP}\r\nST: {st}\r\nMAN: \"ssdp:discover\"\r\nMX: 2\r\n\r\n"
                );
                let _ = sock.send_to(msg.as_bytes(), SSDP);
            }
        };
        search(&sock);
        let start = Instant::now();
        let mut searched_again = false;
        let mut tried = Vec::new();
        let mut last_error = None;
        let mut buf = [0u8; 2048];
        while start.elapsed() < timeout {
            // Once more, in case the first searches were lost.
            if !searched_again && start.elapsed() >= Duration::from_secs(1) {
                search(&sock);
                searched_again = true;
            }
            let Ok((n, from)) = sock.recv_from(&mut buf) else { continue };
            let Some(location) = header(&String::from_utf8_lossy(&buf[..n]), "location") else { continue };
            if tried.contains(&location) {
                continue;
            }
            tried.push(location.clone());
            match Gateway::at(&location, from.ip()) {
                Ok(g) => return Ok(g),
                Err(e) => last_error = Some(e),
            }
        }
        Err(match last_error {
            Some(e) if !tried.is_empty() => e.context("no router offered to open ports"),
            _ => anyhow!("no router answered (UPnP may be off on it)"),
        })
    }

    /// The device described at `location`, which `from` (its address) announced.
    fn at(location: &str, from: IpAddr) -> Result<Gateway> {
        let (addr, path) = parse_url(location)?;
        if addr.ip() != from {
            bail!("{location} is not at the address that announced it");
        }
        let description = http(addr, "GET", &path, &[], "")?.ok()?;
        let base_dir = &path[..path.rfind('/').map(|i| i + 1).unwrap_or(0)];
        let mut services = Vec::new();
        for block in blocks(&description, "service") {
            let (Some(kind), Some(control)) = (tag(block, "serviceType"), tag(block, "controlURL")) else { continue };
            let control = if control.starts_with("http://") {
                let (a, p) = parse_url(&control)?;
                if a != addr {
                    continue;
                }
                p
            } else if control.starts_with('/') {
                control
            } else {
                format!("{base_dir}{control}")
            };
            services.push(Service { kind, control });
        }
        let name = tag(&description, "friendlyName").filter(|n| !n.is_empty()).unwrap_or_else(|| "the router".into());
        let firewall = services.iter().find(|s| s.kind == FIREWALL_SERVICE).cloned();
        let wans: Vec<Service> =
            WAN_SERVICES.iter().flat_map(|k| services.iter().filter(move |s| s.kind == *k)).cloned().collect();
        if wans.is_empty() {
            bail!("{name} ({location}) does not open ports");
        }
        // A router can list several connections; the one in use knows the internet address.
        let mut gateway = Gateway { addr, name, wan: wans[0].clone(), firewall };
        if wans.len() > 1 {
            for w in &wans {
                gateway.wan = w.clone();
                if gateway.external_ipv4().is_ok_and(|ip| !ip.is_unspecified()) {
                    return Ok(gateway);
                }
            }
            gateway.wan = wans[0].clone();
        }
        Ok(gateway)
    }

    /// The router, for messages: name, address and the kind of connection.
    pub fn describe(&self) -> String {
        let kind = self.wan.kind.rsplit(':').nth(1).unwrap_or("?");
        format!("{} at {} ({kind})", self.name, self.addr.ip())
    }

    fn call(&self, service: &Service, action: &str, args: &[(&str, String)]) -> Result<String> {
        let mut body = String::from(
            "<?xml version=\"1.0\"?>\r\n<s:Envelope xmlns:s=\"http://schemas.xmlsoap.org/soap/envelope/\" \
             s:encodingStyle=\"http://schemas.xmlsoap.org/soap/encoding/\"><s:Body>",
        );
        body += &format!("<u:{action} xmlns:u=\"{}\">", service.kind);
        for (k, v) in args {
            body += &format!("<{k}>{}</{k}>", escape(v));
        }
        body += &format!("</u:{action}></s:Body></s:Envelope>\r\n");
        let soap_action = format!("\"{}#{action}\"", service.kind);
        let headers = [("Content-Type", "text/xml; charset=\"utf-8\""), ("SOAPAction", soap_action.as_str())];
        http(self.addr, "POST", &service.control, &headers, &body)?.ok()
    }

    /// The router's internet address.
    pub fn external_ipv4(&self) -> Result<Ipv4Addr> {
        let reply = self.call(&self.wan, "GetExternalIPAddress", &[])?;
        let ip = tag(&reply, "NewExternalIPAddress").context("the router did not say its internet address")?;
        ip.trim().parse().with_context(|| format!("the router gave an odd internet address ({ip})"))
    }

    /// Forwards UDP `port` on the router to `client`, for `lease` seconds (0: until removed).
    pub fn add_port(&self, port: u16, client: Ipv4Addr, lease: u32, description: &str) -> Result<()> {
        let args = |lease: u32| {
            vec![
                ("NewRemoteHost", String::new()),
                ("NewExternalPort", port.to_string()),
                ("NewProtocol", "UDP".to_string()),
                ("NewInternalPort", port.to_string()),
                ("NewInternalClient", client.to_string()),
                ("NewEnabled", "1".to_string()),
                ("NewPortMappingDescription", description.to_string()),
                ("NewLeaseDuration", lease.to_string()),
            ]
        };
        match self.call(&self.wan, "AddPortMapping", &args(lease)) {
            Ok(_) => Ok(()),
            // Some routers only keep mappings until they are removed.
            Err(e) if lease != 0 && upnp_code(&e) == Some(725) => self.call(&self.wan, "AddPortMapping", &args(0)).map(|_| ()),
            Err(e) => Err(e),
        }
    }

    pub fn remove_port(&self, port: u16) -> Result<()> {
        let args = [("NewRemoteHost", String::new()), ("NewExternalPort", port.to_string()), ("NewProtocol", "UDP".to_string())];
        self.call(&self.wan, "DeletePortMapping", &args).map(|_| ())
    }

    /// Lets UDP from anywhere through the router's IPv6 firewall to `client` port `port`.
    /// Returns the pinhole's id.
    pub fn add_pinhole(&self, client: Ipv6Addr, port: u16, lease: u32) -> Result<u16> {
        let fw = self.firewall.as_ref().context("the router has no IPv6 firewall control")?;
        let args = [
            ("RemoteHost", String::new()),
            ("RemotePort", "0".to_string()),
            ("InternalClient", client.to_string()),
            ("InternalPort", port.to_string()),
            ("Protocol", "17".to_string()),
            ("LeaseTime", lease.to_string()),
        ];
        let reply = self.call(fw, "AddPinhole", &args)?;
        let id = tag(&reply, "UniqueID").context("the router gave no pinhole id")?;
        id.trim().parse().context("the router gave an odd pinhole id")
    }

    pub fn update_pinhole(&self, id: u16, lease: u32) -> Result<()> {
        let fw = self.firewall.as_ref().context("the router has no IPv6 firewall control")?;
        self.call(fw, "UpdatePinhole", &[("UniqueID", id.to_string()), ("NewLeaseTime", lease.to_string())]).map(|_| ())
    }

    pub fn remove_pinhole(&self, id: u16) -> Result<()> {
        let fw = self.firewall.as_ref().context("the router has no IPv6 firewall control")?;
        self.call(fw, "DeletePinhole", &[("UniqueID", id.to_string())]).map(|_| ())
    }
}

/// A UDP socket whose searches go out on the network of `via`.
fn search_socket(via: Option<Ipv4Addr>) -> std::io::Result<UdpSocket> {
    use socket2::{Domain, Protocol, Socket, Type};
    let s = Socket::new(Domain::IPV4, Type::DGRAM, Some(Protocol::UDP))?;
    if let Some(ip) = via {
        s.set_multicast_if_v4(&ip)?;
    }
    s.bind(&SocketAddr::from((Ipv4Addr::UNSPECIFIED, 0)).into())?;
    Ok(s.into())
}

/// The UPnP error code in an error from [`Gateway`], if the router gave one.
fn upnp_code(e: &anyhow::Error) -> Option<u32> {
    e.downcast_ref::<RouterSaid>().map(|r| r.code)
}

/// The router refused: its UPnP error.
#[derive(Debug)]
struct RouterSaid {
    code: u32,
    text: String,
}

impl std::fmt::Display for RouterSaid {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let meaning = match self.code {
            606 | 401 => "the router does not let programs change it (UPnP may be read-only in its settings)",
            718 => "the port is already forwarded to another device",
            725 => "the router only keeps permanent port forwards",
            _ => "",
        };
        match (meaning.is_empty(), self.text.is_empty()) {
            (false, _) => write!(f, "{meaning} (UPnP error {})", self.code),
            (true, false) => write!(f, "the router said: {} (UPnP error {})", self.text, self.code),
            (true, true) => write!(f, "the router refused (UPnP error {})", self.code),
        }
    }
}

impl std::error::Error for RouterSaid {}

/// An HTTP reply: status and body.
struct Reply {
    status: u16,
    body: String,
}

impl Reply {
    /// The body of a 200 reply; otherwise the router's error.
    fn ok(self) -> Result<String> {
        if self.status == 200 {
            return Ok(self.body);
        }
        match tag(&self.body, "errorCode").and_then(|c| c.trim().parse().ok()) {
            Some(code) => Err(RouterSaid { code, text: tag(&self.body, "errorDescription").unwrap_or_default() }.into()),
            None => bail!("the router answered HTTP {}", self.status),
        }
    }
}

/// One HTTP/1.1 request to the router.
fn http(addr: SocketAddr, method: &str, path: &str, headers: &[(&str, &str)], body: &str) -> Result<Reply> {
    let mut s = TcpStream::connect_timeout(&addr, HTTP_TIMEOUT).with_context(|| format!("could not reach the router at {addr}"))?;
    s.set_read_timeout(Some(HTTP_TIMEOUT))?;
    s.set_write_timeout(Some(HTTP_TIMEOUT))?;
    let mut req = format!("{method} {path} HTTP/1.1\r\nHost: {addr}\r\nConnection: close\r\n");
    for (k, v) in headers {
        req += &format!("{k}: {v}\r\n");
    }
    req += &format!("Content-Length: {}\r\n\r\n{body}", body.len());
    s.write_all(req.as_bytes())?;
    let mut raw = Vec::new();
    s.take(1 << 20).read_to_end(&mut raw).context("the router's answer was cut short")?;
    parse_reply(&raw)
}

fn parse_reply(raw: &[u8]) -> Result<Reply> {
    let text = String::from_utf8_lossy(raw);
    let (head, body) = text.split_once("\r\n\r\n").context("the router's answer is not HTTP")?;
    let status = head
        .split_whitespace()
        .nth(1)
        .and_then(|s| s.parse().ok())
        .context("the router's answer is not HTTP")?;
    let chunked = header(head, "transfer-encoding").is_some_and(|v| v.eq_ignore_ascii_case("chunked"));
    let body = if chunked { dechunk(body) } else { body.to_string() };
    Ok(Reply { status, body })
}

/// Joins an HTTP chunked body.
fn dechunk(mut s: &str) -> String {
    let mut out = String::new();
    loop {
        let Some((size, rest)) = s.split_once("\r\n") else { break };
        let Ok(n) = usize::from_str_radix(size.split(';').next().unwrap_or("").trim(), 16) else { break };
        if n == 0 || rest.len() < n {
            out += rest.get(..n.min(rest.len())).unwrap_or("");
            break;
        }
        out += &rest[..n];
        s = rest[n..].strip_prefix("\r\n").unwrap_or(&rest[n..]);
    }
    out
}

/// A header's value (name in any case).
fn header(head: &str, name: &str) -> Option<String> {
    head.lines().find_map(|l| {
        let (k, v) = l.split_once(':')?;
        k.trim().eq_ignore_ascii_case(name).then(|| v.trim().to_string())
    })
}

/// `http://host:port/path` with an IP address as host.
fn parse_url(url: &str) -> Result<(SocketAddr, String)> {
    let rest = url.strip_prefix("http://").with_context(|| format!("{url} is not an http address"))?;
    let (hostport, path) = rest.split_at(rest.find('/').unwrap_or(rest.len()));
    let path = if path.is_empty() { "/".to_string() } else { path.to_string() };
    // With a port, or without (port 80).
    let addr = hostport
        .parse::<SocketAddr>()
        .or_else(|_| format!("{hostport}:80").parse::<SocketAddr>())
        .with_context(|| format!("{url} does not name the router by its address"))?;
    Ok((addr, path))
}

/// The text of the first `<name>` element (any namespace prefix), entities decoded.
fn tag(xml: &str, name: &str) -> Option<String> {
    blocks(xml, name).next().map(|t| unescape(t.trim()))
}

/// The contents of each `<name>…</name>` element, in order (not nested ones of the same name).
fn blocks<'a>(xml: &'a str, name: &'a str) -> impl Iterator<Item = &'a str> + 'a {
    let mut at = 0;
    std::iter::from_fn(move || {
        while let Some(i) = xml[at..].find('<').map(|i| at + i) {
            at = i + 1;
            let rest = &xml[at..];
            let end_of_name = rest.find(|c: char| c == '>' || c == ' ' || c == '/' || c.is_whitespace())?;
            let full = &rest[..end_of_name];
            let local = full.rsplit(':').next().unwrap_or(full);
            if local != name || full.starts_with('/') {
                continue;
            }
            let open_end = at + rest.find('>')? + 1;
            if xml[..open_end].ends_with("/>") {
                return Some("");
            }
            let close = format!("</{full}>");
            let close_at = xml[open_end..].find(&close)? + open_end;
            at = close_at + close.len();
            return Some(&xml[open_end..close_at]);
        }
        None
    })
}

fn escape(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

fn unescape(s: &str) -> String {
    s.replace("&lt;", "<").replace("&gt;", ">").replace("&quot;", "\"").replace("&apos;", "'").replace("&amp;", "&")
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::TcpListener;
    use std::sync::{Arc, Mutex};

    /// Bell's Giga Hub 4000E (trimmed): an IGD:2 with only a WANPPPConnection:1.
    const GIGA_HUB: &str = r#"<?xml version="1.0"?>
<root xmlns="urn:schemas-upnp-org:device-1-0"><specVersion><major>1</major><minor>0</minor></specVersion>
<device><deviceType>urn:schemas-upnp-org:device:InternetGatewayDevice:2</deviceType>
<friendlyName>Giga Hub 4000E Internet Gateway Device</friendlyName>
<deviceList><device><deviceType>urn:schemas-upnp-org:device:WANDevice:2</deviceType>
<serviceList><service><serviceType>urn:schemas-upnp-org:service:WANCommonInterfaceConfig:1</serviceType>
<serviceId>urn:upnp-org:serviceId:WANCommonIFC1</serviceId><controlURL>/a1b2c3d4/upnp/control/WANCommonIFC1</controlURL>
</service></serviceList>
<deviceList><device><deviceType>urn:schemas-upnp-org:device:WANConnectionDevice:2</deviceType>
<serviceList><service><serviceType>urn:schemas-upnp-org:service:WANPPPConnection:1</serviceType>
<serviceId>urn:upnp-org:serviceId:WANPPPConn1</serviceId><controlURL>/a1b2c3d4/upnp/control/WANPPPConn1</controlURL>
<SCPDURL>/a1b2c3d4/wanpppconnSCPD.xml</SCPDURL></service></serviceList>
</device></deviceList></device></deviceList></device></root>"#;

    /// A router on 127.0.0.1: serves `description` and answers SOAP calls; records each call.
    fn fake_router(description: &'static str) -> (SocketAddr, Arc<Mutex<Vec<String>>>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let calls = Arc::new(Mutex::new(Vec::new()));
        let seen = calls.clone();
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(mut s) = stream else { continue };
                let mut req = Vec::new();
                let mut buf = [0u8; 4096];
                // Read the head and the body (Content-Length).
                loop {
                    let n = s.read(&mut buf).unwrap_or(0);
                    if n == 0 {
                        break;
                    }
                    req.extend_from_slice(&buf[..n]);
                    let text = String::from_utf8_lossy(&req).to_string();
                    if let Some((head, body)) = text.split_once("\r\n\r\n") {
                        let len: usize = header(head, "content-length").and_then(|v| v.parse().ok()).unwrap_or(0);
                        if body.len() >= len {
                            break;
                        }
                    }
                }
                let text = String::from_utf8_lossy(&req).to_string();
                let action = header(&text, "soapaction").unwrap_or_default();
                seen.lock().unwrap().push(format!("{} {}", text.lines().next().unwrap_or(""), action));
                let (status, body) = if text.starts_with("GET ") {
                    (200, description.to_string())
                } else if action.contains("GetExternalIPAddress") {
                    (200, "<s:Envelope><s:Body><u:GetExternalIPAddressResponse xmlns:u=\"x\"><NewExternalIPAddress>203.0.113.7</NewExternalIPAddress></u:GetExternalIPAddressResponse></s:Body></s:Envelope>".to_string())
                } else if action.contains("AddPortMapping") && text.contains("<NewLeaseDuration>3600<") {
                    (500, "<s:Envelope><s:Body><s:Fault><detail><UPnPError xmlns=\"urn:schemas-upnp-org:control-1-0\"><errorCode>725</errorCode><errorDescription>OnlyPermanentLeasesSupported</errorDescription></UPnPError></detail></s:Fault></s:Body></s:Envelope>".to_string())
                } else {
                    (200, "<s:Envelope><s:Body></s:Body></s:Envelope>".to_string())
                };
                // Chunked, as some routers answer.
                let reply = format!(
                    "HTTP/1.1 {status} X\r\nContent-Type: text/xml\r\nTransfer-Encoding: chunked\r\n\r\n{:x}\r\n{body}\r\n0\r\n\r\n",
                    body.len()
                );
                let _ = s.write_all(reply.as_bytes());
            }
        });
        (addr, calls)
    }

    #[test]
    fn opens_a_port_on_a_giga_hub() {
        let (addr, calls) = fake_router(GIGA_HUB);
        let g = Gateway::at(&format!("http://{addr}/a1b2c3d4/gatedesc0a.xml"), addr.ip()).unwrap();
        assert_eq!(g.name, "Giga Hub 4000E Internet Gateway Device");
        assert_eq!(g.wan.kind, "urn:schemas-upnp-org:service:WANPPPConnection:1");
        assert_eq!(g.wan.control, "/a1b2c3d4/upnp/control/WANPPPConn1");
        assert!(g.firewall.is_none());
        assert!(g.describe().ends_with("(WANPPPConnection)"));
        assert_eq!(g.external_ipv4().unwrap(), Ipv4Addr::new(203, 0, 113, 7));
        // The router only keeps permanent forwards: asked again with lease 0.
        g.add_port(27320, Ipv4Addr::new(192, 168, 1, 20), 3600, "PSP-Connect").unwrap();
        g.remove_port(27320).unwrap();
        let calls = calls.lock().unwrap();
        let posts: Vec<&String> = calls.iter().filter(|c| c.starts_with("POST")).collect();
        assert!(posts.iter().all(|c| c.contains("/a1b2c3d4/upnp/control/WANPPPConn1")));
        assert_eq!(posts.iter().filter(|c| c.contains("#AddPortMapping")).count(), 2);
        assert!(posts.last().unwrap().contains("urn:schemas-upnp-org:service:WANPPPConnection:1#DeletePortMapping"));
        assert!(g.add_pinhole(Ipv6Addr::LOCALHOST, 27320, 3600).is_err());
    }

    #[test]
    fn refuses_a_description_from_elsewhere() {
        let (addr, _) = fake_router(GIGA_HUB);
        assert!(Gateway::at(&format!("http://{addr}/d.xml"), "192.0.2.9".parse().unwrap()).is_err());
        // Not a gateway (a media server, say).
        let (addr, _) = fake_router("<root><device><friendlyName>TV</friendlyName></device></root>");
        let e = Gateway::at(&format!("http://{addr}/d.xml"), addr.ip()).unwrap_err();
        assert!(format!("{e}").contains("does not open ports"));
    }

    #[test]
    fn reads_router_answers() {
        let r = parse_reply(b"HTTP/1.1 200 OK\r\nTRANSFER-ENCODING: chunked\r\n\r\n5\r\nhello\r\n6\r\n world\r\n0\r\n\r\n").unwrap();
        assert_eq!((r.status, r.body.as_str()), (200, "hello world"));
        let e = Reply { status: 500, body: "<UPnPError><errorCode>718</errorCode><errorDescription>Conflict</errorDescription></UPnPError>".into() }
            .ok()
            .unwrap_err();
        assert_eq!(upnp_code(&e), Some(718));
        assert!(format!("{e}").contains("already forwarded to another device"));
        assert_eq!(tag("<a><u:X>1 &amp; 2</u:X></a>", "X").as_deref(), Some("1 & 2"));
        assert_eq!(header("HTTP/1.1 200 OK\r\nLocation: http://192.168.1.1:49152/d.xml", "LOCATION").as_deref(), Some("http://192.168.1.1:49152/d.xml"));
        let (a, p) = parse_url("http://192.168.1.1:49152/a1b2c3d4/gatedesc0a.xml").unwrap();
        assert_eq!((a.to_string().as_str(), p.as_str()), ("192.168.1.1:49152", "/a1b2c3d4/gatedesc0a.xml"));
        assert_eq!(parse_url("http://192.168.1.1/").unwrap().0.port(), 80);
        assert!(parse_url("http://router.local/x").is_err());
    }
}
