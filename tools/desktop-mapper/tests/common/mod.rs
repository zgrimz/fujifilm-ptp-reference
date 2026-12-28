//! Helpers the integration tests share.
// Each test file uses only some of them.
#![allow(dead_code)]

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

use desktop_mapper::fake::{self, Body};
use desktop_mapper::run_folder::Storage;
use serde_json::Value;

/// A fresh folder under the system's temporary directory, removed when dropped.
pub struct Scratch(pub PathBuf);

impl Scratch {
    pub fn new() -> Scratch {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let name = format!("desktop-mapper-test-{}-{}", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed));
        let path = std::env::temp_dir().join(name);
        let _ = fs::remove_dir_all(&path);
        Scratch(path)
    }

    /// Runs go straight into the folder, and the private folder sits beside them.
    pub fn storage(&self) -> Storage {
        Storage { runs: self.0.clone(), private: self.private() }
    }

    pub fn private(&self) -> PathBuf {
        self.0.join("private")
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

pub fn read_json(path: &Path) -> Value {
    serde_json::from_str(&fs::read_to_string(path).unwrap()).unwrap()
}

/// Whether `value` is a date and nothing more.
pub fn is_date(value: &Value) -> bool {
    value.as_str().is_some_and(|text| chrono::NaiveDate::parse_from_str(text, "%Y-%m-%d").is_ok())
}

/// Each file at or under `path`, apart from the settings files in `raw/`, that holds a time of
/// day: `HH:MM`, or a date run together with one as a folder's name has it.
pub fn files_with_a_time_of_day(path: &Path) -> Vec<PathBuf> {
    let digits = |bytes: &[u8]| bytes.iter().all(u8::is_ascii_digit);
    let clock = |window: &[u8]| digits(&window[..2]) && window[2] == b':' && digits(&window[3..]);
    let stamp = |window: &[u8]| digits(&window[..8]) && b"-T_".contains(&window[8]) && digits(&window[9..]);
    let mut found = Vec::new();
    let mut pending = vec![path.to_path_buf()];
    while let Some(path) = pending.pop() {
        if path.is_dir() {
            if path.file_name().is_some_and(|name| name != "raw") {
                pending.extend(fs::read_dir(&path).unwrap().map(|entry| entry.unwrap().path()));
            }
            continue;
        }
        let bytes = fs::read(&path).unwrap();
        if bytes.windows(5).any(clock) || bytes.windows(13).any(stamp) {
            found.push(path);
        }
    }
    found
}

/// What identifies the simulated camera or its owner, by name: the serial, the owner's texts, the
/// binary device record and every bank's name as the camera held them before a run.
pub fn identifying_values() -> Vec<(String, Vec<u8>)> {
    let mut values = vec![
        ("serial".to_owned(), fake::SERIAL.as_bytes().to_vec()),
        ("owner".to_owned(), fake::OWNER.as_bytes().to_vec()),
        ("photo path".to_owned(), fake::PHOTO_PATH.as_bytes().to_vec()),
        ("UTF-16 owner".to_owned(), fake::OWNER_UTF16.as_bytes().to_vec()),
        ("device record".to_owned(), fake::DEVICE_RECORD.to_vec()),
    ];
    for (bank, held) in Body::default().banks {
        values.push((format!("C{bank}'s name"), held.name.into_bytes()));
    }
    values
}

/// Every form a value takes in a file: its bytes, UTF-16LE, and hexadecimal in either case.
fn forms(value: &[u8]) -> Vec<Vec<u8>> {
    let lower: String = value.iter().map(|byte| format!("{byte:02x}")).collect();
    let utf16: Vec<u8> = value.iter().flat_map(|&byte| [byte, 0]).collect();
    vec![value.to_vec(), utf16, lower.clone().into_bytes(), lower.to_uppercase().into_bytes()]
}

/// Each file at or under `path` that holds an identifying value, with the value's name.
pub fn identifying_files(path: &Path) -> Vec<(PathBuf, String)> {
    let mut found = Vec::new();
    let mut pending = vec![path.to_path_buf()];
    while let Some(path) = pending.pop() {
        if path.is_dir() {
            pending.extend(fs::read_dir(&path).unwrap().map(|entry| entry.unwrap().path()));
            continue;
        }
        let bytes = fs::read(&path).unwrap();
        for (name, value) in identifying_values() {
            if forms(&value).iter().any(|form| bytes.windows(form.len()).any(|window| window == form.as_slice())) {
                found.push((path.clone(), name));
            }
        }
    }
    found
}
