//! USB link frame protocol, version 2. Mirrors `psp/usblink/protocol.h`.
//!
//! Both bulk directions carry a byte stream of frames:
//! `type: u8 (never 0) | channel: u8 | length: u16 LE | payload[length]`.
//! A `0x00` byte where a frame would start is padding. A single USB write must
//! not be a multiple of 64 bytes, so the writer appends one padding byte when
//! it would be (the receiver then always sees a short packet).

pub const PROTO_VERSION: u16 = 2;
pub const MAGIC: u32 = 0x4E4F_4350; // "PCON" little endian
pub const HEADER_LEN: usize = 4;
pub const MAX_FRAME: usize = 8192;

pub const FRAME_HELLO: u8 = 0x01;
pub const FRAME_ECHO: u8 = 0x02;
pub const FRAME_CTRL_LOG: u8 = 0x03;
pub const FRAME_STATS: u8 = 0x04;
/// PC -> PSP: `u8 up`. 1 = the PC relays OPEN requests from now on.
pub const FRAME_BRIDGE: u8 = 0x05;
pub const FRAME_REPLY: u8 = 0x80;

// Stream channels (v2), see docs/protocol.md.
/// PSP -> PC: [`OpenRequest`]. The PC answers `OPEN | REPLY` with an i32 (0 or an `ERR_*`).
pub const FRAME_OPEN: u8 = 0x10;
/// Both ways: stream bytes.
pub const FRAME_DATA: u8 = 0x11;
/// PC -> PSP: i32 reason, the TCP connection ended. PSP -> PC: i32 reason, the program
/// closed the channel; the PC answers `CLOSE | REPLY`, then the id is free.
pub const FRAME_CLOSE: u8 = 0x12;
/// PSP -> PC: u32 bytes the PSP program consumed.
pub const FRAME_CREDIT: u8 = 0x13;

pub const MAX_CHANNELS: u8 = 24;
/// PC -> PSP bytes in flight per channel.
pub const CH_WINDOW: u32 = 8192;
pub const PROTO_TCP: u8 = 1;

pub const ERR_INVAL: i32 = -22;
pub const ERR_RESET: i32 = -104;
pub const ERR_TIMEOUT: i32 = -110;
pub const ERR_REFUSED: i32 = -111;
pub const ERR_UNREACH: i32 = -113;

/// OPEN payload: where the PSP program wants to connect.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct OpenRequest {
    pub proto: u8,
    pub port: u16,
    /// IPv4 address bytes in the order the PSP program gave them (a.b.c.d).
    pub ip: [u8; 4],
}

impl OpenRequest {
    pub const WIRE_LEN: usize = 8;

    pub fn parse(p: &[u8]) -> Option<Self> {
        if p.len() < Self::WIRE_LEN {
            return None;
        }
        Some(Self { proto: p[0], port: u16::from_le_bytes([p[2], p[3]]), ip: [p[4], p[5], p[6], p[7]] })
    }

    pub fn encode(&self) -> [u8; Self::WIRE_LEN] {
        let port = self.port.to_le_bytes();
        [self.proto, 0, port[0], port[1], self.ip[0], self.ip[1], self.ip[2], self.ip[3]]
    }
}

pub fn i32_payload(p: &[u8]) -> Option<i32> {
    Some(i32::from_le_bytes(p.get(0..4)?.try_into().ok()?))
}

/// USB packet granularity the padding rule protects against (covers 64 and 512).
const PACKET_GRANULE: usize = 64;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Frame {
    pub kind: u8,
    pub channel: u8,
    pub payload: Vec<u8>,
}

#[derive(Debug, PartialEq, Eq)]
pub enum FrameError {
    ZeroType,
    TooLong(usize),
}

/// Append one encoded frame to `out`.
pub fn encode_into(out: &mut Vec<u8>, kind: u8, channel: u8, payload: &[u8]) -> Result<(), FrameError> {
    if kind == 0 {
        return Err(FrameError::ZeroType);
    }
    if payload.len() > MAX_FRAME {
        return Err(FrameError::TooLong(payload.len()));
    }
    out.push(kind);
    out.push(channel);
    out.extend_from_slice(&(payload.len() as u16).to_le_bytes());
    out.extend_from_slice(payload);
    Ok(())
}

/// Apply the padding rule to a buffer that is about to be written in one USB transfer.
pub fn pad_for_usb(buf: &mut Vec<u8>) {
    if !buf.is_empty() && buf.len() % PACKET_GRANULE == 0 {
        buf.push(0);
    }
}

/// Incremental decoder for the incoming byte stream.
#[derive(Default)]
pub struct Decoder {
    buf: Vec<u8>,
    pub bad_frames: u64,
}

impl Decoder {
    pub fn new() -> Self {
        Self::default()
    }

    /// Feed received bytes; returns every frame completed by them.
    pub fn push(&mut self, data: &[u8]) -> Vec<Frame> {
        self.buf.extend_from_slice(data);
        let mut frames = Vec::new();
        let mut pos = 0;
        while pos < self.buf.len() {
            if self.buf[pos] == 0 {
                pos += 1;
                continue;
            }
            if self.buf.len() - pos < HEADER_LEN {
                break;
            }
            let len = u16::from_le_bytes([self.buf[pos + 2], self.buf[pos + 3]]) as usize;
            if len > MAX_FRAME {
                // Stream is corrupt; drop everything and resynchronise on the next write.
                self.bad_frames += 1;
                self.buf.clear();
                return frames;
            }
            if self.buf.len() - pos < HEADER_LEN + len {
                break;
            }
            frames.push(Frame {
                kind: self.buf[pos],
                channel: self.buf[pos + 1],
                payload: self.buf[pos + HEADER_LEN..pos + HEADER_LEN + len].to_vec(),
            });
            pos += HEADER_LEN + len;
        }
        self.buf.drain(..pos);
        frames
    }

    pub fn buffered(&self) -> usize {
        self.buf.len()
    }
}

/// HELLO reply sent by the PSP.
#[derive(Debug, Clone)]
pub struct HelloReply {
    pub magic: u32,
    pub proto_version: u16,
    pub mode: u8,
    pub speed: u8,
    pub max_frame: u16,
    pub bcd_device: u16,
    pub build: String,
}

impl HelloReply {
    pub fn parse(p: &[u8]) -> Option<Self> {
        if p.len() < 12 {
            return None;
        }
        let build_raw = &p[12..p.len().min(44)];
        let end = build_raw.iter().position(|&b| b == 0).unwrap_or(build_raw.len());
        Some(Self {
            magic: u32::from_le_bytes(p[0..4].try_into().ok()?),
            proto_version: u16::from_le_bytes([p[4], p[5]]),
            mode: p[6],
            speed: p[7],
            max_frame: u16::from_le_bytes([p[8], p[9]]),
            bcd_device: u16::from_le_bytes([p[10], p[11]]),
            build: String::from_utf8_lossy(&build_raw[..end]).into_owned(),
        })
    }
}

/// STATS reply sent by the PSP.
#[derive(Debug, Clone, Default)]
pub struct StatsReply {
    pub rx_bytes: u32,
    pub tx_bytes: u32,
    pub rx_frames: u32,
    pub tx_frames: u32,
    pub echo_frames: u32,
    pub bad_frames: u32,
    pub attach_count: u32,
    pub detach_count: u32,
    pub last_rx_retcode: i32,
    pub last_tx_retcode: i32,
    pub last_error: i32,
}

impl StatsReply {
    pub fn parse(p: &[u8]) -> Option<Self> {
        if p.len() < 44 {
            return None;
        }
        let u = |i: usize| u32::from_le_bytes(p[i * 4..i * 4 + 4].try_into().unwrap());
        Some(Self {
            rx_bytes: u(0),
            tx_bytes: u(1),
            rx_frames: u(2),
            tx_frames: u(3),
            echo_frames: u(4),
            bad_frames: u(5),
            attach_count: u(6),
            detach_count: u(7),
            last_rx_retcode: u(8) as i32,
            last_tx_retcode: u(9) as i32,
            last_error: u(10) as i32,
        })
    }
}

/// One USB control request the PSP's driver saw.
#[derive(Debug, Clone)]
pub struct CtrlLogEntry {
    pub request_type: u8,
    pub request: u8,
    pub value: u16,
    pub index: u16,
    pub length: u16,
    pub arg1: i32,
    pub arg2: i32,
    pub result: i32,
}

impl CtrlLogEntry {
    pub const WIRE_LEN: usize = 20;

    pub fn meaning(&self) -> &'static str {
        match (self.request_type, self.request) {
            (0x80, 6) => match self.value >> 8 {
                1 => "GET_DESCRIPTOR device",
                2 => "GET_DESCRIPTOR configuration",
                3 if self.value & 0xFF == 0xEE => "GET_DESCRIPTOR MS OS string (0xEE)",
                3 => "GET_DESCRIPTOR string",
                6 => "GET_DESCRIPTOR device qualifier",
                0x0F => "GET_DESCRIPTOR BOS",
                _ => "GET_DESCRIPTOR other",
            },
            (0x00, 5) => "SET_ADDRESS",
            (0x00, 9) => "SET_CONFIGURATION",
            (t, _) if t & 0x60 == 0x40 => "vendor request",
            (t, _) if t & 0x60 == 0x20 => "class request",
            _ => "",
        }
    }
}

/// CTRL_LOG reply: total requests seen and the most recent entries.
pub fn parse_ctrl_log(p: &[u8]) -> Option<(u32, Vec<CtrlLogEntry>)> {
    if p.len() < 8 {
        return None;
    }
    let total = u32::from_le_bytes(p[0..4].try_into().ok()?);
    let count = u32::from_le_bytes(p[4..8].try_into().ok()?) as usize;
    let mut entries = Vec::with_capacity(count);
    for i in 0..count {
        let e = p.get(8 + i * CtrlLogEntry::WIRE_LEN..8 + (i + 1) * CtrlLogEntry::WIRE_LEN)?;
        entries.push(CtrlLogEntry {
            request_type: e[0],
            request: e[1],
            value: u16::from_le_bytes([e[2], e[3]]),
            index: u16::from_le_bytes([e[4], e[5]]),
            length: u16::from_le_bytes([e[6], e[7]]),
            arg1: i32::from_le_bytes(e[8..12].try_into().ok()?),
            arg2: i32::from_le_bytes(e[12..16].try_into().ok()?),
            result: i32::from_le_bytes(e[16..20].try_into().ok()?),
        });
    }
    Some((total, entries))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roundtrip_single_frame() {
        let mut out = Vec::new();
        encode_into(&mut out, FRAME_ECHO, 3, b"hello").unwrap();
        assert_eq!(out, [0x02, 3, 5, 0, b'h', b'e', b'l', b'l', b'o']);
        let mut d = Decoder::new();
        let frames = d.push(&out);
        assert_eq!(frames, vec![Frame { kind: FRAME_ECHO, channel: 3, payload: b"hello".to_vec() }]);
        assert_eq!(d.buffered(), 0);
    }

    #[test]
    fn frames_split_across_writes_and_padding() {
        let mut out = Vec::new();
        encode_into(&mut out, FRAME_ECHO, 0, &[7u8; 100]).unwrap();
        out.push(0); // padding between frames
        encode_into(&mut out, FRAME_STATS, 1, &[]).unwrap();
        let mut d = Decoder::new();
        let mut got = Vec::new();
        for chunk in out.chunks(7) {
            got.extend(d.push(chunk));
        }
        assert_eq!(got.len(), 2);
        assert_eq!(got[0].payload, vec![7u8; 100]);
        assert_eq!(got[1].kind, FRAME_STATS);
        assert_eq!(got[1].channel, 1);
    }

    #[test]
    fn padding_rule() {
        let mut b = vec![1u8; 64];
        pad_for_usb(&mut b);
        assert_eq!(b.len(), 65);
        let mut b = vec![1u8; 512];
        pad_for_usb(&mut b);
        assert_eq!(b.len(), 513);
        let mut b = vec![1u8; 65];
        pad_for_usb(&mut b);
        assert_eq!(b.len(), 65);
    }

    #[test]
    fn rejects_bad_frames() {
        let mut out = Vec::new();
        assert_eq!(encode_into(&mut out, 0, 0, b""), Err(FrameError::ZeroType));
        assert_eq!(encode_into(&mut out, 1, 0, &vec![0u8; MAX_FRAME + 1]), Err(FrameError::TooLong(MAX_FRAME + 1)));
        let mut d = Decoder::new();
        let frames = d.push(&[0x02, 0, 0xFF, 0xFF]); // length 65535 > MAX_FRAME
        assert!(frames.is_empty());
        assert_eq!(d.bad_frames, 1);
    }

    #[test]
    fn parses_replies() {
        let mut p = Vec::new();
        p.extend_from_slice(&MAGIC.to_le_bytes());
        p.extend_from_slice(&1u16.to_le_bytes());
        p.push(1);
        p.push(2);
        p.extend_from_slice(&8192u16.to_le_bytes());
        p.extend_from_slice(&0x0100u16.to_le_bytes());
        let mut build = [0u8; 32];
        build[..7].copy_from_slice(b"usblink");
        p.extend_from_slice(&build);
        let h = HelloReply::parse(&p).unwrap();
        assert_eq!(h.magic, MAGIC);
        assert_eq!(h.speed, 2);
        assert_eq!(h.build, "usblink");

        let mut c = Vec::new();
        c.extend_from_slice(&5u32.to_le_bytes());
        c.extend_from_slice(&1u32.to_le_bytes());
        c.extend_from_slice(&[0x80, 6, 0xEE, 0x03, 0, 0, 0x12, 0]);
        c.extend_from_slice(&[0u8; 12]);
        let (total, entries) = parse_ctrl_log(&c).unwrap();
        assert_eq!(total, 5);
        assert_eq!(entries[0].meaning(), "GET_DESCRIPTOR MS OS string (0xEE)");
    }
}
