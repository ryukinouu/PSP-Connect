//! The game server the PSP's connections go to: aemu_postoffice (lobby on port
//! 27312, relay on 27313). Either the copy bundled in `server\` next to this
//! program, run on 127.0.0.1 only, or another server the user names.

use std::io::Read;
use std::net::{Ipv4Addr, SocketAddr, TcpListener, TcpStream, ToSocketAddrs};
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use anyhow::{bail, Context, Result};
use pspconnect_link::bridge::Resolver;
use pspconnect_link::frame::OpenRequest;

pub const LOBBY_PORT: u16 = 27312;
pub const RELAY_PORT: u16 = 27313;
pub const STATUS_PORT: u16 = 8888;

/// aemu_postoffice refuses a config with any key missing, so every key is written.
/// Changes from upstream's config.json: loopback only (no firewall prompt, nobody
/// else can reach it), no UDP (enet; not used by PSPs), a faster relay tick, and the chat
/// of the in-game menu on (upstream has it off, for public servers: the server then answers
/// every message with "Chat is disabled" and passes none on) with a shorter wait between
/// two messages of one player.
const CONFIG_JSON: &str = r#"{
    "target_tick_interval_ms":2,
    "target_tick_interval_idle_ms":100,
    "ip_addr":"127.0.0.1",
    "enable_enet":false,
    "port":27313,
    "num_threads":4,
    "session_init_time_limit_ms":5000,
    "data_queue_size_limit_byte":512000,
    "connect_time_limit_ms":5000,
    "max_num_sessions":4000,
    "strict_mode":true,
    "max_num_sessions_per_mac":20,
    "enable_adhocctl":true,
    "adhocctl_target_tick_interval_ms":33,
    "adhocctl_target_tick_interval_idle_ms":500,
    "adhocctl_port":27312,
    "adhocctl_num_threads":4,
    "adhocctl_data_queue_size_limit_byte":512000,
    "adhocctl_relay_only":true,
    "adhocctl_timeout_ms":30000,
    "adhocctl_max_num_sessions":1000,
    "adhocctl_max_num_sessions_per_ip":16,
    "adhocctl_chat_min_interval_ms":300,
    "adhocctl_chat_slow_down_message":"You are sending messages too often, please slow down :)",
    "adhocctl_enable_chat":true,
    "adhocctl_chat_disabled_message":"Chat is disabled",
    "http_status_server_port":8888,
    "metadata_name":"PSP-Connect (this PC)",
    "metadata_location":"This PC",
    "metadata_website":"",
    "metadata_admin_email":"",
    "metadata_owner_name":""
}
"#;

/// The server bundled with PSP-Connect, running as a child process. It is ended
/// with this program, even if this program is closed or crashes (Windows job object).
pub struct Bundled {
    child: Child,
    _job: job::Job,
    log: PathBuf,
}

// SERVER_FILES: the game server built by pc/server/build-windows.sh (out/server), as
// (path in its folder, contents). Empty if it was not built before this program.
include!(concat!(env!("OUT_DIR"), "/server_files.rs"));

fn exe_dir() -> PathBuf {
    std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(PathBuf::from))
        .unwrap_or_else(|| PathBuf::from("."))
}

/// Where PSP-Connect keeps its files on this PC: %LOCALAPPDATA%\PSP-Connect (next to the
/// program if that is not set).
pub fn data_dir() -> PathBuf {
    match std::env::var_os("LOCALAPPDATA") {
        Some(d) if !d.is_empty() => PathBuf::from(d).join("PSP-Connect"),
        _ => exe_dir(),
    }
}

/// The bundled server's folder: the copy built into this program is unpacked to
/// `data_dir()\server`; a build without one uses `server\` next to the program.
pub fn bundled_dir() -> PathBuf {
    if SERVER_FILES.is_empty() {
        exe_dir().join("server")
    } else {
        data_dir().join("server")
    }
}

/// Writes the built-in server files that are missing or differ.
fn unpack_server(dir: &std::path::Path) -> Result<()> {
    for (rel, bytes) in SERVER_FILES {
        let path = rel.split('/').fold(dir.to_path_buf(), |p, part| p.join(part));
        if std::fs::read(&path).map(|b| b == *bytes).unwrap_or(false) {
            continue;
        }
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).with_context(|| format!("creating {}", parent.display()))?;
        }
        std::fs::write(&path, bytes).with_context(|| format!("writing {}", path.display()))?;
    }
    Ok(())
}

fn port_free(port: u16) -> bool {
    TcpListener::bind((Ipv4Addr::LOCALHOST, port)).is_ok()
}

fn log_tail(path: &PathBuf) -> String {
    let mut text = String::new();
    if let Ok(mut f) = std::fs::File::open(path) {
        let _ = f.read_to_string(&mut text);
    }
    let lines: Vec<&str> = text.lines().collect();
    lines[lines.len().saturating_sub(8)..].join("\n  ")
}

impl Bundled {
    pub fn start() -> Result<Bundled> {
        let dir = bundled_dir();
        let exe = dir.join("aemu_postoffice.exe");
        for port in [LOBBY_PORT, RELAY_PORT, STATUS_PORT] {
            if !port_free(port) {
                bail!("port {port} on this PC is already in use. Is PSP-Connect already running, or another \
                       ad hoc server (for example PPSSPP's built-in one, or an aemu server)? Close it and try again.");
            }
        }
        unpack_server(&dir)?;
        if !exe.is_file() {
            bail!("the game server is missing: expected {}", exe.display());
        }
        std::fs::write(dir.join("config.json"), CONFIG_JSON)
            .with_context(|| format!("writing {}", dir.join("config.json").display()))?;
        let log = dir.join("server.log");
        let out = std::fs::File::create(&log).with_context(|| format!("creating {}", log.display()))?;
        let err = out.try_clone()?;

        let job = job::Job::kill_on_close();
        let mut cmd = Command::new(&exe);
        cmd.current_dir(&dir).stdin(Stdio::null()).stdout(out).stderr(err);
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            cmd.creation_flags(CREATE_NO_WINDOW);
        }
        let child = cmd.spawn().with_context(|| format!("starting {}", exe.display()))?;
        job.add(&child);
        let mut server = Bundled { child, _job: job, log };

        // Ready once the lobby port answers.
        let deadline = Instant::now() + Duration::from_secs(10);
        let lobby = SocketAddr::from((Ipv4Addr::LOCALHOST, LOBBY_PORT));
        loop {
            if let Some(e) = server.exited() {
                bail!("{e}");
            }
            if TcpStream::connect_timeout(&lobby, Duration::from_millis(200)).is_ok() {
                return Ok(server);
            }
            if Instant::now() > deadline {
                bail!("the game server did not start listening; its log:\n  {}", log_tail(&server.log));
            }
            std::thread::sleep(Duration::from_millis(100));
        }
    }

    /// If the server has stopped: what happened.
    pub fn exited(&mut self) -> Option<String> {
        match self.child.try_wait() {
            Ok(Some(status)) => Some(format!("the game server stopped ({status}); its log:\n  {}", log_tail(&self.log))),
            _ => None,
        }
    }

    pub fn log_path(&self) -> &PathBuf {
        &self.log
    }
}

impl Drop for Bundled {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// Where the PSP's connections go.
#[derive(Debug, Clone)]
pub enum Target {
    /// The bundled server on this PC.
    Local,
    /// Another aemu server: host name or address (ports 27312 and 27313).
    Remote(String),
    /// A friend's game, through the tunnel to their PC: the local ports that carry the lobby and
    /// relay connections there.
    Tunnel { lobby: SocketAddr, relay: SocketAddr },
}

impl Target {
    pub fn describe(&self) -> String {
        match self {
            Target::Local => "this PC (127.0.0.1)".into(),
            Target::Remote(h) => h.clone(),
            Target::Tunnel { .. } => "the host's PC".into(),
        }
    }

    /// Looks up the server's lobby and relay addresses.
    pub fn addrs(&self) -> Result<(SocketAddr, SocketAddr)> {
        let lookup = |port: u16| -> Result<SocketAddr> {
            match self {
                Target::Local => Ok(SocketAddr::from((Ipv4Addr::LOCALHOST, port))),
                Target::Remote(host) => (host.as_str(), port)
                    .to_socket_addrs()
                    .with_context(|| format!("looking up {host}"))?
                    .next()
                    .with_context(|| format!("{host} has no address")),
                Target::Tunnel { lobby, relay } => Ok(if port == LOBBY_PORT { *lobby } else { *relay }),
            }
        };
        Ok((lookup(LOBBY_PORT)?, lookup(RELAY_PORT)?))
    }

    /// Looks the server up now (once per PSP session, so a slow DNS lookup never holds up the
    /// relay) and returns the resolver for the bridge.
    pub fn resolver(&self) -> Result<Resolver> {
        Ok(route_resolver(Arc::new(Mutex::new(Some(self.addrs()?)))))
    }
}

/// Where the PSP's lobby and relay connections go now (None: refuse them). The app changes it
/// when the user switches between playing here, hosting and joining, without restarting the
/// PSP's session.
pub type Route = Arc<Mutex<Option<(SocketAddr, SocketAddr)>>>;

/// The bridge's resolver for a [`Route`]. The PSP asks for address 0.0.0.0 ("the PC app's
/// server") on the lobby or relay port; anything else is refused.
pub fn route_resolver(route: Route) -> Resolver {
    Box::new(move |r: &OpenRequest| {
        if r.ip != [0, 0, 0, 0] {
            return None;
        }
        let (lobby, relay) = (*route.lock().unwrap())?;
        match r.port {
            LOBBY_PORT => Some(lobby),
            RELAY_PORT => Some(relay),
            _ => None,
        }
    })
}

#[cfg(windows)]
mod job {
    use std::os::windows::io::AsRawHandle;

    use windows::core::PCWSTR;
    use windows::Win32::Foundation::{CloseHandle, HANDLE};
    use windows::Win32::System::JobObjects::{
        AssignProcessToJobObject, CreateJobObjectW, JobObjectExtendedLimitInformation, SetInformationJobObject,
        JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
    };

    /// Processes in this job end when its last handle closes, that is when this program ends.
    pub struct Job(Option<HANDLE>);

    impl Job {
        pub fn kill_on_close() -> Job {
            unsafe {
                let Ok(h) = CreateJobObjectW(None, PCWSTR::null()) else { return Job(None) };
                let mut info = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
                info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
                let ok = SetInformationJobObject(
                    h,
                    JobObjectExtendedLimitInformation,
                    &info as *const _ as *const core::ffi::c_void,
                    std::mem::size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
                )
                .is_ok();
                if !ok {
                    let _ = CloseHandle(h);
                    return Job(None);
                }
                Job(Some(h))
            }
        }

        pub fn add(&self, child: &std::process::Child) {
            if let Some(h) = self.0 {
                unsafe {
                    let _ = AssignProcessToJobObject(h, HANDLE(child.as_raw_handle()));
                }
            }
        }
    }

    impl Drop for Job {
        fn drop(&mut self) {
            if let Some(h) = self.0 {
                unsafe {
                    let _ = CloseHandle(h);
                }
            }
        }
    }

    // The handle is only used from the thread that owns the server.
    unsafe impl Send for Job {}
}

#[cfg(not(windows))]
mod job {
    pub struct Job;
    impl Job {
        pub fn kill_on_close() -> Job {
            Job
        }
        pub fn add(&self, _child: &std::process::Child) {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn req(ip: [u8; 4], port: u16) -> OpenRequest {
        OpenRequest { proto: 1, port, ip }
    }

    #[test]
    fn local_target_relays_only_the_lobby_and_relay_ports() {
        let r = Target::Local.resolver().unwrap();
        assert_eq!(r(&req([0, 0, 0, 0], LOBBY_PORT)), Some(SocketAddr::from(([127, 0, 0, 1], LOBBY_PORT))));
        assert_eq!(r(&req([0, 0, 0, 0], RELAY_PORT)), Some(SocketAddr::from(([127, 0, 0, 1], RELAY_PORT))));
        assert_eq!(r(&req([0, 0, 0, 0], 80)), None);
        assert_eq!(r(&req([10, 0, 0, 1], LOBBY_PORT)), None);
    }

    #[test]
    fn config_has_every_upstream_key_and_listens_on_loopback_only() {
        let upstream = include_str!("../../server/aemu_postoffice/server_cpp/config.json");
        let mut keys = 0;
        for line in upstream.lines() {
            let line = line.trim();
            if let Some(rest) = line.strip_prefix('"') {
                let key = &rest[..rest.find('"').unwrap()];
                assert!(CONFIG_JSON.contains(&format!("\"{key}\":")), "missing key {key}");
                keys += 1;
            }
        }
        assert!(keys >= 30);
        assert!(CONFIG_JSON.contains(r#""ip_addr":"127.0.0.1""#));
        assert!(CONFIG_JSON.contains(r#""enable_enet":false"#));
        // The in-game menu's chat: off, the server passes no message on
        assert!(CONFIG_JSON.contains(r#""adhocctl_enable_chat":true"#));
    }
}
