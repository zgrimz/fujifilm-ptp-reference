//! The read-only survey: the settings file downloaded three times, twice in one session and once
//! after a new session, as `settings_mapper.py survey` downloads it. Under a transport whose driver
//! owns the session (WPD), all three come from the same session. It sends no write of any kind.

use std::fmt;
use std::io;
use std::path::PathBuf;

use chrono::Local;

use serde::Serialize;

use crate::camera::{Camera, CameraError, SettingsDownload};
use crate::run_folder::{RawFiles, RunFolder, RunKind, Storage};
use crate::serial_hash::{self, SerialHash, SerialKey};
use crate::settings_file::{self, Span, changed_offsets, hex, spans};
use crate::transport::{Connector, TransportKind};

pub const DOWNLOADS: usize = 3;

/// Where a survey is, for the window's progress line.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stage {
    Connecting,
    /// Download `n` of [`DOWNLOADS`], counted from 1.
    Downloading(usize),
    RenewingSession,
}

/// `survey.json`, the survey's result.
#[derive(Clone, Debug, Serialize)]
pub struct Report {
    pub tool: &'static str,
    pub tool_version: &'static str,
    pub transport: &'static str,
    pub simulated: bool,
    pub camera: Meta,
    pub file: FileSummary,
    pub volatile: Volatile,
    pub sizes_seen: Vec<usize>,
}

/// The run's `meta` in `steps.json`, and the camera section of the report.
#[derive(Clone, Debug, Serialize)]
pub struct Meta {
    pub model: String,
    pub firmware: String,
    pub session_mode: &'static str,
    /// The serial's keyed hash; absent when the camera reports no serial or this computer has no key.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub serial_hash: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub serial_hash_scheme: Option<&'static str>,
}

#[derive(Clone, Debug, Serialize)]
pub struct FileSummary {
    pub size: usize,
    pub magic_ok: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub model_field: Option<String>,
    pub payload_start: Option<String>,
    pub payload_length: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub header_consistent: Option<bool>,
    pub object_format: String,
    pub size_matches_object_info: bool,
}

/// Bytes that differed between downloads with nothing written between them.
#[derive(Clone, Debug, Serialize)]
pub struct Volatile {
    pub ranges: Vec<Span>,
    pub learned_from_pairs: usize,
}

#[derive(Debug)]
pub enum SurveyError {
    Camera(CameraError),
    Folder(io::Error),
}

impl fmt::Display for SurveyError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            SurveyError::Camera(error) => error.fmt(f),
            SurveyError::Folder(error) => write!(f, "The survey couldn't save its results: {error}"),
        }
    }
}

impl SurveyError {
    /// What the person at the camera can do about it, when there's something to do.
    pub fn advice(&self) -> Option<&'static str> {
        match self {
            SurveyError::Camera(error) => error.advice(),
            SurveyError::Folder(_) => None,
        }
    }
}

impl From<CameraError> for SurveyError {
    fn from(error: CameraError) -> SurveyError {
        SurveyError::Camera(error)
    }
}

impl From<io::Error> for SurveyError {
    fn from(error: io::Error) -> SurveyError {
        SurveyError::Folder(error)
    }
}

/// A survey that ran to the end.
pub struct Finished {
    pub report: Report,
    pub folder: PathBuf,
}

/// A survey that stopped, with the folder it had started filling, if it got that far.
pub struct Stopped {
    pub error: SurveyError,
    pub folder: Option<PathBuf>,
}

/// Connects to the camera `connector` finds and surveys it into a new folder under `storage.runs`.
pub fn survey_camera(
    connector: &dyn Connector,
    storage: &Storage,
    progress: &mut dyn FnMut(Stage),
) -> Result<Finished, Stopped> {
    let stopped = |error: SurveyError, folder: Option<&RunFolder>| Stopped {
        error,
        folder: folder.map(|folder| folder.path().to_path_buf()),
    };
    progress(Stage::Connecting);
    let mut camera = Camera::connect(connector).map_err(|error| stopped(error.into(), None))?;
    let folder = RunFolder::create(&storage.runs, RunKind::Survey, camera.identity(), Local::now())
        .map_err(|error| stopped(error.into(), None))?;
    // Without a key the survey runs all the same, and records no hash.
    let serial_hash =
        SerialKey::load_or_create(&storage.private).ok().and_then(|key| key.hash(&camera.identity().serial));
    match run(&mut camera, &folder, serial_hash.as_ref(), progress) {
        Ok(report) => Ok(Finished { report, folder: folder.path().to_path_buf() }),
        Err(error) => Err(stopped(error, Some(&folder))),
    }
}

/// Runs the survey and writes `raw/`, `steps.json` and `survey.json` into `folder`. `steps.json`
/// is rewritten after every download, so a survey that stops part way leaves what it downloaded.
pub fn run(
    camera: &mut Camera,
    folder: &RunFolder,
    serial_hash: Option<&SerialHash>,
    progress: &mut dyn FnMut(Stage),
) -> Result<Report, SurveyError> {
    let meta = Meta {
        model: camera.identity().model.clone(),
        firmware: camera.identity().firmware.clone(),
        session_mode: camera.transport_kind().session_mode(),
        serial_hash: serial_hash.map(|hash| hash.as_str().to_owned()),
        serial_hash_scheme: serial_hash.map(|_| serial_hash::SCHEME),
    };
    let mut log = StepLog::default();
    // A survey is never resumed, so it keeps no copy of its first download.
    let mut raw = RawFiles::new(folder.path(), None);
    for number in 1..=DOWNLOADS {
        if number == DOWNLOADS {
            progress(Stage::RenewingSession);
            camera.renew_session()?;
        }
        progress(Stage::Downloading(number));
        let download = camera.download_settings_file()?;
        let written = raw.write(&download.bytes, &[])?;
        log.add(format!("survey {number}"), download, written.withheld_changes);
        let mut document = serde_json::to_value(log.document(&meta)).map_err(io::Error::other)?;
        raw.record(document["meta"].as_object_mut().expect("the meta is an object"));
        folder.write_json("steps.json", &document)?;
    }
    let report = report(&log, meta, camera.transport_kind());
    folder.write_json("survey.json", &report)?;
    Ok(report)
}

fn report(log: &StepLog, meta: Meta, transport: TransportKind) -> Report {
    let first = &log.downloads[0];
    let header = settings_file::parse_header(&first.bytes);
    let fields = header.fields.as_ref();
    let mut volatile: Vec<usize> = log
        .steps
        .iter()
        .filter_map(|step| step.prev_file.map(|previous| (previous, step.file)))
        .flat_map(|(previous, file)| changed_offsets(&log.downloads[previous].bytes, &log.downloads[file].bytes))
        .collect();
    volatile.sort_unstable();
    volatile.dedup();
    let mut sizes: Vec<usize> = log.downloads.iter().map(|download| download.bytes.len()).collect();
    sizes.sort_unstable();
    sizes.dedup();
    Report {
        tool: env!("CARGO_PKG_NAME"),
        tool_version: env!("CARGO_PKG_VERSION"),
        transport: transport.name(),
        simulated: transport == TransportKind::Simulated,
        camera: meta,
        file: FileSummary {
            size: header.size,
            magic_ok: header.magic_ok,
            version: fields.map(|fields| fields.version.clone()),
            model_field: fields.map(|fields| fields.model_field.clone()),
            payload_start: fields.map(|fields| hex(fields.payload_start.into())),
            payload_length: fields.map(|fields| hex(fields.payload_length.into())),
            header_consistent: fields.map(|fields| fields.consistent_with(header.size)),
            object_format: hex(first.object_info.object_format.into()),
            size_matches_object_info: first.size_matches_object_info(),
        },
        volatile: Volatile {
            ranges: spans(volatile),
            learned_from_pairs: log.steps.iter().filter(|step| step.prev_file.is_some()).count(),
        },
        sizes_seen: sizes,
    }
}

/// The downloads and steps of a run, in `settings_mapper.py`'s `steps.json` shape.
#[derive(Default)]
struct StepLog {
    downloads: Vec<SettingsDownload>,
    files: Vec<FileEntry>,
    steps: Vec<Step>,
}

#[derive(Serialize)]
struct FileEntry {
    id: usize,
    purpose: String,
    size: usize,
    object_format: u16,
    object_size: u32,
    size_matches_object_info: bool,
    /// Withheld bytes that first changed in this download and stay withheld.
    #[serde(skip_serializing_if = "is_zero")]
    withheld_changes: usize,
}

fn is_zero(count: &usize) -> bool {
    *count == 0
}

#[derive(Serialize)]
struct Step {
    kind: StepKind,
    file: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    prev_file: Option<usize>,
    idx: usize,
}

#[derive(Clone, Copy, Serialize)]
#[serde(rename_all = "lowercase")]
enum StepKind {
    /// The first download.
    Baseline,
    /// A download with nothing written since the one before.
    Noop,
}

#[derive(Serialize)]
struct StepsDocument<'a> {
    meta: &'a Meta,
    files: &'a [FileEntry],
    steps: &'a [Step],
}

impl StepLog {
    fn add(&mut self, purpose: String, download: SettingsDownload, withheld_changes: usize) {
        let id = self.files.len();
        self.files.push(FileEntry {
            id,
            purpose,
            size: download.bytes.len(),
            object_format: download.object_info.object_format,
            object_size: download.object_info.object_size,
            size_matches_object_info: download.size_matches_object_info(),
            withheld_changes,
        });
        let (kind, prev_file) = if id == 0 { (StepKind::Baseline, None) } else { (StepKind::Noop, Some(id - 1)) };
        self.steps.push(Step { kind, file: id, prev_file, idx: self.steps.len() });
        self.downloads.push(download);
    }

    fn document<'a>(&'a self, meta: &'a Meta) -> StepsDocument<'a> {
        StepsDocument { meta, files: &self.files, steps: &self.steps }
    }
}
