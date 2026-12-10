//! Raven Suite Pro: whether this PC's supporter entitlement unlocks a feature of PSP-Connect.
//!
//! The Raven Suite hub keeps a signed note from its licence service in
//! `%APPDATA%\Raven Suite\entitlement.json`; this reads it and checks it as Raven Suite's
//! `docs/entitlement.md` says: an Ed25519 signature over the payload's bytes with the service's
//! public key built in here, the format's version, this PC's device ID, the dates, and the
//! feature. Anything that does not hold is the free version, silently. Nothing here goes online.

use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine;
use ring::signature::{UnparsedPublicKey, ED25519};

/// Friends and invites (see Raven Suite's `docs/friends.md`).
pub const FRIENDS: &str = "connect.friends";

/// The licence service's public key (Ed25519, the raw 32 bytes).
pub const PUBLIC_KEY: [u8; 32] = [
    0x51, 0x98, 0x72, 0x08, 0xfe, 0x22, 0x04, 0xcf, 0x9e, 0x38, 0xab, 0x04, 0xa2, 0xed, 0xda, 0x24, 0xd7, 0xe1, 0xdf,
    0x63, 0xea, 0x1e, 0x1c, 0x25, 0x4e, 0x83, 0x72, 0x7a, 0x27, 0x28, 0xef, 0xfe,
];

const DAY: u64 = 24 * 60 * 60;

/// The entitlement file as the hub writes it.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Sealed {
    pub payload: String,
    pub signature: String,
}

/// What a checked entitlement says.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entitlement {
    pub features: Vec<String>,
    pub device: String,
    pub issued: u64,
    pub expires: u64,
}

/// Checks the signature with `key`, then reads the payload (format 1).
pub fn open(sealed: &Sealed, key: &[u8; 32]) -> Option<Entitlement> {
    let payload = URL_SAFE_NO_PAD.decode(&sealed.payload).ok()?;
    let signature = URL_SAFE_NO_PAD.decode(&sealed.signature).ok()?;
    if signature.len() != 64 {
        return None;
    }
    UnparsedPublicKey::new(&ED25519, key).verify(&payload, &signature).ok()?;
    let v: serde_json::Value = serde_json::from_slice(&payload).ok()?;
    if v.get("v").and_then(serde_json::Value::as_u64) != Some(1) {
        return None;
    }
    Some(Entitlement {
        features: v["features"]
            .as_array()
            .map(|a| a.iter().filter_map(|f| f.as_str().map(str::to_string)).collect())
            .unwrap_or_default(),
        device: v["device"].as_str()?.to_string(),
        issued: v["issued"].as_u64()?,
        expires: v["expires"].as_u64()?,
    })
}

impl Entitlement {
    /// The contract's checks after the signature: this PC, not expired, not made more than a
    /// day ahead of this PC's clock, and the feature.
    pub fn unlocks(&self, feature: &str, device: &str, now: u64) -> bool {
        self.device == device
            && self.expires > now
            && self.issued <= now + DAY
            && self.features.iter().any(|f| f == feature)
    }
}

/// The device ID for a machine ID: the first 16 bytes, as lowercase hex, of SHA-256 over
/// `raven-suite-device:` and the machine ID in lowercase, without surrounding whitespace.
pub fn device_from_machine_id(machine_id: &str) -> String {
    let text = format!("raven-suite-device:{}", machine_id.trim().to_ascii_lowercase());
    let hash = ring::digest::digest(&ring::digest::SHA256, text.as_bytes());
    hash.as_ref()[..16].iter().map(|b| format!("{b:02x}")).collect()
}

/// Windows' machine GUID, from the registry's 64-bit view.
#[cfg(windows)]
fn machine_id() -> Option<String> {
    use windows::core::w;
    use windows::Win32::System::Registry::{RegGetValueW, HKEY_LOCAL_MACHINE, RRF_RT_REG_SZ, RRF_SUBKEY_WOW6464KEY};
    let mut buf = [0u16; 128];
    let mut size = std::mem::size_of_val(&buf) as u32;
    let status = unsafe {
        RegGetValueW(
            HKEY_LOCAL_MACHINE,
            w!(r"SOFTWARE\Microsoft\Cryptography"),
            w!("MachineGuid"),
            RRF_RT_REG_SZ | RRF_SUBKEY_WOW6464KEY,
            None,
            Some(buf.as_mut_ptr().cast()),
            Some(&mut size),
        )
    };
    let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    let guid = String::from_utf16_lossy(&buf[..end]);
    (status.is_ok() && !guid.trim().is_empty()).then_some(guid)
}

#[cfg(not(windows))]
fn machine_id() -> Option<String> {
    let read = |path: &str| std::fs::read_to_string(path).ok().map(|t| t.trim().to_string()).filter(|t| !t.is_empty());
    read("/etc/machine-id").or_else(|| read("/var/lib/dbus/machine-id"))
}

/// This PC's device ID.
pub fn device_id() -> Option<String> {
    machine_id().map(|id| device_from_machine_id(&id))
}

/// Where the hub keeps the entitlement.
pub fn entitlement_path() -> Option<PathBuf> {
    #[cfg(windows)]
    let dir = std::env::var_os("APPDATA").map(PathBuf::from);
    #[cfg(not(windows))]
    let dir = std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")));
    dir.map(|d| d.join("Raven Suite").join("entitlement.json"))
}

pub fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

/// The entitlement file as it is now, read at once and closed (the hub replaces it by renaming).
pub fn read_sealed() -> Option<Sealed> {
    let bytes = std::fs::read(entitlement_path()?).ok()?;
    serde_json::from_slice(&bytes).ok()
}

/// Whether this PC's entitlement unlocks `feature` now.
pub fn unlocked(feature: &str) -> bool {
    let (Some(sealed), Some(device)) = (read_sealed(), device_id()) else { return false };
    open(&sealed, &PUBLIC_KEY).is_some_and(|e| e.unlocks(feature, &device, now()))
}

#[cfg(test)]
mod tests {
    use super::*;

    // From Raven Suite's docs/entitlement.md: signed with a key made for tests.
    const TEST_KEY: &str = "ea4a6c63e29c520abef5507b132ec5f9954776aebebe7b92421eea691446d22c";
    const SAMPLE_PAYLOAD: &str = "eyJ2IjoxLCJ0aWVyIjoicHJvIiwiZmVhdHVyZXMiOlsicHJvamVjdC51cHNjYWxpbmciLCJwcm9qZWN0LmZyYW1lLWdlbmVyYXRpb24iLCJyZWFkLmNhdGFsb2dzIl0sImRldmljZSI6IjkyZDI2NTg2YzlmOGY5YzUzNDFmODFiZWUzMjkxNGY2IiwiaXNzdWVkIjoxNzk2ODE3NjAwLCJleHBpcmVzIjoxNzk5NDA5NjAwfQ";
    const SAMPLE_SIGNATURE: &str = "v07jNZWeYTkVU9DpPloDjtBM2P5mkFcZktmyq82-HfwDt22A_tbSYUL5e_lwQOWCMn4FrtUPMIbDwkUd3gO-AA";
    const DEVICE: &str = "92d26586c9f8f9c5341f81bee32914f6";
    const ISSUED: u64 = 1796817600;
    const EXPIRES: u64 = 1799409600;

    fn key(hex: &str) -> [u8; 32] {
        let mut k = [0u8; 32];
        for (i, b) in k.iter_mut().enumerate() {
            *b = u8::from_str_radix(&hex[2 * i..2 * i + 2], 16).unwrap();
        }
        k
    }

    fn sample() -> Sealed {
        Sealed { payload: SAMPLE_PAYLOAD.into(), signature: SAMPLE_SIGNATURE.into() }
    }

    #[test]
    fn the_built_in_key_is_the_documented_one() {
        assert_eq!(PUBLIC_KEY, key("51987208fe2204cf9e38ab04a2edda24d7e1df63ea1e1c254e83727a2728effe"));
    }

    #[test]
    fn device_ids_as_documented() {
        assert_eq!(device_from_machine_id("6F9619FF-8B86-D011-B42D-00C04FC964FF"), DEVICE);
        assert_eq!(device_from_machine_id(" 6f9619ff-8b86-d011-b42d-00c04fc964ff\n"), DEVICE);
        assert_eq!(device_from_machine_id("b08dfa6083e7567a1921a715000001fb"), "3792f1131b82015fdd3da045a919050b");
    }

    #[test]
    fn the_sample_opens_with_the_test_key_only() {
        let e = open(&sample(), &key(TEST_KEY)).expect("verifies with the test key");
        assert_eq!((e.device.as_str(), e.issued, e.expires), (DEVICE, ISSUED, EXPIRES));
        assert!(open(&sample(), &PUBLIC_KEY).is_none(), "not signed by the licence service");
        let mut bad = sample();
        bad.signature.replace_range(0..1, "w");
        assert!(open(&bad, &key(TEST_KEY)).is_none());
        assert!(open(&Sealed { payload: "!".into(), signature: SAMPLE_SIGNATURE.into() }, &key(TEST_KEY)).is_none());
    }

    #[test]
    fn the_checks_after_the_signature() {
        let e = open(&sample(), &key(TEST_KEY)).unwrap();
        let now = ISSUED + DAY;
        assert!(e.unlocks("read.catalogs", DEVICE, now));
        assert!(!e.unlocks(FRIENDS, DEVICE, now), "the sample predates friends");
        assert!(!e.unlocks("read.catalogs", "00000000000000000000000000000000", now), "another PC");
        assert!(!e.unlocks("read.catalogs", DEVICE, EXPIRES), "expired");
        assert!(e.unlocks("read.catalogs", DEVICE, ISSUED - DAY), "a day of slack for the clock");
        assert!(!e.unlocks("read.catalogs", DEVICE, ISSUED - DAY - 1), "the clock was set back");
    }
}
