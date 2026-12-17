//! The PC side of usblink's stream channels: each channel a PSP program opens
//! becomes a TCP connection made by this PC (see docs/protocol.md).
//!
//! Independent of USB: frames from the PSP arrive as [`Event::Frame`] on the
//! event queue, frames for the PSP leave through the sink given to
//! [`Bridge::new`] (already encoded, ready for one USB write each).
//!
//! Threads: [`Bridge::run`] owns all channel state. Each connection gets a
//! connect thread, then a reader thread (TCP -> PSP, limited by the PSP's
//! window) and a writer thread (PSP -> TCP), which talk to `run` only through
//! the event queue.

use std::collections::{BTreeMap, HashMap};
use std::io::{ErrorKind, Read, Write};
use std::net::{Shutdown, SocketAddr, TcpStream};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Condvar, Mutex};
use std::thread;
use std::time::Duration;

use crate::frame::{self, Frame, OpenRequest};

/// Where a PSP connection should go, or None to refuse it ([`frame::ERR_UNREACH`]).
pub type Resolver = Box<dyn Fn(&OpenRequest) -> Option<SocketAddr> + Send>;
/// Receives encoded frames for the PSP.
pub type Sink = Box<dyn FnMut(Vec<u8>) + Send>;

/// What happens on one connection, for a [`Tap`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Passing<'a> {
    /// The connection is made.
    Opened,
    /// Bytes the PSP sent, in the order it sent them.
    FromPsp(&'a [u8]),
    /// Bytes for the PSP, in the order they arrived.
    ToPsp(&'a [u8]),
    /// The connection is over (told once or more).
    Closed,
}

/// Reads along with the PSP's connections without changing them: called with the connection's
/// number (never used twice), the port the PSP asked for, and what happened. It runs in the
/// bridge's own thread, so it has to be quick.
pub type Tap = Box<dyn FnMut(u64, u16, Passing) + Send>;

const CONNECT_TIMEOUT: Duration = Duration::from_secs(5);
/// Flush frames for the PSP once this much is batched.
const BATCH: usize = 16 * 1024;

pub enum Event {
    /// A frame from the PSP. Frames that are not stream frames are ignored.
    Frame(Frame),
    /// The USB link ended: every connection is dropped.
    LinkDown,
    Connected { ch: u8, conn: u64, result: Result<TcpStream, i32> },
    TcpData { ch: u8, conn: u64, data: Vec<u8> },
    TcpClosed { ch: u8, conn: u64, reason: i32 },
    /// Ends [`Bridge::run`].
    Stop,
}

#[derive(Debug, Default, Clone)]
pub struct Stats {
    pub opens: u64,
    pub open_failures: u64,
    pub bytes_to_psp: u64,
    pub bytes_from_psp: u64,
    pub protocol_errors: u64,
    /// Connections open right now, by the port the PSP asked for.
    pub open: BTreeMap<u16, u32>,
}

/// PC -> PSP flow control for one channel: bytes the PSP still has room for.
struct Window {
    state: Mutex<(u32, bool)>, // (credit, closed)
    cv: Condvar,
}

impl Window {
    fn new() -> Arc<Self> {
        Arc::new(Self { state: Mutex::new((frame::CH_WINDOW, false)), cv: Condvar::new() })
    }

    fn add(&self, n: u32) {
        let mut g = self.state.lock().unwrap();
        g.0 = g.0.saturating_add(n).min(frame::CH_WINDOW);
        self.cv.notify_all();
    }

    fn close(&self) {
        self.state.lock().unwrap().1 = true;
        self.cv.notify_all();
    }

    /// Waits for credit; returns how many bytes may be read now, or None once closed.
    fn wait(&self) -> Option<usize> {
        let mut g = self.state.lock().unwrap();
        while g.0 == 0 && !g.1 {
            g = self.cv.wait(g).unwrap();
        }
        if g.1 {
            None
        } else {
            Some((g.0 as usize).min(frame::MAX_FRAME))
        }
    }

    fn take(&self, n: usize) {
        let mut g = self.state.lock().unwrap();
        g.0 = g.0.saturating_sub(n as u32);
    }
}

struct Chan {
    conn: u64,
    port: u16,
    open: bool,
    writer: Option<Sender<Vec<u8>>>,
    window: Arc<Window>,
    /// We told the PSP the connection ended (no more DATA from us).
    close_sent: bool,
}

impl Chan {
    fn shut(&mut self) {
        self.window.close();
        self.writer = None; // the writer thread shuts the socket down
    }
}

pub struct Bridge {
    resolve: Resolver,
    sink: Sink,
    out: Vec<u8>,
    chans: HashMap<u8, Chan>,
    next_conn: u64,
    stats: Arc<Mutex<Stats>>,
    tap: Option<Tap>,
}

impl Bridge {
    pub fn new(resolve: Resolver, sink: Sink) -> Self {
        Self { resolve, sink, out: Vec::new(), chans: HashMap::new(), next_conn: 1, stats: Arc::default(), tap: None }
    }

    /// Has `tap` read along with every connection.
    pub fn with_tap(mut self, tap: Tap) -> Self {
        self.tap = Some(tap);
        self
    }

    fn tell(&mut self, conn: u64, port: u16, what: Passing) {
        if let Some(tap) = &mut self.tap {
            tap(conn, port, what);
        }
    }

    /// Live counters, readable while `run` is going.
    pub fn stats(&self) -> Arc<Mutex<Stats>> {
        self.stats.clone()
    }

    /// Handles events until [`Event::Stop`] or until every sender is gone.
    /// `events_tx` is a sender for the same queue, handed to connection threads.
    pub fn run(mut self, events: Receiver<Event>, events_tx: Sender<Event>) {
        while let Ok(ev) = events.recv() {
            if !self.handle(ev, &events_tx) {
                break;
            }
            // Batch whatever else is already queued into fewer USB writes.
            while self.out.len() < BATCH {
                match events.try_recv() {
                    Ok(ev) => {
                        if !self.handle(ev, &events_tx) {
                            self.flush();
                            self.drop_all();
                            self.count_open();
                            return;
                        }
                    }
                    Err(_) => break,
                }
            }
            self.flush();
            self.count_open();
        }
        self.flush();
        self.drop_all();
        self.count_open();
    }

    fn count_open(&self) {
        let mut open = BTreeMap::new();
        for c in self.chans.values().filter(|c| c.open && !c.close_sent) {
            *open.entry(c.port).or_insert(0) += 1;
        }
        let mut st = self.stats.lock().unwrap();
        if st.open != open {
            st.open = open;
        }
    }

    fn flush(&mut self) {
        if !self.out.is_empty() {
            (self.sink)(std::mem::take(&mut self.out));
        }
    }

    fn emit(&mut self, kind: u8, ch: u8, payload: &[u8]) {
        frame::encode_into(&mut self.out, kind, ch, payload).expect("payload fits a frame");
    }

    fn drop_all(&mut self) {
        let chans: Vec<Chan> = self.chans.drain().map(|(_, c)| c).collect();
        for mut c in chans {
            c.shut();
            self.tell(c.conn, c.port, Passing::Closed);
        }
    }

    /// Returns false to stop.
    fn handle(&mut self, ev: Event, events_tx: &Sender<Event>) -> bool {
        match ev {
            Event::Frame(f) => self.on_frame(f, events_tx),
            Event::LinkDown => self.drop_all(),
            Event::Connected { ch, conn, result } => self.on_connected(ch, conn, result, events_tx),
            Event::TcpData { ch, conn, data } => {
                if let Some(port) = self.chans.get(&ch).filter(|c| c.conn == conn && !c.close_sent).map(|c| c.port) {
                    self.stats.lock().unwrap().bytes_to_psp += data.len() as u64;
                    self.tell(conn, port, Passing::ToPsp(&data));
                    self.emit(frame::FRAME_DATA, ch, &data);
                }
            }
            Event::TcpClosed { ch, conn, reason } => {
                let mut closed = None;
                if let Some(c) = self.chans.get_mut(&ch) {
                    if c.conn == conn && !c.close_sent {
                        c.close_sent = true;
                        c.window.close();
                        closed = Some(c.port);
                    }
                }
                if let Some(port) = closed {
                    self.emit(frame::FRAME_CLOSE, ch, &reason.to_le_bytes());
                    self.tell(conn, port, Passing::Closed);
                }
            }
            Event::Stop => return false,
        }
        true
    }

    fn on_frame(&mut self, f: Frame, events_tx: &Sender<Event>) {
        let ch = f.channel;
        let stream_frame = matches!(f.kind, frame::FRAME_OPEN | frame::FRAME_DATA | frame::FRAME_CLOSE | frame::FRAME_CREDIT);
        if !stream_frame {
            return; // replies to the owner's requests, not ours
        }
        if ch == 0 || ch > frame::MAX_CHANNELS {
            self.stats.lock().unwrap().protocol_errors += 1;
            return;
        }
        match f.kind {
            frame::FRAME_OPEN => self.on_open(ch, &f.payload, events_tx),
            frame::FRAME_DATA => match self.chans.get(&ch).filter(|c| c.open).map(|c| (c.conn, c.port)) {
                Some((conn, port)) => {
                    self.stats.lock().unwrap().bytes_from_psp += f.payload.len() as u64;
                    self.tell(conn, port, Passing::FromPsp(&f.payload));
                    if let Some(w) = self.chans.get(&ch).and_then(|c| c.writer.as_ref()) {
                        let _ = w.send(f.payload);
                    }
                }
                None => self.stats.lock().unwrap().protocol_errors += 1,
            },
            frame::FRAME_CREDIT => {
                if let (Some(c), Some(n)) = (self.chans.get(&ch), frame::i32_payload(&f.payload)) {
                    c.window.add(n.max(0) as u32);
                }
            }
            frame::FRAME_CLOSE => {
                if let Some(mut c) = self.chans.remove(&ch) {
                    c.shut();
                    self.tell(c.conn, c.port, Passing::Closed);
                }
                // Always confirmed, known channel or not: the PSP frees the id on this reply.
                self.emit(frame::FRAME_CLOSE | frame::FRAME_REPLY, ch, &[]);
            }
            _ => unreachable!(),
        }
    }

    fn on_open(&mut self, ch: u8, payload: &[u8], events_tx: &Sender<Event>) {
        self.stats.lock().unwrap().opens += 1;
        if let Some(mut old) = self.chans.remove(&ch) {
            // The PSP reused an id without closing it: it has forgotten the old connection.
            self.stats.lock().unwrap().protocol_errors += 1;
            old.shut();
            self.tell(old.conn, old.port, Passing::Closed);
        }
        let req = OpenRequest::parse(payload).filter(|r| r.proto == frame::PROTO_TCP);
        let target = req.as_ref().and_then(|r| (self.resolve)(r));
        let (Some(addr), Some(req)) = (target, req) else {
            self.stats.lock().unwrap().open_failures += 1;
            self.emit(frame::FRAME_OPEN | frame::FRAME_REPLY, ch, &frame::ERR_UNREACH.to_le_bytes());
            return;
        };
        let conn = self.next_conn;
        self.next_conn += 1;
        self.chans.insert(ch, Chan { conn, port: req.port, open: false, writer: None, window: Window::new(), close_sent: false });
        let tx = events_tx.clone();
        thread::spawn(move || {
            let result = TcpStream::connect_timeout(&addr, CONNECT_TIMEOUT)
                .map_err(|e| match e.kind() {
                    ErrorKind::ConnectionRefused => frame::ERR_REFUSED,
                    ErrorKind::TimedOut => frame::ERR_TIMEOUT,
                    _ => frame::ERR_UNREACH,
                })
                .inspect(|s| {
                    let _ = s.set_nodelay(true);
                });
            let _ = tx.send(Event::Connected { ch, conn, result });
        });
    }

    fn on_connected(&mut self, ch: u8, conn: u64, result: Result<TcpStream, i32>, events_tx: &Sender<Event>) {
        let Some(c) = self.chans.get_mut(&ch).filter(|c| c.conn == conn && !c.open) else {
            return; // the PSP gave up on it meanwhile; dropping the stream closes it
        };
        let stream = match result {
            Ok(s) => s,
            Err(code) => {
                self.chans.remove(&ch);
                self.stats.lock().unwrap().open_failures += 1;
                self.emit(frame::FRAME_OPEN | frame::FRAME_REPLY, ch, &code.to_le_bytes());
                return;
            }
        };
        let (Ok(read_half), Ok(write_half)) = (stream.try_clone(), stream.try_clone()) else {
            self.chans.remove(&ch);
            self.emit(frame::FRAME_OPEN | frame::FRAME_REPLY, ch, &frame::ERR_UNREACH.to_le_bytes());
            return;
        };
        let (wtx, wrx) = mpsc::channel::<Vec<u8>>();
        c.open = true;
        c.writer = Some(wtx);
        let window = c.window.clone();
        let port = c.port;
        self.tell(conn, port, Passing::Opened);

        let tx = events_tx.clone();
        thread::spawn(move || tcp_reader(ch, conn, read_half, window, tx));
        let tx = events_tx.clone();
        thread::spawn(move || tcp_writer(ch, conn, write_half, wrx, tx));
        drop(stream);
        self.emit(frame::FRAME_OPEN | frame::FRAME_REPLY, ch, &0i32.to_le_bytes());
    }
}

fn tcp_reader(ch: u8, conn: u64, mut s: TcpStream, window: Arc<Window>, tx: Sender<Event>) {
    let mut buf = vec![0u8; frame::MAX_FRAME];
    loop {
        let Some(allowed) = window.wait() else { return };
        match s.read(&mut buf[..allowed]) {
            Ok(0) => {
                let _ = tx.send(Event::TcpClosed { ch, conn, reason: 0 });
                return;
            }
            Ok(n) => {
                window.take(n);
                if tx.send(Event::TcpData { ch, conn, data: buf[..n].to_vec() }).is_err() {
                    return;
                }
            }
            Err(e) if e.kind() == ErrorKind::Interrupted => continue,
            Err(_) => {
                let _ = tx.send(Event::TcpClosed { ch, conn, reason: frame::ERR_RESET });
                return;
            }
        }
    }
}

fn tcp_writer(ch: u8, conn: u64, mut s: TcpStream, rx: Receiver<Vec<u8>>, tx: Sender<Event>) {
    for data in rx {
        if s.write_all(&data).is_err() {
            let _ = tx.send(Event::TcpClosed { ch, conn, reason: frame::ERR_RESET });
            break;
        }
    }
    // The PSP closed the channel (or writing failed): end the connection both ways.
    let _ = s.shutdown(Shutdown::Both);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::frame::Decoder;
    use std::net::{Ipv4Addr, TcpListener};
    use std::time::Instant;

    /// A fake PSP: sends frames into the bridge and decodes what comes back.
    struct FakePsp {
        events: Sender<Event>,
        out: Receiver<Vec<u8>>,
        decoder: Decoder,
        pending: Vec<Frame>,
    }

    impl FakePsp {
        fn start(resolve: Resolver) -> Self {
            let (etx, erx) = mpsc::channel();
            let (otx, orx) = mpsc::channel();
            let bridge = Bridge::new(resolve, Box::new(move |b| {
                let _ = otx.send(b);
            }));
            let etx2 = etx.clone();
            thread::spawn(move || bridge.run(erx, etx2));
            Self { events: etx, out: orx, decoder: Decoder::new(), pending: Vec::new() }
        }

        fn send(&self, kind: u8, ch: u8, payload: &[u8]) {
            self.events.send(Event::Frame(Frame { kind, channel: ch, payload: payload.to_vec() })).unwrap();
        }

        fn open(&self, ch: u8, port: u16) {
            let req = OpenRequest { proto: frame::PROTO_TCP, port, ip: [127, 0, 0, 1] };
            self.send(frame::FRAME_OPEN, ch, &req.encode());
        }

        /// Next frame for the PSP, waiting up to 5 s.
        fn next(&mut self) -> Frame {
            let deadline = Instant::now() + Duration::from_secs(5);
            loop {
                if !self.pending.is_empty() {
                    return self.pending.remove(0);
                }
                let left = deadline.saturating_duration_since(Instant::now());
                let bytes = self.out.recv_timeout(left).expect("no frame from the bridge");
                let frames = self.decoder.push(&bytes);
                self.pending.extend(frames);
            }
        }

        fn expect(&mut self, kind: u8, ch: u8) -> Frame {
            let f = self.next();
            assert_eq!((f.kind, f.channel), (kind, ch), "unexpected frame {f:?}");
            f
        }

        /// Collects DATA on `ch` until `n` bytes or a CLOSE arrives.
        fn read_data(&mut self, ch: u8, n: usize) -> (Vec<u8>, bool) {
            let mut got = Vec::new();
            while got.len() < n {
                let f = self.next();
                assert_eq!(f.channel, ch);
                match f.kind {
                    frame::FRAME_DATA => got.extend_from_slice(&f.payload),
                    frame::FRAME_CLOSE => return (got, true),
                    k => panic!("unexpected frame type {k:#x}"),
                }
            }
            (got, false)
        }

        /// True if nothing arrives for a while.
        fn quiet(&mut self) -> bool {
            self.pending.is_empty() && self.out.recv_timeout(Duration::from_millis(300)).is_err()
        }
    }

    fn localhost() -> Resolver {
        Box::new(|r: &OpenRequest| {
            (r.ip == [127, 0, 0, 1]).then(|| SocketAddr::from((Ipv4Addr::LOCALHOST, r.port)))
        })
    }

    /// The system picks the ports the tests listen on, and may give a port that one test just
    /// let go to the next test that asks. `refused_and_unreachable` needs its port to stay
    /// closed, so the tests take their ports one at a time.
    static PORTS: std::sync::Mutex<()> = std::sync::Mutex::new(());

    fn listen() -> TcpListener {
        let _turn = PORTS.lock().unwrap_or_else(|e| e.into_inner());
        TcpListener::bind("127.0.0.1:0").unwrap()
    }

    fn echo_server() -> u16 {
        let l = listen();
        let port = l.local_addr().unwrap().port();
        thread::spawn(move || {
            for s in l.incoming() {
                let mut s = s.unwrap();
                thread::spawn(move || {
                    let mut r = s.try_clone().unwrap();
                    let _ = std::io::copy(&mut r, &mut s);
                });
            }
        });
        port
    }

    #[test]
    fn echo_close_and_reuse() {
        let port = echo_server();
        let mut psp = FakePsp::start(localhost());
        psp.open(3, port);
        let r = psp.expect(frame::FRAME_OPEN | frame::FRAME_REPLY, 3);
        assert_eq!(frame::i32_payload(&r.payload), Some(0));

        psp.send(frame::FRAME_DATA, 3, b"hello psp");
        let (data, closed) = psp.read_data(3, 9);
        assert_eq!((data.as_slice(), closed), (&b"hello psp"[..], false));

        psp.send(frame::FRAME_CLOSE, 3, &0i32.to_le_bytes());
        psp.expect(frame::FRAME_CLOSE | frame::FRAME_REPLY, 3);

        // The id is free again.
        psp.open(3, port);
        let r = psp.expect(frame::FRAME_OPEN | frame::FRAME_REPLY, 3);
        assert_eq!(frame::i32_payload(&r.payload), Some(0));
    }

    #[test]
    fn refused_and_unreachable() {
        // Its turn lasts until the refusal is in, so that no other test is given this port.
        let turn = PORTS.lock().unwrap_or_else(|e| e.into_inner());
        let closed_port = {
            let l = TcpListener::bind("127.0.0.1:0").unwrap();
            l.local_addr().unwrap().port()
        };
        let mut psp = FakePsp::start(localhost());
        psp.open(1, closed_port);
        let r = psp.expect(frame::FRAME_OPEN | frame::FRAME_REPLY, 1);
        assert_eq!(frame::i32_payload(&r.payload), Some(frame::ERR_REFUSED));
        drop(turn);

        let req = OpenRequest { proto: frame::PROTO_TCP, port: 80, ip: [10, 1, 2, 3] };
        psp.send(frame::FRAME_OPEN, 2, &req.encode());
        let r = psp.expect(frame::FRAME_OPEN | frame::FRAME_REPLY, 2);
        assert_eq!(frame::i32_payload(&r.payload), Some(frame::ERR_UNREACH));

        // A CLOSE for an unknown channel is still confirmed.
        psp.send(frame::FRAME_CLOSE, 2, &0i32.to_le_bytes());
        psp.expect(frame::FRAME_CLOSE | frame::FRAME_REPLY, 2);
    }

    #[test]
    fn window_limits_data_until_credit() {
        // The server sends 3 windows' worth, then closes.
        let total = 3 * frame::CH_WINDOW as usize;
        let l = listen();
        let port = l.local_addr().unwrap().port();
        thread::spawn(move || {
            let (mut s, _) = l.accept().unwrap();
            let data: Vec<u8> = (0..total).map(|i| (i % 251) as u8).collect();
            s.write_all(&data).unwrap();
        });

        let mut psp = FakePsp::start(localhost());
        psp.open(5, port);
        psp.expect(frame::FRAME_OPEN | frame::FRAME_REPLY, 5);

        let (first, _) = psp.read_data(5, frame::CH_WINDOW as usize);
        assert_eq!(first.len(), frame::CH_WINDOW as usize);
        assert!(psp.quiet(), "the bridge sent beyond the window");

        let mut got = first;
        let mut closed = false;
        while !closed {
            psp.send(frame::FRAME_CREDIT, 5, &(frame::CH_WINDOW as i32).to_le_bytes());
            let (more, c) = psp.read_data(5, frame::CH_WINDOW as usize);
            got.extend(more);
            closed = c;
            if got.len() == total && !closed {
                // The CLOSE follows once the server's end is read.
                psp.send(frame::FRAME_CREDIT, 5, &(frame::CH_WINDOW as i32).to_le_bytes());
                let f = psp.expect(frame::FRAME_CLOSE, 5);
                assert_eq!(frame::i32_payload(&f.payload), Some(0));
                closed = true;
            }
        }
        assert_eq!(got.len(), total);
        assert!(got.iter().enumerate().all(|(i, &b)| b == (i % 251) as u8));
    }

    #[test]
    fn a_tap_reads_along() {
        let port = echo_server();
        let (etx, erx) = mpsc::channel();
        let (otx, orx) = mpsc::channel();
        let (seen_tx, seen) = mpsc::channel::<(u64, u16, String)>();
        let bridge = Bridge::new(localhost(), Box::new(move |b| {
            let _ = otx.send(b);
        }))
        .with_tap(Box::new(move |conn, port, what| {
            let what = match what {
                Passing::Opened => "opened".to_string(),
                Passing::FromPsp(b) => format!("from {}", String::from_utf8_lossy(b)),
                Passing::ToPsp(b) => format!("to {}", String::from_utf8_lossy(b)),
                Passing::Closed => "closed".to_string(),
            };
            let _ = seen_tx.send((conn, port, what));
        }));
        let etx2 = etx.clone();
        thread::spawn(move || bridge.run(erx, etx2));
        let mut psp = FakePsp { events: etx, out: orx, decoder: Decoder::new(), pending: Vec::new() };

        psp.open(4, port);
        psp.expect(frame::FRAME_OPEN | frame::FRAME_REPLY, 4);
        psp.send(frame::FRAME_DATA, 4, b"ping");
        let (data, _) = psp.read_data(4, 4);
        assert_eq!(data, b"ping");
        psp.send(frame::FRAME_CLOSE, 4, &0i32.to_le_bytes());
        psp.expect(frame::FRAME_CLOSE | frame::FRAME_REPLY, 4);

        let next = || seen.recv_timeout(Duration::from_secs(5)).expect("the tap was not told");
        let (conn, p, what) = next();
        assert_eq!((p, what.as_str()), (port, "opened"));
        assert_eq!(next(), (conn, port, "from ping".to_string()));
        assert_eq!(next(), (conn, port, "to ping".to_string()));
        assert_eq!(next(), (conn, port, "closed".to_string()));
    }

    #[test]
    fn link_down_drops_connections() {
        let l = listen();
        let port = l.local_addr().unwrap().port();
        let mut psp = FakePsp::start(localhost());
        psp.open(7, port);
        psp.expect(frame::FRAME_OPEN | frame::FRAME_REPLY, 7);
        let (mut server_side, _) = l.accept().unwrap();
        psp.events.send(Event::LinkDown).unwrap();
        server_side.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
        let mut b = [0u8; 1];
        assert_eq!(server_side.read(&mut b).unwrap(), 0, "connection should end when the link goes down");
    }
}
