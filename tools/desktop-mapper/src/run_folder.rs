//! The folder a run leaves behind, laid out as `tools/settings_mapper.py` lays out its run
//! directories, so that its `analyze` command and the record's other tools read either.

use std::fs;
use std::io::{self, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};

use chrono::{DateTime, Local};
use serde::Serialize;

use crate::ptp::DeviceIdentity;
use crate::withhold::{Patch, Withholding};

const PRIVATE_NOTE: &str = "This folder is for the project only. The files in raw/ are your camera's \
settings files with everything this run didn't change written as zeros, your camera's serial number \
included, and the run names your camera only by a code made with a key that stays on this computer. \
Email the folder only to";
const MAP_NOTE: &str = "transcript.json holds every command sent to the camera, without the names \
your banks had or the settings of any bank but the one mapped. What the program needs to put your \
banks back stays on this computer, in the Settings Mapper folder in your user's application data: a \
copy of the camera's first settings file, and each bank the map wrote to as it was before the map. \
Deleting that folder removes them, and this map's banks can then no longer be put back from this \
computer.\n";

/// Today's date, as a run's files say when a map started and finished and when a restore was
/// tried. They give no time of day: the record's packages carry dates only (`evidence/README.md`),
/// and these are the files a package is made from.
pub fn today() -> String {
    Local::now().format("%Y-%m-%d").to_string()
}

fn private_note() -> String {
    format!("{PRIVATE_NOTE} {}, and don't publish it.\n", crate::send::send_to_text())
}

/// The folder new runs go in: `settings-mapper-runs` in the user's Documents folder.
pub fn default_root() -> PathBuf {
    let base = dirs::document_dir().or_else(dirs::home_dir).unwrap_or_else(|| PathBuf::from("."));
    base.join("settings-mapper-runs")
}

/// The tool's private folder: `Settings Mapper` in the user's local application data, which is
/// `~/Library/Application Support` on macOS and `%LOCALAPPDATA%` on Windows.
pub fn default_private() -> PathBuf {
    let base = dirs::data_local_dir().or_else(dirs::home_dir).unwrap_or_else(|| PathBuf::from("."));
    base.join("Settings Mapper")
}

/// Where the tool keeps what it writes: the run folders an operator sends, and a private folder
/// for what never leaves this computer.
#[derive(Clone, Debug)]
pub struct Storage {
    pub runs: PathBuf,
    pub private: PathBuf,
}

impl Storage {
    /// Where the private folder keeps what belongs to the run in `run`.
    pub fn private_run(&self, run: &Path) -> PathBuf {
        private_run(&self.private, run)
    }
}

/// Where `private` keeps what belongs to the run in `run`: a folder named as the run's.
pub fn private_run(private: &Path, run: &Path) -> PathBuf {
    private.join("runs").join(run.file_name().unwrap_or_default())
}

/// The true first download in a run's private folder.
pub const FIRST_DOWNLOAD: &str = "first.bin";
/// The folder of bank backups in a run's private folder, one `C<bank>.json` per bank.
pub const BACKUPS: &str = "backups";

/// Where a run's private folder keeps the backup of `bank`.
pub fn backup_path(private_run: &Path, bank: u64) -> PathBuf {
    private_run.join(BACKUPS).join(format!("C{bank}.json"))
}

/// Writes `bytes` to `path`, readable by this user only on systems with Unix permissions, making
/// its folders as needed.
pub fn write_private(path: &Path, bytes: &[u8]) -> io::Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let mut options = fs::OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    options.open(path)?.write_all(bytes)
}

/// The settings files a run writes into `raw/`, withheld as [`Withholding`] says.
pub struct RawFiles {
    raw: PathBuf,
    withholding: Option<Withholding>,
    count: usize,
    /// Where the true first download goes, when the run needs it later.
    keep_first: Option<PathBuf>,
}

/// A download as [`RawFiles::write`] wrote it.
#[derive(Debug)]
pub struct Written {
    pub id: usize,
    pub bytes: Vec<u8>,
    /// What the files written before this one were given; [`apply`] does the same to a copy.
    pub earlier: Vec<Patch>,
    /// Withheld bytes that first changed in this download and stay withheld.
    pub withheld_changes: usize,
}

impl RawFiles {
    /// A run's `raw/` before its first download. The true first download is written to
    /// `keep_first` when given.
    pub fn new(run: &Path, keep_first: Option<PathBuf>) -> RawFiles {
        RawFiles { raw: run.join("raw"), withholding: None, count: 0, keep_first }
    }

    /// A run's `raw/` holding `count` files written under `withholding`.
    pub fn resume(run: &Path, withholding: Withholding, count: usize) -> RawFiles {
        RawFiles { raw: run.join("raw"), withholding: Some(withholding), count, keep_first: None }
    }

    /// Writes `download` as the next `raw/NNNN.bin`, and gives the files before it what they need
    /// to agree with it. `tool_text` is the text the tool wrote to the camera.
    pub fn write(&mut self, download: &[u8], tool_text: &[&[u8]]) -> io::Result<Written> {
        let id = self.count;
        let (bytes, earlier, withheld_changes) = match &mut self.withholding {
            Some(withholding) => {
                let taken = withholding.take(download, tool_text);
                (taken.file.bytes().to_vec(), taken.earlier, taken.withheld_changes)
            }
            None => {
                if let Some(path) = &self.keep_first {
                    write_private(path, download)?;
                }
                let (withholding, file) = Withholding::new(download.to_vec());
                self.withholding = Some(withholding);
                (file.bytes().to_vec(), Vec::new(), 0)
            }
        };
        for earlier_id in 0..id {
            let mut file = fs::OpenOptions::new().write(true).open(self.path(earlier_id))?;
            for patch in &earlier {
                file.seek(SeekFrom::Start(patch.offset as u64))?;
                file.write_all(&patch.bytes)?;
            }
        }
        fs::write(self.path(id), &bytes)?;
        self.count += 1;
        Ok(Written { id, bytes, earlier, withheld_changes })
    }

    /// Adds what the run withholds to its meta.
    pub fn record(&self, meta: &mut serde_json::Map<String, serde_json::Value>) {
        if let Some(withholding) = &self.withholding {
            withholding.record(meta);
        }
    }

    fn path(&self, id: usize) -> PathBuf {
        self.raw.join(format!("{id:04}.bin"))
    }
}

/// Gives a copy of an earlier file what [`RawFiles::write`] gave the file itself.
pub fn apply(patches: &[Patch], file: &mut [u8]) {
    for patch in patches {
        file[patch.offset..patch.offset + patch.bytes.len()].copy_from_slice(&patch.bytes);
    }
}

#[derive(Clone, Copy, Debug)]
pub enum RunKind {
    Survey,
    Map,
}

impl RunKind {
    fn name(self) -> &'static str {
        match self {
            RunKind::Survey => "survey",
            RunKind::Map => "map",
        }
    }
}

pub struct RunFolder {
    path: PathBuf,
}

impl RunFolder {
    /// Creates `<kind>-<model>-<firmware>-<local time>` under `root`, never reusing a folder.
    pub fn create(root: &Path, kind: RunKind, camera: &DeviceIdentity, now: DateTime<Local>) -> io::Result<RunFolder> {
        fs::create_dir_all(root)?;
        let base = format!(
            "{}-{}-{}-{}",
            kind.name(),
            folder_safe(&camera.model),
            folder_safe(&camera.firmware),
            now.format("%Y%m%d-%H%M%S")
        );
        let mut path = root.join(&base);
        let mut attempt = 1;
        loop {
            match fs::create_dir(&path) {
                Ok(()) => break,
                Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {
                    attempt += 1;
                    path = root.join(format!("{base}-{attempt}"));
                }
                Err(error) => return Err(error),
            }
        }
        fs::create_dir(path.join("raw"))?;
        let note = match kind {
            RunKind::Survey => private_note(),
            RunKind::Map => format!("{}{MAP_NOTE}", private_note()),
        };
        fs::write(path.join("PRIVATE.txt"), note)?;
        Ok(RunFolder { path })
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn write_json(&self, name: &str, value: &impl Serialize) -> io::Result<()> {
        let mut text = serde_json::to_string_pretty(value).map_err(io::Error::other)?;
        text.push('\n');
        fs::write(self.path.join(name), text)
    }
}

/// Model and firmware strings come from the camera; keep only characters every file system takes.
fn folder_safe(text: &str) -> String {
    text.chars()
        .map(|c| match c {
            ' ' => '_',
            c if c.is_ascii_alphanumeric() || c == '.' || c == '-' || c == '_' => c,
            _ => '-',
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn makes_camera_strings_safe_for_folder_names() {
        assert_eq!(folder_safe("GFX 100S"), "GFX_100S");
        assert_eq!(folder_safe("X-T50"), "X-T50");
        assert_eq!(folder_safe("a/b:c"), "a-b-c");
    }
}
