//! The host's identity (a self-signed certificate, made once and kept) and the joiner's check
//! that it talks to the host in the join code (the certificate's fingerprint), with no
//! certificate authority involved. TLS 1.3 inside QUIC encrypts everything.

use std::sync::Arc;
use std::time::Duration;

use anyhow::{bail, Context, Result};
use quinn::crypto::rustls::{QuicClientConfig, QuicServerConfig};
use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use rustls::crypto::CryptoProvider;
use rustls::pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer, ServerName, UnixTime};
use rustls::{DigitallySignedStruct, SignatureScheme};

/// The TLS application protocol name: both sides must speak this version of PSP-Connect's.
pub const ALPN: &[u8] = b"pspconnect/1";
/// The name in the host's certificate (the joiner checks the fingerprint, not the name).
pub const SERVER_NAME: &str = "pspconnect";

/// ring rather than aws-lc-rs (rustls' default): it cross-compiles to Windows with MinGW alone.
/// (rustls marks it deprecated only because it has no post-quantum key exchange.)
#[allow(deprecated)]
fn provider() -> Arc<CryptoProvider> {
    Arc::new(rustls::crypto::ring::default_provider())
}

/// First 16 bytes of the SHA-256 of a certificate.
pub fn fingerprint(cert_der: &[u8]) -> [u8; 16] {
    let d = ring::digest::digest(&ring::digest::SHA256, cert_der);
    d.as_ref()[..16].try_into().unwrap()
}

/// The host's certificate and key.
#[derive(Clone)]
pub struct Identity {
    pub cert_der: Vec<u8>,
    pub key_der: Vec<u8>,
}

impl Identity {
    pub fn generate() -> Result<Identity> {
        let ck = rcgen::generate_simple_self_signed(vec![SERVER_NAME.to_string()])?;
        Ok(Identity { cert_der: ck.cert.der().to_vec(), key_der: ck.signing_key.serialize_der() })
    }

    pub fn fingerprint(&self) -> [u8; 16] {
        fingerprint(&self.cert_der)
    }

    /// For keeping in a file: lengths, then the certificate and the key.
    pub fn to_bytes(&self) -> Vec<u8> {
        let mut b = Vec::new();
        b.extend_from_slice(&(self.cert_der.len() as u32).to_le_bytes());
        b.extend_from_slice(&self.cert_der);
        b.extend_from_slice(&(self.key_der.len() as u32).to_le_bytes());
        b.extend_from_slice(&self.key_der);
        b
    }

    pub fn from_bytes(b: &[u8]) -> Result<Identity> {
        let mut at = 0;
        let mut part = || -> Result<Vec<u8>> {
            let len = u32::from_le_bytes(b.get(at..at + 4).context("identity file too short")?.try_into()?) as usize;
            let v = b.get(at + 4..at + 4 + len).context("identity file too short")?.to_vec();
            at += 4 + len;
            Ok(v)
        };
        let cert_der = part()?;
        let key_der = part()?;
        Ok(Identity { cert_der, key_der })
    }
}

fn transport() -> Arc<quinn::TransportConfig> {
    let mut t = quinn::TransportConfig::default();
    // Keeps routers' UDP mappings open and notices a vanished peer within 20 s.
    t.keep_alive_interval(Some(Duration::from_secs(4)));
    t.max_idle_timeout(Some(Duration::from_secs(20).try_into().unwrap()));
    t.max_concurrent_bidi_streams(256u32.into());
    Arc::new(t)
}

pub fn server_config(id: &Identity) -> Result<quinn::ServerConfig> {
    let mut tls = rustls::ServerConfig::builder_with_provider(provider())
        .with_protocol_versions(&[&rustls::version::TLS13])?
        .with_no_client_auth()
        .with_single_cert(
            vec![CertificateDer::from(id.cert_der.clone())],
            PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(id.key_der.clone())),
        )?;
    tls.alpn_protocols = vec![ALPN.to_vec()];
    let mut cfg = quinn::ServerConfig::with_crypto(Arc::new(QuicServerConfig::try_from(tls)?));
    cfg.transport_config(transport());
    Ok(cfg)
}

pub fn client_config(fingerprint: [u8; 16]) -> Result<quinn::ClientConfig> {
    pinned_config(Some(fingerprint))
}

/// For a finder, which knows only a host's address: any certificate is taken (its signature is
/// still checked), and the room's answer must then name the one the host showed.
pub fn finder_config() -> Result<quinn::ClientConfig> {
    pinned_config(None)
}

fn pinned_config(fingerprint: Option<[u8; 16]>) -> Result<quinn::ClientConfig> {
    let provider = provider();
    let mut tls = rustls::ClientConfig::builder_with_provider(provider.clone())
        .with_protocol_versions(&[&rustls::version::TLS13])?
        .dangerous()
        .with_custom_certificate_verifier(Arc::new(Pinned { fingerprint, provider }))
        .with_no_client_auth();
    tls.alpn_protocols = vec![ALPN.to_vec()];
    let mut cfg = quinn::ClientConfig::new(Arc::new(QuicClientConfig::try_from(tls)?));
    cfg.transport_config(transport());
    Ok(cfg)
}

/// Accepts only the certificate whose fingerprint is in the join code (None: any, for a finder).
#[derive(Debug)]
struct Pinned {
    fingerprint: Option<[u8; 16]>,
    provider: Arc<CryptoProvider>,
}

impl ServerCertVerifier for Pinned {
    fn verify_server_cert(
        &self,
        end_entity: &CertificateDer<'_>,
        _intermediates: &[CertificateDer<'_>],
        _server_name: &ServerName<'_>,
        _ocsp: &[u8],
        _now: UnixTime,
    ) -> Result<ServerCertVerified, rustls::Error> {
        if self.fingerprint.is_none_or(|f| fingerprint(end_entity.as_ref()) == f) {
            Ok(ServerCertVerified::assertion())
        } else {
            Err(rustls::Error::General("this is not the host in the join code".into()))
        }
    }

    fn verify_tls12_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls12_signature(message, cert, dss, &self.provider.signature_verification_algorithms)
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls13_signature(message, cert, dss, &self.provider.signature_verification_algorithms)
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.provider.signature_verification_algorithms.supported_schemes()
    }
}

/// A host identity's file could not be read: make a new one (the old join codes stop working).
pub fn load_or_generate(path: &std::path::Path) -> Result<(Identity, bool)> {
    if let Ok(b) = std::fs::read(path) {
        if let Ok(id) = Identity::from_bytes(&b) {
            if server_config(&id).is_ok() {
                return Ok((id, false));
            }
        }
    }
    let id = Identity::generate()?;
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    std::fs::write(path, id.to_bytes()).with_context(|| format!("writing {}", path.display()))?;
    if std::fs::read(path).ok().as_deref() != Some(&id.to_bytes()[..]) {
        bail!("could not keep the host identity in {}", path.display());
    }
    Ok((id, true))
}
