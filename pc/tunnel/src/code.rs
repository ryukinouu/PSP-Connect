//! The join code the host sends to a friend: where the host is (IPv4 and/or IPv6 address, UDP
//! port), the host key's fingerprint (the joiner accepts no other host) and the room secret (the
//! host accepts no one without it). Text: `PSPC-` and Crockford base32 in groups of five.

use std::net::{Ipv4Addr, Ipv6Addr, SocketAddr};

use anyhow::{bail, Result};

const VERSION: u8 = 1;
const PREFIX: &str = "PSPC";
const ALPHABET: &[u8; 32] = b"0123456789ABCDEFGHJKMNPQRSTVWXYZ";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JoinCode {
    pub v4: Option<Ipv4Addr>,
    pub v6: Option<Ipv6Addr>,
    pub port: u16,
    /// First 16 bytes of the SHA-256 of the host's certificate.
    pub fingerprint: [u8; 16],
    pub secret: [u8; 10],
}

/// CRC-16/CCITT-FALSE: catches a code cut short or mistyped.
fn crc16(data: &[u8]) -> u16 {
    let mut crc: u16 = 0xFFFF;
    for &b in data {
        crc ^= (b as u16) << 8;
        for _ in 0..8 {
            crc = if crc & 0x8000 != 0 { (crc << 1) ^ 0x1021 } else { crc << 1 };
        }
    }
    crc
}

fn base32(bytes: &[u8]) -> String {
    let (mut out, mut acc, mut bits) = (String::new(), 0u32, 0);
    for &b in bytes {
        acc = (acc << 8) | b as u32;
        bits += 8;
        while bits >= 5 {
            bits -= 5;
            out.push(ALPHABET[((acc >> bits) & 31) as usize] as char);
        }
    }
    if bits > 0 {
        out.push(ALPHABET[((acc << (5 - bits)) & 31) as usize] as char);
    }
    out
}

fn unbase32(text: &str) -> Result<Vec<u8>> {
    let (mut out, mut acc, mut bits) = (Vec::new(), 0u32, 0);
    for c in text.chars() {
        let c = match c.to_ascii_uppercase() {
            'O' => '0',
            'I' | 'L' => '1',
            c => c,
        };
        let Some(v) = ALPHABET.iter().position(|&a| a as char == c) else { bail!("'{c}' is not part of a join code") };
        acc = (acc << 5) | v as u32;
        bits += 5;
        if bits >= 8 {
            bits -= 8;
            out.push((acc >> bits) as u8);
        }
    }
    Ok(out)
}

impl JoinCode {
    /// The addresses to try, IPv6 first.
    pub fn addrs(&self) -> Vec<SocketAddr> {
        let mut a = Vec::new();
        if let Some(ip) = self.v6 {
            a.push(SocketAddr::from((ip, self.port)));
        }
        if let Some(ip) = self.v4 {
            a.push(SocketAddr::from((ip, self.port)));
        }
        a
    }

    pub fn to_text(&self) -> String {
        let mut b = vec![VERSION, self.v4.is_some() as u8 | (self.v6.is_some() as u8) << 1];
        if let Some(ip) = self.v4 {
            b.extend_from_slice(&ip.octets());
        }
        if let Some(ip) = self.v6 {
            b.extend_from_slice(&ip.octets());
        }
        b.extend_from_slice(&self.port.to_be_bytes());
        b.extend_from_slice(&self.fingerprint);
        b.extend_from_slice(&self.secret);
        let crc = crc16(&b);
        b.extend_from_slice(&crc.to_be_bytes());
        let body = base32(&b);
        let groups: Vec<&str> = body.as_bytes().chunks(5).map(|c| std::str::from_utf8(c).unwrap()).collect();
        format!("{PREFIX}-{}", groups.join("-"))
    }

    /// Reads a code as pasted: spaces, dashes and letter case do not matter.
    pub fn parse(text: &str) -> Result<JoinCode> {
        let cleaned: String = text.chars().filter(|c| !c.is_whitespace() && *c != '-').collect();
        let Some(body) = cleaned.get(..PREFIX.len()).filter(|p| p.eq_ignore_ascii_case(PREFIX)).map(|_| &cleaned[PREFIX.len()..]) else {
            bail!("this is not a PSP-Connect join code (it starts with {PREFIX}-)");
        };
        let b = unbase32(body)?;
        if b.len() < 4 || crc16(&b[..b.len() - 2]).to_be_bytes() != b[b.len() - 2..] {
            bail!("the join code is incomplete or mistyped: copy it again");
        }
        let b = &b[..b.len() - 2];
        if b[0] != VERSION {
            bail!("this join code is from another version of PSP-Connect");
        }
        let (has_v4, has_v6) = (b[1] & 1 != 0, b[1] & 2 != 0);
        let need = 2 + if has_v4 { 4 } else { 0 } + if has_v6 { 16 } else { 0 } + 2 + 16 + 10;
        if b.len() != need || !(has_v4 || has_v6) {
            bail!("the join code is incomplete or mistyped: copy it again");
        }
        let mut at = 2;
        let mut take = |n: usize| {
            let s = &b[at..at + n];
            at += n;
            s
        };
        let v4 = has_v4.then(|| Ipv4Addr::from(<[u8; 4]>::try_from(take(4)).unwrap()));
        let v6 = has_v6.then(|| Ipv6Addr::from(<[u8; 16]>::try_from(take(16)).unwrap()));
        let port = u16::from_be_bytes(take(2).try_into().unwrap());
        let fingerprint = take(16).try_into().unwrap();
        let secret = take(10).try_into().unwrap();
        Ok(JoinCode { v4, v6, port, fingerprint, secret })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample(v4: bool, v6: bool) -> JoinCode {
        JoinCode {
            v4: v4.then(|| Ipv4Addr::new(203, 0, 113, 7)),
            v6: v6.then(|| "2001:db8::1234".parse().unwrap()),
            port: 27320,
            fingerprint: [7; 16],
            secret: [0xA5; 10],
        }
    }

    #[test]
    fn round_trips_and_reads_sloppy_pastes() {
        for (v4, v6) in [(true, false), (false, true), (true, true)] {
            let c = sample(v4, v6);
            let text = c.to_text();
            assert!(text.starts_with("PSPC-"));
            assert_eq!(JoinCode::parse(&text).unwrap(), c);
            let sloppy = format!("  {} \n", text.to_lowercase().replace('-', " ").replace('0', "o"));
            assert_eq!(JoinCode::parse(&sloppy).unwrap(), c);
        }
        let both = sample(true, true);
        assert_eq!(both.addrs()[0], "[2001:db8::1234]:27320".parse().unwrap());
        assert_eq!(both.addrs()[1], "203.0.113.7:27320".parse().unwrap());
    }

    #[test]
    fn rejects_cut_or_changed_codes() {
        let text = sample(true, false).to_text();
        assert!(JoinCode::parse(&text[..text.len() - 3]).is_err());
        let mut changed = text.clone().into_bytes();
        let i = changed.len() - 8;
        changed[i] = if changed[i] == b'A' { b'B' } else { b'A' };
        assert!(JoinCode::parse(std::str::from_utf8(&changed).unwrap()).is_err());
        assert!(JoinCode::parse("hello").is_err());
        assert!(JoinCode::parse("PSPC-U!").is_err());
    }
}
