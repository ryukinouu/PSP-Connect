//! PSP-Connect between PCs. The host's app accepts one encrypted QUIC connection per joiner on
//! one UDP port. Each TCP connection a joiner's PSP (or PPSSPP) opens to the lobby or relay
//! becomes one QUIC stream, which the host connects to its own game server.

pub mod ask;
pub mod code;
pub mod host;
pub mod join;
pub mod tls;
pub mod wire;
