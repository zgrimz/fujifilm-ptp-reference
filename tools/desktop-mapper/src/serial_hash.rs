//! How a run records the camera's serial number: as a keyed hash, never as the serial.
//!
//! The scheme is Fuji Cookbook's: HMAC-SHA256 of the serial `GetDeviceInfo`
//! reports, under a random 256-bit key, truncated to its first 8 bytes and written as 16 lowercase
//! hex characters, with the scheme's name beside it. The key is made on this computer the first time
//! a run needs it and kept in the tool's private folder, never in a run folder, so a run can be sent
//! on: a Fujifilm serial is short enough to guess, but without the key a guess can't be checked. One
//! body hashes differently on two computers; on one computer the hash is stable, which is all the
//! tool's own checks need, and it tells the maintainer which runs one body made.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use hmac::{Hmac, KeyInit, Mac};
use serde_json::{Map, Value};
use sha2::Sha256;

use crate::ptp::SerialNumber;

/// Recorded as `serial_hash_scheme` beside every hash. A hash without it is never trusted.
pub const SCHEME: &str = "hmac-sha256";
const KEY_FILE: &str = "serial-hash.key";
const KEY_BYTES: usize = 32;
const HASH_BYTES: usize = 8;
const HASH_KEY: &str = "serial_hash";
const SCHEME_KEY: &str = "serial_hash_scheme";

/// This computer's key.
pub struct SerialKey([u8; KEY_BYTES]);

impl SerialKey {
    /// The key in `private`, made there first if it isn't.
    pub fn load_or_create(private: &Path) -> io::Result<SerialKey> {
        if let Some(key) = SerialKey::load(private)? {
            return Ok(key);
        }
        let mut key = [0u8; KEY_BYTES];
        getrandom::fill(&mut key).map_err(|error| io::Error::other(error.to_string()))?;
        fs::create_dir_all(private)?;
        write_private(&key_path(private), &key)?;
        Ok(SerialKey(key))
    }

    /// The key in `private`; none when there isn't one. A file of another length is an error, so
    /// that a damaged key is never taken for a different one.
    pub fn load(private: &Path) -> io::Result<Option<SerialKey>> {
        match fs::read(key_path(private)) {
            Ok(bytes) => {
                let key = <[u8; KEY_BYTES]>::try_from(bytes.as_slice())
                    .map_err(|_| io::Error::new(io::ErrorKind::InvalidData, "the serial hash key is damaged"))?;
                Ok(Some(SerialKey(key)))
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(error) => Err(error),
        }
    }

    #[cfg(test)]
    fn from_bytes(key: [u8; KEY_BYTES]) -> SerialKey {
        SerialKey(key)
    }

    /// The hash of `serial` under this key; none for an empty serial, which names no body.
    pub fn hash(&self, serial: &SerialNumber) -> Option<SerialHash> {
        let text = serial.text();
        if text.is_empty() {
            return None;
        }
        let mut mac = <Hmac<Sha256> as KeyInit>::new_from_slice(&self.0).expect("HMAC takes a key of any length");
        mac.update(text.as_bytes());
        let digest = mac.finalize().into_bytes();
        Some(SerialHash(digest[..HASH_BYTES].iter().map(|byte| format!("{byte:02x}")).collect()))
    }
}

fn key_path(private: &Path) -> PathBuf {
    private.join(KEY_FILE)
}

/// Writes `bytes` readable by this user only, on systems with Unix permissions.
fn write_private(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let mut options = fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    io::Write::write_all(&mut options.open(path)?, bytes)
}

/// A serial number's keyed hash.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SerialHash(String);

impl SerialHash {
    /// Adds the hash and its scheme to a run's meta.
    pub fn record(&self, meta: &mut Map<String, Value>) {
        meta.insert(HASH_KEY.into(), self.0.clone().into());
        meta.insert(SCHEME_KEY.into(), SCHEME.into());
    }

    /// The hash a run's meta recorded, when it recorded one under this scheme.
    pub fn recorded_in(meta: &Map<String, Value>) -> Option<SerialHash> {
        let hash = meta.get(HASH_KEY)?.as_str()?;
        (meta.get(SCHEME_KEY)?.as_str()? == SCHEME).then(|| SerialHash(hash.to_owned()))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// Whether the camera connected now is the one a run recorded.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SameCamera {
    Same,
    Different,
    /// The run or the connected camera has no hash: an empty serial, or no key on this computer.
    Unknown,
}

/// The one place the question is decided.
pub fn same_camera(recorded: Option<&SerialHash>, connected: Option<&SerialHash>) -> SameCamera {
    match (recorded, connected) {
        (Some(recorded), Some(connected)) if recorded == connected => SameCamera::Same,
        (Some(_), Some(_)) => SameCamera::Different,
        _ => SameCamera::Unknown,
    }
}

/// The connected camera's hash under the key in `private`, without making a key: a computer with
/// none can't have recorded a hash to compare with.
pub fn connected_hash(private: &Path, serial: &SerialNumber) -> Option<SerialHash> {
    SerialKey::load(private).ok().flatten().and_then(|key| key.hash(serial))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn serial(text: &str) -> SerialNumber {
        SerialNumber::new(text.to_owned())
    }

    #[test]
    fn hashes_as_fuji_cookbook_does() {
        // RFC 4231 test case 2: key "Jefe", data "what do ya want for nothing?"; the key is padded
        // with zeros to 32 bytes, which HMAC does itself for a shorter key.
        let mut key = [0u8; KEY_BYTES];
        key[..4].copy_from_slice(b"Jefe");
        let hash = SerialKey::from_bytes(key).hash(&serial("what do ya want for nothing?")).unwrap();
        assert_eq!(hash.as_str(), "5bdcc146bf60754e");
    }

    #[test]
    fn records_no_hash_for_an_empty_serial() {
        assert_eq!(SerialKey::from_bytes([7; KEY_BYTES]).hash(&serial("")), None);
    }

    #[test]
    fn differs_under_another_key() {
        let one = SerialKey::from_bytes([1; KEY_BYTES]).hash(&serial("SIM-0001"));
        let two = SerialKey::from_bytes([2; KEY_BYTES]).hash(&serial("SIM-0001"));
        assert_ne!(one, two);
    }

    #[test]
    fn makes_the_key_once_and_keeps_it_private() {
        let private = std::env::temp_dir().join(format!("desktop-mapper-key-{}", std::process::id()));
        let _ = fs::remove_dir_all(&private);
        assert!(SerialKey::load(&private).unwrap().is_none());
        let first = SerialKey::load_or_create(&private).unwrap().hash(&serial("SIM-0001"));
        let again = SerialKey::load_or_create(&private).unwrap().hash(&serial("SIM-0001"));
        assert_eq!(first, again);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = fs::metadata(key_path(&private)).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o600);
        }
        fs::write(key_path(&private), [0u8; 5]).unwrap();
        assert!(SerialKey::load(&private).is_err());
        fs::remove_dir_all(&private).unwrap();
    }

    #[test]
    fn trusts_a_recorded_hash_only_under_its_scheme() {
        let hash = SerialHash("0123456789abcdef".into());
        let mut meta = Map::new();
        hash.record(&mut meta);
        assert_eq!(SerialHash::recorded_in(&meta), Some(hash.clone()));
        let object = |value: Value| value.as_object().unwrap().clone();
        assert_eq!(SerialHash::recorded_in(&object(json!({"serial_hash": "0123456789abcdef"}))), None);
        let other_scheme = json!({"serial_hash": "0123456789abcdef", "serial_hash_scheme": "sha256"});
        assert_eq!(SerialHash::recorded_in(&object(other_scheme)), None);
    }

    #[test]
    fn decides_the_same_camera_only_when_both_sides_have_a_hash() {
        let a = SerialHash("aaaaaaaaaaaaaaaa".into());
        let b = SerialHash("bbbbbbbbbbbbbbbb".into());
        assert_eq!(same_camera(Some(&a), Some(&a)), SameCamera::Same);
        assert_eq!(same_camera(Some(&a), Some(&b)), SameCamera::Different);
        assert_eq!(same_camera(None, Some(&a)), SameCamera::Unknown);
        assert_eq!(same_camera(Some(&a), None), SameCamera::Unknown);
    }
}
