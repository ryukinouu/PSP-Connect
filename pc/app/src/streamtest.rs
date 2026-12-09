//! Phase 1 stream test: relays the PSP test app's channels to a small TCP test
//! server on this PC, through the same bridge the PSP-Connect app will use.
//!
//! The PSP app starts its tests by itself once it sees FRAME_BRIDGE. The first
//! byte on each connection picks the service (must match psp/usbtest/main.c):
//! `E` echo, `C` read u32 n then send n pattern bytes and close, `R` a text
//! report from the PSP.

use std::io::{Read, Write};
use std::net::{Ipv4Addr, Shutdown, SocketAddr, TcpListener, TcpStream};
use std::sync::mpsc::{self, Sender};
use std::thread;
use std::time::Duration;

use anyhow::{Context, Result};
use pspconnect_link::bridge::Stats;
use pspconnect_link::frame::OpenRequest;

use crate::relay::Relay;
use crate::usb::UsbLink;

pub const TEST_PORT: u16 = 27399;

/// Same bytes as `pattern()` in psp/usbtest/main.c.
fn pattern(stream: u32, pos: u32) -> u8 {
    pos.wrapping_mul(7).wrapping_add(pos >> 9).wrapping_add(stream.wrapping_mul(31)).wrapping_add(1) as u8
}

fn serve(mut s: TcpStream, report: Sender<String>) {
    let _ = s.set_nodelay(true);
    let mut kind = [0u8; 1];
    if s.read_exact(&mut kind).is_err() {
        return;
    }
    match kind[0] {
        b'E' => {
            if let Ok(mut r) = s.try_clone() {
                let _ = std::io::copy(&mut r, &mut s);
            }
        }
        b'C' => {
            let mut n = [0u8; 4];
            if s.read_exact(&mut n).is_ok() {
                let n = u32::from_le_bytes(n).min(1 << 20);
                let data: Vec<u8> = (0..n).map(|i| pattern(0, i)).collect();
                let _ = s.write_all(&data);
                let _ = s.shutdown(Shutdown::Write);
            }
        }
        b'R' => {
            let mut text = Vec::new();
            let _ = s.read_to_end(&mut text);
            let _ = report.send(String::from_utf8_lossy(&text).into_owned());
        }
        _ => {}
    }
}

fn start_server(report: Sender<String>) -> Result<()> {
    let l = TcpListener::bind((Ipv4Addr::LOCALHOST, TEST_PORT))
        .with_context(|| format!("starting the test server on 127.0.0.1:{TEST_PORT} (is another copy running?)"))?;
    thread::spawn(move || {
        for s in l.incoming().flatten() {
            let r = report.clone();
            thread::spawn(move || serve(s, r));
        }
    });
    Ok(())
}

pub struct StreamResult {
    pub lines: Vec<String>,
    pub passed: bool,
    pub stats: Stats,
}

/// Relays connections until the PSP sends its report or `timeout` passes.
pub fn run(link: UsbLink, timeout: Duration) -> Result<StreamResult> {
    let (report_tx, report_rx) = mpsc::channel();
    start_server(report_tx)?;

    // Only the test server's address is relayed.
    let resolve = Box::new(|r: &OpenRequest| {
        (r.ip == [127, 0, 0, 1]).then(|| SocketAddr::from((Ipv4Addr::LOCALHOST, r.port)))
    });
    let relay = Relay::start(link, resolve, None)?;
    let report = report_rx.recv_timeout(timeout);
    // Let the PSP's last CLOSE get its confirmation before the relay stops.
    thread::sleep(Duration::from_millis(500));
    let stats = relay.stats();
    relay.stop();

    Ok(match report {
        Ok(text) => StreamResult {
            passed: text.contains("STREAM TESTS: PASS"),
            lines: text.lines().map(str::to_string).collect(),
            stats,
        },
        Err(_) => StreamResult {
            passed: false,
            lines: vec![format!(
                "No report from the PSP within {} s. Look at the PSP screen and usbtest_log.txt.",
                timeout.as_secs()
            )],
            stats,
        },
    })
}

#[cfg(test)]
mod tests {
    use super::pattern;

    #[test]
    fn pattern_matches_the_psp_formula() {
        // (unsigned char)(pos * 7 + (pos >> 9) + stream * 31 + 1), computed by hand
        assert_eq!(pattern(0, 0), 1);
        assert_eq!(pattern(0, 1), 8);
        assert_eq!(pattern(2, 0), 63);
        assert_eq!(pattern(0, 512), ((512u32 * 7 + 1 + 1) & 0xFF) as u8);
    }
}
