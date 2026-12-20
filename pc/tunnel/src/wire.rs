//! What the two apps say on top of QUIC. The joiner opens every stream.
//!
//! First stream, the hello:
//!   joiner -> host: "PSPC", version (u8), the room secret (10 bytes), name length (u8), name (UTF-8)
//!   host -> joiner: status (u8: OK, WRONG_SECRET, FULL), name length (u8), host name
//! It stays open while the joiner is there.
//!
//! Every other stream is one TCP connection from the joiner's PSP: the joiner writes the port the
//! PSP asked for (u16, big-endian), then both sides copy bytes until each side finishes.

use std::io;

use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};

pub const MAGIC: &[u8; 4] = b"PSPC";
pub const VERSION: u8 = 1;

pub const OK: u8 = 0;
pub const WRONG_SECRET: u8 = 1;
pub const FULL: u8 = 2;
pub const WRONG_VERSION: u8 = 3;
/// The host removed this PC from its room.
pub const REMOVED: u8 = 4;
/// The answer to a finder: the room is not listed (or takes no one now).
pub const NOT_LISTED: u8 = 5;

/// A finder asks a host about its room: these four bytes, then the version.
pub const INFO_MAGIC: &[u8; 4] = b"PSPI";
/// The most an answer about a room carries besides its counts.
pub const LISTING_MAX: usize = 1024;

/// QUIC application close codes.
pub const CLOSE_NORMAL: u32 = 0;
pub const CLOSE_REFUSED: u32 = 1;
/// The host removed this PC: it does not try again.
pub const CLOSE_REMOVED: u32 = 2;

pub struct Hello {
    pub version: u8,
    pub secret: [u8; 10],
    pub name: String,
}

fn short(name: &str) -> &[u8] {
    let mut end = name.len().min(64);
    while !name.is_char_boundary(end) {
        end -= 1;
    }
    &name.as_bytes()[..end]
}

fn bad(what: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, what.to_string())
}

pub async fn write_hello<W: AsyncWrite + Unpin>(w: &mut W, secret: &[u8; 10], name: &str) -> io::Result<()> {
    let name = short(name);
    let mut b = Vec::with_capacity(16 + name.len());
    b.extend_from_slice(MAGIC);
    b.push(VERSION);
    b.extend_from_slice(secret);
    b.push(name.len() as u8);
    b.extend_from_slice(name);
    w.write_all(&b).await
}

async fn read_name<R: AsyncRead + Unpin>(r: &mut R) -> io::Result<String> {
    let len = r.read_u8().await? as usize;
    let mut name = vec![0; len];
    r.read_exact(&mut name).await?;
    Ok(String::from_utf8_lossy(&name).into_owned())
}

/// What a PC that connects to a host asks for first.
pub enum Ask {
    /// To join the room.
    Join(Hello),
    /// What the room is, for a finder: who hosts, the game, how many play (the version it speaks).
    Info(u8),
}

pub async fn read_ask<R: AsyncRead + Unpin>(r: &mut R) -> io::Result<Ask> {
    let mut magic = [0u8; 4];
    r.read_exact(&mut magic).await?;
    if &magic == INFO_MAGIC {
        return Ok(Ask::Info(r.read_u8().await?));
    }
    if &magic != MAGIC {
        return Err(bad("not PSP-Connect"));
    }
    let mut rest = [0u8; 11];
    r.read_exact(&mut rest).await?;
    let secret = rest[1..].try_into().unwrap();
    Ok(Ask::Join(Hello { version: rest[0], secret, name: read_name(r).await? }))
}

pub async fn read_hello<R: AsyncRead + Unpin>(r: &mut R) -> io::Result<Hello> {
    match read_ask(r).await? {
        Ask::Join(hello) => Ok(hello),
        Ask::Info(_) => Err(bad("not a hello")),
    }
}

pub async fn write_info_ask<W: AsyncWrite + Unpin>(w: &mut W) -> io::Result<()> {
    let mut b = INFO_MAGIC.to_vec();
    b.push(VERSION);
    w.write_all(&b).await
}

/// A listed room, as its host tells a finder.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Room {
    /// PCs in the room, the host's included.
    pub players: u8,
    /// The most PCs it takes, the host's included.
    pub max: u8,
    /// What the host's app put in the listing (PSP-Connect writes JSON: name, game, join code).
    pub listing: Vec<u8>,
}

/// The answer about a room: OK and the room, or NOT_LISTED and nothing.
pub async fn write_room<W: AsyncWrite + Unpin>(w: &mut W, room: Option<&Room>) -> io::Result<()> {
    let Some(room) = room.filter(|r| r.listing.len() <= LISTING_MAX) else {
        return w.write_all(&[NOT_LISTED]).await;
    };
    let mut b = vec![OK, room.players, room.max];
    b.extend_from_slice(&(room.listing.len() as u16).to_be_bytes());
    b.extend_from_slice(&room.listing);
    w.write_all(&b).await
}

pub async fn read_room<R: AsyncRead + Unpin>(r: &mut R) -> io::Result<Option<Room>> {
    if r.read_u8().await? != OK {
        return Ok(None);
    }
    let (players, max) = (r.read_u8().await?, r.read_u8().await?);
    let len = r.read_u16().await? as usize;
    if len > LISTING_MAX {
        return Err(bad("listing too long"));
    }
    let mut listing = vec![0; len];
    r.read_exact(&mut listing).await?;
    Ok(Some(Room { players, max, listing }))
}

pub async fn write_reply<W: AsyncWrite + Unpin>(w: &mut W, status: u8, name: &str) -> io::Result<()> {
    let name = short(name);
    let mut b = vec![status, name.len() as u8];
    b.extend_from_slice(name);
    w.write_all(&b).await
}

pub async fn read_reply<R: AsyncRead + Unpin>(r: &mut R) -> io::Result<(u8, String)> {
    let status = r.read_u8().await?;
    Ok((status, read_name(r).await?))
}

pub async fn write_open<W: AsyncWrite + Unpin>(w: &mut W, port: u16) -> io::Result<()> {
    w.write_all(&port.to_be_bytes()).await
}

pub async fn read_open<R: AsyncRead + Unpin>(r: &mut R) -> io::Result<u16> {
    r.read_u16().await
}

/// Copies a TCP connection and a QUIC stream both ways until both sides have finished (or
/// either fails: then both are dropped, which closes the TCP connection and resets the stream).
pub async fn pipe(tcp: tokio::net::TcpStream, mut send: quinn::SendStream, mut recv: quinn::RecvStream) -> io::Result<()> {
    let _ = tcp.set_nodelay(true);
    let (mut tr, mut tw) = tcp.into_split();
    let up = async {
        tokio::io::copy(&mut tr, &mut send).await?;
        send.finish().map_err(|e| io::Error::new(io::ErrorKind::BrokenPipe, e))?;
        io::Result::Ok(())
    };
    let down = async {
        tokio::io::copy(&mut recv, &mut tw).await?;
        tw.shutdown().await?;
        io::Result::Ok(())
    };
    tokio::try_join!(up, down).map(|_| ())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn hello_reply_and_open_round_trip() {
        let (mut a, mut b) = tokio::io::duplex(1024);
        write_hello(&mut a, &[9; 10], "Mahir's PC").await.unwrap();
        let h = read_hello(&mut b).await.unwrap();
        assert_eq!((h.version, h.secret, h.name.as_str()), (VERSION, [9; 10], "Mahir's PC"));
        write_reply(&mut b, FULL, "host").await.unwrap();
        assert_eq!(read_reply(&mut a).await.unwrap(), (FULL, "host".to_string()));
        write_open(&mut a, 27313).await.unwrap();
        assert_eq!(read_open(&mut b).await.unwrap(), 27313);
        // Long names are cut on a character boundary.
        write_hello(&mut a, &[0; 10], &"\u{00E9}".repeat(40)).await.unwrap();
        assert_eq!(read_hello(&mut b).await.unwrap().name, "\u{00E9}".repeat(32));
        a.write_all(b"HTTP/1.1 200 OK").await.unwrap();
        assert!(read_hello(&mut b).await.is_err());
    }

    #[tokio::test]
    async fn a_finder_asks_about_a_room() {
        let (mut a, mut b) = tokio::io::duplex(4096);
        write_info_ask(&mut a).await.unwrap();
        assert!(matches!(read_ask(&mut b).await.unwrap(), Ask::Info(VERSION)));
        let room = Room { players: 2, max: 16, listing: br#"{"v":1}"#.to_vec() };
        write_room(&mut b, Some(&room)).await.unwrap();
        assert_eq!(read_room(&mut a).await.unwrap(), Some(room));
        write_room(&mut b, None).await.unwrap();
        assert_eq!(read_room(&mut a).await.unwrap(), None);
        // A listing too long is not sent.
        write_room(&mut b, Some(&Room { players: 1, max: 2, listing: vec![b'x'; LISTING_MAX + 1] })).await.unwrap();
        assert_eq!(read_room(&mut a).await.unwrap(), None);
        // A hello is still a hello.
        write_hello(&mut a, &[1; 10], "PC").await.unwrap();
        assert!(matches!(read_ask(&mut b).await.unwrap(), Ask::Join(h) if h.secret == [1; 10] && h.name == "PC"));
    }
}
