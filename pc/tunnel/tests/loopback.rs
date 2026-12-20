//! Host and joiners on this machine (127.0.0.1), with an echo server standing in for the game server.

use std::io::{Read, Write};
use std::net::{Ipv4Addr, Shutdown, SocketAddr, TcpListener, TcpStream};
use std::sync::Arc;
use std::time::{Duration, Instant};

use pspconnect_tunnel::ask::ask_all;
use pspconnect_tunnel::code::JoinCode;
use pspconnect_tunnel::host::{new_secret, Host, HostConfig, HostEvent, RoomControls};
use pspconnect_tunnel::join::{Join, JoinConfig, JoinState};
use pspconnect_tunnel::tls::Identity;

const LOBBY: u16 = 27312;

fn echo_server() -> SocketAddr {
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = l.local_addr().unwrap();
    std::thread::spawn(move || {
        for s in l.incoming().flatten() {
            std::thread::spawn(move || {
                let mut s = s;
                let mut buf = [0u8; 4096];
                loop {
                    match s.read(&mut buf) {
                        Ok(0) | Err(_) => break,
                        Ok(n) => {
                            if s.write_all(&buf[..n]).is_err() {
                                break;
                            }
                        }
                    }
                }
                let _ = s.shutdown(Shutdown::Both);
            });
        }
    });
    addr
}

fn host(identity: &Identity, secret: [u8; 10]) -> Host {
    host_with(identity, secret, Arc::new(RoomControls::default()))
}

fn host_with(identity: &Identity, secret: [u8; 10], controls: Arc<RoomControls>) -> Host {
    Host::start(HostConfig {
        listen: vec!["127.0.0.1:0".parse().unwrap()],
        identity: identity.clone(),
        secret,
        name: "Host PC".into(),
        targets: vec![(LOBBY, echo_server())],
        max_peers: 8,
        controls,
    })
    .unwrap()
}

fn join(code: JoinCode, name: &str, port: u16) -> Join {
    Join::start(JoinConfig { code, name: name.into(), forwards: vec![(port, "127.0.0.1:0".parse().unwrap())] }).unwrap()
}

fn code(host: &Host, fingerprint: [u8; 16], secret: [u8; 10]) -> JoinCode {
    JoinCode { v4: Some(Ipv4Addr::LOCALHOST), v6: None, port: host.port(), fingerprint, secret }
}

fn wait_for(join: &Join, ok: impl Fn(&JoinState) -> bool) -> JoinState {
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let st = join.state();
        if ok(&st) || Instant::now() > deadline {
            return st;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
}

#[test]
fn joiner_reaches_the_game_server_through_the_host() {
    let id = Identity::generate().unwrap();
    let secret = new_secret().unwrap();
    let host = host(&id, secret);
    let j = join(code(&host, id.fingerprint(), secret), "Friend PC", LOBBY);
    let st = wait_for(&j, |s| matches!(s, JoinState::Connected { .. }));
    assert!(matches!(&st, JoinState::Connected { host, .. } if host == "Host PC"), "{st:?}");

    // A connection to the local port is carried to the echo server and back, with half-close.
    let mut s = TcpStream::connect(j.local_addr(LOBBY).unwrap()).unwrap();
    s.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
    let data: Vec<u8> = (0..200_000u32).map(|i| (i * 7) as u8).collect();
    let mut reader = s.try_clone().unwrap();
    let expect = data.clone();
    let check = std::thread::spawn(move || {
        let mut got = Vec::new();
        reader.read_to_end(&mut got).unwrap();
        assert_eq!(got, expect);
    });
    s.write_all(&data).unwrap();
    s.shutdown(Shutdown::Write).unwrap();
    check.join().unwrap();

    // Several connections at once.
    let mut conns: Vec<TcpStream> = (0..10).map(|_| TcpStream::connect(j.local_addr(LOBBY).unwrap()).unwrap()).collect();
    for (i, c) in conns.iter_mut().enumerate() {
        c.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
        c.write_all(&[i as u8; 3]).unwrap();
    }
    for (i, c) in conns.iter_mut().enumerate() {
        let mut b = [0u8; 3];
        c.read_exact(&mut b).unwrap();
        assert_eq!(b, [i as u8; 3]);
    }

    let peers = host.peers();
    assert_eq!(peers.len(), 1);
    assert_eq!(peers[0].name, "Friend PC");
    assert_eq!(host.take_events(), vec![HostEvent::Joined("Friend PC".into())]);

    // The host leaves: the joiner notices at once and keeps trying.
    host.stop();
    let st = wait_for(&j, |s| matches!(s, JoinState::Retrying(_)));
    assert!(matches!(&st, JoinState::Retrying(why) if why.contains("stopped hosting")), "{st:?}");
}

#[test]
fn wrong_secret_is_refused_and_not_retried() {
    let id = Identity::generate().unwrap();
    let host = host(&id, [1; 10]);
    let j = join(code(&host, id.fingerprint(), [2; 10]), "Stranger", LOBBY);
    let st = wait_for(&j, |s| matches!(s, JoinState::Refused(_)));
    assert!(matches!(&st, JoinState::Refused(why) if why.contains("new one")), "{st:?}");
    assert!(host.peers().is_empty());
    assert!(matches!(host.take_events().as_slice(), [HostEvent::Refused(_)]));
}

#[test]
fn another_host_key_is_not_trusted() {
    let id = Identity::generate().unwrap();
    let other = Identity::generate().unwrap();
    let host = host(&id, [1; 10]);
    let j = join(code(&host, other.fingerprint(), [1; 10]), "Friend PC", LOBBY);
    let st = wait_for(&j, |s| matches!(s, JoinState::Retrying(_)));
    assert!(matches!(&st, JoinState::Retrying(why) if why.contains("not the host")), "{st:?}");
    assert!(host.peers().is_empty());
}

#[test]
fn ports_the_host_does_not_forward_are_closed() {
    let id = Identity::generate().unwrap();
    let host = host(&id, [1; 10]);
    let j = join(code(&host, id.fingerprint(), [1; 10]), "Friend PC", 80);
    wait_for(&j, |s| matches!(s, JoinState::Connected { .. }));
    let mut s = TcpStream::connect(j.local_addr(80).unwrap()).unwrap();
    s.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
    let _ = s.write_all(b"GET / HTTP/1.0\r\n\r\n");
    let mut b = [0u8; 16];
    // Closed (0 bytes) or reset: either way nothing comes back.
    assert!(matches!(s.read(&mut b), Ok(0) | Err(_)));
}

#[test]
fn identity_survives_a_file_round_trip() {
    let id = Identity::generate().unwrap();
    let back = Identity::from_bytes(&id.to_bytes()).unwrap();
    assert_eq!(back.fingerprint(), id.fingerprint());
    assert!(Identity::from_bytes(&[1, 2, 3]).is_err());
}

#[test]
fn a_finder_hears_about_a_listed_room_only() {
    let identity = Identity::generate().unwrap();
    let secret = new_secret().unwrap();
    let controls = Arc::new(RoomControls::default());
    let h = host_with(&identity, secret, controls.clone());
    let addr: SocketAddr = ([127, 0, 0, 1], h.port()).into();
    let wait = Duration::from_secs(5);
    // Not listed: no answer, and the host still takes joiners.
    assert!(ask_all(&[addr], wait).is_empty());
    controls.set_listing(Some(b"{\"name\":\"Ana\"}".to_vec()));
    let a = join(code(&h, identity.fingerprint(), secret), "Ben", LOBBY);
    wait_for(&a, |s| matches!(s, JoinState::Connected { .. }));
    let answers = ask_all(&[addr, "127.0.0.1:9".parse().unwrap()], wait);
    assert_eq!(answers.len(), 1, "{answers:?}");
    let room = &answers[0];
    assert_eq!((room.addr, room.fingerprint), (addr, identity.fingerprint()));
    assert_eq!((room.room.players, room.room.max, room.room.listing.as_slice()), (2, 9, &b"{\"name\":\"Ana\"}"[..]));
    // Locked: finders hear nothing, and joiners are turned away as from a full game.
    controls.set_locked(true);
    assert!(ask_all(&[addr], wait).is_empty());
    let b = join(code(&h, identity.fingerprint(), secret), "Cai", LOBBY);
    wait_for(&b, |s| matches!(s, JoinState::Retrying(why) if why.contains("full")));
    b.stop();
    controls.set_locked(false);
    controls.set_listing(None);
    assert!(ask_all(&[addr], wait).is_empty());
    a.stop();
    h.stop();
}

#[test]
fn a_removed_player_is_out_and_stays_out() {
    let identity = Identity::generate().unwrap();
    let secret = new_secret().unwrap();
    let controls = Arc::new(RoomControls::default());
    let h = host_with(&identity, secret, controls.clone());
    let a = join(code(&h, identity.fingerprint(), secret), "Ben", LOBBY);
    wait_for(&a, |s| matches!(s, JoinState::Connected { .. }));
    controls.remove("Ben");
    let s = wait_for(&a, |s| matches!(s, JoinState::Refused(_)));
    assert!(matches!(&s, JoinState::Refused(why) if why.contains("removed you")), "{s:?}");
    a.stop();
    // The same PC cannot come back, not even after the host starts again.
    h.stop();
    let h = host_with(&identity, secret, controls);
    let again = join(code(&h, identity.fingerprint(), secret), "Ben", LOBBY);
    let s = wait_for(&again, |s| matches!(s, JoinState::Refused(_)));
    assert!(matches!(&s, JoinState::Refused(why) if why.contains("removed you")), "{s:?}");
    again.stop();
    h.stop();
}
