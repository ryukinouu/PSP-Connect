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

/// QUIC application close codes.
pub const CLOSE_NORMAL: u32 = 0;
pub const CLOSE_REFUSED: u32 = 1;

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

pub async fn read_hello<R: AsyncRead + Unpin>(r: &mut R) -> io::Result<Hello> {
    let mut head = [0u8; 15];
    r.read_exact(&mut head).await?;
    if &head[..4] != MAGIC {
        return Err(bad("not PSP-Connect"));
    }
    let secret = head[5..15].try_into().unwrap();
    Ok(Hello { version: head[4], secret, name: read_name(r).await? })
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
}
