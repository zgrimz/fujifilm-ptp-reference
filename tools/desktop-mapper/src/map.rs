//! The map: one bank's settings written one at a time, the settings file downloaded after each
//! write, and the bank put back after each setting, in the order and with the steps of
//! `settings_mapper.py map`, so that its `analyze` reads the run folder.
//!
//! It maps any body the record doesn't rule out ([`crate::body`]) once the body passes the slot
//! walk Fuji Cookbook runs before it writes to a body it has no trusted entry for: the selector
//! reads, every bank it selects reads back as selected and answers each bank property, and the
//! selector goes back where it was. The value sets are the X-T50's; another body's refusals are
//! recorded as the run's, as `analyze` expects.
//!
//! It maps only a camera it can name by a serial hash ([`crate::serial_hash`]). A restore writes
//! only to the camera whose hash the run recorded, so a map without one could leave a bank changed
//! that nothing here would put back.
//!
//! Before the first write the map reads every bank it will change and saves a backup of each in
//! `bankprobe.py`'s format. Each part of the map puts back what it changed and checks the bank
//! before the next part starts. At the end it selects the bank the selector started on, downloads
//! the file twice more, and then reads every bank it wrote to again and selects that bank once
//! more.
//!
//! The two toning sweeps each run as tests of their own ([`crate::toning`]): with the bank alone
//! first, and with the camera's live film simulation set as well only when the camera refused
//! that. The live film simulation is put back after each. After its last download the map reads
//! it once more, and puts back what a bank write or a new session changed ([`crate::live`]).

use std::fmt;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

use chrono::Local;
use serde_json::{Map, Value, json};

use crate::bank::{
    self, BankCamera, Changes, NAME, PROPERTIES, Readiness, SELECTOR, SetAnswer, Snapshot, WriteCheck, code_name,
};
use crate::body;
use crate::camera::{Camera, CameraError, Reading, WriteAnswer};
use crate::live::{self, Baseline, HeldBack, Live, LiveState};
use crate::plan::{self, GRAIN, Level, Sweep, WHITE_BALANCE};
use crate::ptp::{self, ResponseCode, SerialNumber};
use crate::run_folder::{self, FIRST_DOWNLOAD, RawFiles, RunFolder, RunKind, Storage};
use crate::serial_hash::{SerialHash, SerialKey};
use crate::settings_file::hex;
use crate::toning::Axis;
use crate::transport::{Connector, TransportKind};

mod toning_run;

/// How far the bank count looks.
const MOST_BANKS: u16 = 10;

/// The banks as a map's last reading found them.
struct Checked {
    banks: BankState,
    /// The first setting that doesn't read as it did before the map.
    changed: Option<u16>,
}

/// The camera's **AUTO UPDATE CUSTOM SETTING**, as the operator reports it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AutoUpdate {
    On,
    Off,
    Unknown,
}

impl AutoUpdate {
    pub fn name(self) -> &'static str {
        match self {
            AutoUpdate::On => "on",
            AutoUpdate::Off => "off",
            AutoUpdate::Unknown => "unknown",
        }
    }
}

/// What to map.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Request {
    pub bank: u16,
    /// Another bank whose name the map changes once, to measure the distance between banks.
    pub check_bank: Option<u16>,
    pub level: Level,
    pub auto_update: AutoUpdate,
    /// The live film simulation the setup's camera check read ([`CameraCheck`]); None when no
    /// check ran before the map or it read no value.
    pub live_at_check: Option<u16>,
}

/// What the map is doing.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Stage {
    Connecting,
    CountingBanks,
    Baseline,
    Names,
    /// The sweep of one setting, by property code.
    Sweep(u16),
    /// The shifts under one white balance mode.
    Shifts(u16),
    CheckBank,
    FinalDownloads,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Progress {
    pub stage: Stage,
    /// Setting writes made so far, out of `planned`.
    pub writes: usize,
    pub planned: usize,
}

/// Where the banks were left.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum BankState {
    /// The map stopped before it read a bank, so it wrote nothing to one.
    Untouched,
    /// Every bank the map wrote to reads as it did before.
    PutBack,
    /// These banks don't read as they did before.
    NotPutBack(Vec<u16>),
    /// The camera stopped answering, or another camera answered, after the map read these banks,
    /// so what they hold isn't known.
    Unknown(Vec<u16>),
}

impl BankState {
    /// The state as `steps.json` records it.
    pub fn name(&self) -> &'static str {
        match self {
            BankState::Untouched => "untouched",
            BankState::PutBack => "put back",
            BankState::NotPutBack(_) => "not put back",
            BankState::Unknown(_) => "unknown",
        }
    }

    /// The banks that may not hold what they did before the map.
    pub fn not_known_put_back(&self) -> &[u16] {
        match self {
            BankState::NotPutBack(banks) | BankState::Unknown(banks) => banks,
            BankState::Untouched | BankState::PutBack => &[],
        }
    }
}

/// What the map did, for the result screen.
#[derive(Clone, Debug)]
pub struct Summary {
    pub model: String,
    pub firmware: String,
    pub bank: u16,
    pub check_bank: Option<u16>,
    pub downloads: usize,
    pub writes: usize,
    /// Writes the camera refused; `analyze` reports them per setting.
    pub refused: usize,
    /// The settings or modes the map left out, with `settings_mapper.py`'s reason.
    pub skipped: Vec<(String, String)>,
    /// Why the map didn't write the live film simulation, when it didn't.
    pub live_held_back: Option<HeldBack>,
    /// The tests of each Monochromatic Color axis the map reached, in the order it ran them.
    pub toning: Vec<Axis>,
}

pub struct Finished {
    pub summary: Summary,
    pub folder: PathBuf,
}

pub struct Stopped {
    pub stop: MapStop,
    /// The run folder, once the map got far enough to make one.
    pub folder: Option<PathBuf>,
    pub banks: BankState,
    /// Where the live film simulation was left.
    pub live: LiveState,
    /// Setting writes made before the map stopped, out of `planned`.
    pub writes: usize,
    pub planned: usize,
}

impl Stopped {
    /// What the person at the camera can do about it. While a bank may not be put back, that comes
    /// first: a new map would save the changed bank as its starting point.
    pub fn advice(&self) -> Option<String> {
        let banks = self.banks.not_known_put_back();
        if banks.is_empty() && !self.live.known_put_back() {
            return Some(
                "The camera's own film simulation setting, which it keeps outside its banks, may not be as it was \
                 before the map. This app can put it back."
                    .into(),
            );
        }
        if banks.is_empty() {
            return self.stop.advice();
        }
        let names: Vec<String> = banks.iter().map(|bank| format!("C{bank}")).collect();
        let verb = if banks.len() == 1 { "is" } else { "are" };
        Some(format!(
            "Don't map again until {} {verb} put back: a new map would save the changed settings as the bank's \
             own. This app can put {} back from the copy it saved before the map.",
            names.join(" and "),
            if banks.len() == 1 { "it" } else { "them" }
        ))
    }
}

/// Why a map stopped before its last download.
#[derive(Debug)]
pub enum MapStop {
    /// The operator stopped it.
    Requested,
    /// The record finds no bank path on this body.
    NoBankPath(String),
    /// The camera reports no serial number, so no run could record which camera it mapped.
    NoSerial,
    /// This computer's serial hash key can't be read or made, so the run couldn't record which
    /// camera it mapped.
    NoKey(io::Error),
    /// The camera answered DeviceProp Not Supported for the selector: it has no bank block.
    NoBankBlock,
    /// The camera selected no bank.
    NoBanks,
    /// A bank the walk selected didn't answer one of its properties.
    BankNotRead {
        bank: u16,
        code: u16,
    },
    BankOutOfRange {
        bank: u16,
        banks: u16,
    },
    /// The check bank is the map's own bank, or not one of the camera's.
    CheckBankInvalid {
        check_bank: u16,
        banks: u16,
    },
    SelectorUnreadable,
    Camera(CameraError),
    /// Selecting the bank was refused, or the selector didn't read back as that bank.
    BankNotSelected(u16),
    /// A setting of the bank couldn't be read before the map changed it, so it couldn't be put back.
    BankUnreadable(u16),
    /// A download was another size than the first, so its offsets don't line up with the others'.
    DownloadSizeChanged {
        expected: usize,
        received: usize,
    },
    /// The camera refused a write that put a setting back.
    RestoreRefused {
        code: u16,
        response: ResponseCode,
    },
    /// After the map put a part's settings back, this one didn't read as it did before the map.
    RestoreMismatch(u16),
    /// The live film simulation doesn't read as it did before the map,
    /// after the map wrote it back.
    LiveNotPutBack,
    Folder(io::Error),
}

impl MapStop {
    /// Whether the map sends the camera nothing more: it can't tell what the camera holds, or
    /// another camera answered.
    pub fn sends_nothing_more(&self) -> bool {
        matches!(self, MapStop::Camera(error) if !error.camera_still_reachable())
    }

    /// Whether the body can't be mapped however often it's tried, so the survey is what's left.
    pub fn suits_the_survey(&self) -> bool {
        matches!(
            self,
            MapStop::NoBankPath(_)
                | MapStop::NoSerial
                | MapStop::NoBankBlock
                | MapStop::NoBanks
                | MapStop::BankNotRead { .. }
        )
    }

    /// What the person at the camera can do about it, when there's something to do.
    pub fn advice(&self) -> Option<String> {
        if self.suits_the_survey() {
            return Some("Run the survey instead: it reads the file and changes nothing.".into());
        }
        match self {
            MapStop::Camera(error) => error.advice().map(str::to_owned),
            MapStop::RestoreRefused { code, .. } if [0xD190, 0xD191].contains(code) => Some(
                "The bank's ISO may be lower than the camera allows for this setting. Set the bank's ISO to \
                 four times the camera's base ISO or higher in the camera menu, then map again."
                    .into(),
            ),
            _ => None,
        }
    }
}

impl From<CameraError> for MapStop {
    fn from(error: CameraError) -> MapStop {
        MapStop::Camera(error)
    }
}

impl From<io::Error> for MapStop {
    fn from(error: io::Error) -> MapStop {
        MapStop::Folder(error)
    }
}

impl fmt::Display for MapStop {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            MapStop::Requested => f.write_str("You stopped the map."),
            MapStop::NoBankPath(model) => write!(
                f,
                "This camera reports itself as the {model}. Its custom banks can't be reached over USB the way the \
                 map needs, so the map won't change anything on it."
            ),
            MapStop::NoSerial => f.write_str(
                "This camera reports no serial number. After a map that stopped, the app couldn't tell that it's \
                 the same camera, so it couldn't put the bank back. The map won't change anything on it.",
            ),
            MapStop::NoKey(error) => write!(
                f,
                "The app couldn't read or make the key it names your camera with ({error}). Without it the app \
                 couldn't put a bank back after a map that stopped, so the map changed nothing."
            ),
            MapStop::NoBankBlock => f.write_str("The camera says it has no custom banks over USB."),
            MapStop::NoBanks => f.write_str("The camera didn't let the map select any of its custom banks."),
            MapStop::BankNotRead { bank, code } => write!(
                f,
                "The camera didn't answer for {} in C{bank}, so the map won't change anything on it.",
                bank::setting_name(*code)
            ),
            MapStop::BankOutOfRange { bank, banks } => write!(f, "The camera has {banks} banks, so it has no C{bank}."),
            MapStop::CheckBankInvalid { check_bank, banks } => {
                write!(f, "C{check_bank} can't be the check bank: it must be another of the camera's {banks} banks.")
            }
            MapStop::SelectorUnreadable => f.write_str("The camera didn't say which bank it's on."),
            MapStop::Camera(error) => error.fmt(f),
            MapStop::BankNotSelected(bank) => write!(f, "The camera didn't switch to C{bank}."),
            MapStop::BankUnreadable(code) => {
                write!(
                    f,
                    "The map couldn't read {} in the bank, so it changed nothing there.",
                    bank::setting_name(*code)
                )
            }
            MapStop::DownloadSizeChanged { expected, received } => write!(
                f,
                "The settings file changed size during the map ({received} bytes, not {expected}), so its \
                 downloads can't be compared."
            ),
            MapStop::RestoreRefused { code, response } => {
                write!(f, "The camera refused to put {} back ({response}).", bank::setting_name(*code))
            }
            MapStop::RestoreMismatch(code) => {
                write!(f, "After the map put {} back, it didn't read as it did before.", bank::setting_name(*code))
            }
            MapStop::LiveNotPutBack => {
                f.write_str("The camera's own film simulation setting didn't go back to what it was before the map.")
            }
            MapStop::Folder(error) => write!(f, "The map couldn't save its results: {error}"),
        }
    }
}

/// Connects to the camera `connector` finds and maps `request.bank` into a new folder under
/// `storage.runs`. The map stops after its current step once `stop` is set, and puts the bank back.
pub fn map_camera(
    connector: &dyn Connector,
    storage: &Storage,
    request: Request,
    stop: &AtomicBool,
    progress: &mut dyn FnMut(Progress),
) -> Result<Finished, Stopped> {
    let planned = plan::planned_writes(request.level, request.check_bank.is_some());
    let before_folder = |stop| Stopped {
        stop,
        folder: None,
        banks: BankState::Untouched,
        live: LiveState::Untouched,
        writes: 0,
        planned,
    };
    progress(Progress { stage: Stage::Connecting, writes: 0, planned });
    let camera = Camera::connect(connector).map_err(|error| before_folder(error.into()))?;
    let identity = camera.identity().clone();
    // Before the walk, which moves the selector: a camera the run can't name is sent nothing more.
    let hash = serial_hash(&storage.private, &identity.serial).map_err(before_folder)?;
    let mut camera = BankCamera::new(camera);
    progress(Progress { stage: Stage::CountingBanks, writes: 0, planned });
    let Walk { selector_before, banks: bank_count, live_before, live_after } =
        walk(&mut camera).map_err(before_folder)?;
    check_request(request, bank_count).map_err(before_folder)?;
    // After the walk, so that the transcript holds no value the walk read from any bank.
    camera.camera.keep_settings_of(request.bank);
    let folder = RunFolder::create(&storage.runs, RunKind::Map, &identity, Local::now())
        .map_err(|error| before_folder(error.into()))?;
    let mut meta = meta(&camera.camera, request, bank_count);
    meta.insert("selector_before".into(), selector_before.into());
    hash.record(&mut meta);
    let live_held_back = (request.auto_update != AutoUpdate::Off).then_some(HeldBack::AutoUpdateNotOff);
    let private_run = storage.private_run(folder.path());
    let raw = RawFiles::new(folder.path(), Some(private_run.join(FIRST_DOWNLOAD)));
    let baseline = Baseline { at_check: request.live_at_check, first: live_before, after_counting_banks: live_after };
    let live = Live::new(baseline, live_held_back, &private_run);
    let mut session = Session {
        meta,
        camera,
        live,
        folder,
        private_run,
        raw,
        request,
        steps: Steps::default(),
        snapshots: Vec::new(),
        toning: Vec::new(),
        writes: 0,
        planned,
        stage: Stage::Baseline,
        stop,
        progress,
    };
    let outcome = session.run_plan();
    session.finish(outcome, selector_before)
}

/// The camera's hash under this computer's key in `private`, which is made there first if it isn't.
fn serial_hash(private: &Path, serial: &SerialNumber) -> Result<SerialHash, MapStop> {
    let key = SerialKey::load_or_create(private).map_err(MapStop::NoKey)?;
    key.hash(serial).ok_or(MapStop::NoSerial)
}

/// The camera a map would write to, as the walk found it. Checking writes nothing but the bank
/// selector, which it puts back.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CameraCheck {
    pub model: String,
    pub firmware: String,
    pub banks: u16,
    /// The lowest bank ISO at which the body takes every Dynamic Range, when the record lists it.
    pub iso_floor: Option<u16>,
    /// Whether the record maps this body's settings file, so the map has run on one before.
    pub mapped_before: bool,
    /// Whether the record lists the body as having a Film Simulation dial.
    pub film_simulation_dial: bool,
    /// The live film simulation as it read before the check selected any bank; None when it read
    /// no value.
    pub live_film_simulation: Option<u16>,
}

/// Connects to the camera `connector` finds and runs the map's checks, without a run folder.
pub fn check_camera(connector: &dyn Connector) -> Result<CameraCheck, MapStop> {
    let camera = Camera::connect(connector)?;
    let identity = camera.identity().clone();
    let transport = camera.transport_kind();
    let mut camera = BankCamera::new(camera);
    let walked = walk(&mut camera)?;
    Ok(CameraCheck {
        iso_floor: body::dynamic_range_400_iso(&identity.model, transport),
        mapped_before: body::mapped_before(&identity.model, transport),
        film_simulation_dial: body::has_film_simulation_dial(&identity.model, transport),
        model: identity.model,
        firmware: identity.firmware,
        banks: walked.banks,
        live_film_simulation: walked.live_before.value,
    })
}

/// A sweep whose property the camera will take a change of.
struct Ready {
    /// The preconditions as set, for the sweep's reference step.
    preconditions: Value,
    /// What the property held before the sweep.
    original: Vec<u8>,
}

struct Walk {
    selector_before: u16,
    banks: u16,
    /// The live film simulation before the walk selected any bank, and after it put the selector
    /// back.
    live_before: live::Read,
    live_after: live::Read,
}

/// Refuses a body the record rules out and one that reports no serial number, then walks the banks
/// as Fuji Cookbook does before writing to a body it has no trusted entry for (record
/// `docs/08-methods.md#minimum-evidence-for-a-new-body`):
/// the selector read, C1, C2 and so on selected until one is refused, as `settings_mapper.py`
/// counts them, each read back and its 23 properties read, and the selector put back. A property
/// the body lacks (`0x200A`) counts as answered. The live film simulation is read on either side
/// of the walk, before any bank is selected and after the selector is back ([`crate::live`]).
fn walk(camera: &mut BankCamera) -> Result<Walk, MapStop> {
    let identity = camera.camera.identity();
    if body::has_no_bank_path(&identity.model) {
        return Err(MapStop::NoBankPath(identity.model.clone()));
    }
    if identity.serial.is_empty() {
        return Err(MapStop::NoSerial);
    }
    let live_before = live::read(camera)?;
    let selector_before = match camera.read(SELECTOR)? {
        Reading::Value(bytes) => bank::as_u16(&bytes).ok_or(MapStop::SelectorUnreadable)?,
        Reading::Refused(ResponseCode::DEVICE_PROP_NOT_SUPPORTED) => return Err(MapStop::NoBankBlock),
        _ => return Err(MapStop::SelectorUnreadable),
    };
    let mut banks = 0;
    let walked = (1..=MOST_BANKS).try_for_each(|bank| match camera.select(bank) {
        Ok(true) => {
            banks = bank;
            answers_every_property(camera, bank).map_err(Some)
        }
        Ok(false) => Err(None),
        Err(stop) => Err(Some(stop)),
    });
    let put_back = match &walked {
        Err(Some(stop)) if stop.sends_nothing_more() => Ok(()),
        _ if banks == 0 => Ok(()),
        _ => camera.select_or_stop(selector_before),
    };
    if let Err(Some(stop)) = walked {
        return Err(stop);
    }
    put_back?;
    if banks == 0 {
        return Err(MapStop::NoBanks);
    }
    let live_after = live::read(camera)?;
    Ok(Walk { selector_before, banks, live_before, live_after })
}

fn answers_every_property(camera: &mut BankCamera, bank: u16) -> Result<(), MapStop> {
    for code in PROPERTIES {
        match camera.read(code)? {
            Reading::Value(bytes) if bytes.len() == 2 => {}
            Reading::Refused(ResponseCode::DEVICE_PROP_NOT_SUPPORTED) => {}
            _ => return Err(MapStop::BankNotRead { bank, code }),
        }
    }
    Ok(())
}

fn check_request(request: Request, banks: u16) -> Result<(), MapStop> {
    if !(1..=banks).contains(&request.bank) {
        return Err(MapStop::BankOutOfRange { bank: request.bank, banks });
    }
    match request.check_bank {
        Some(check_bank) if check_bank == request.bank || !(1..=banks).contains(&check_bank) => {
            Err(MapStop::CheckBankInvalid { check_bank, banks })
        }
        _ => Ok(()),
    }
}

/// The run's `meta` in `steps.json`: `settings_mapper.py`'s, with the tool and transport after it.
fn meta(camera: &Camera, request: Request, bank_count: u16) -> Map<String, Value> {
    let identity = camera.identity();
    let transport = camera.transport_kind();
    let value = json!({
        "model": identity.model,
        "firmware": identity.firmware,
        "bank": request.bank,
        "bank_count": bank_count,
        "check_bank": request.check_bank,
        "sweep": request.level.name(),
        "session_mode": transport.session_mode(),
        "auto_update": request.auto_update.name(),
        "note": null,
        "plan": plan::keys(),
        "completed": false,
        "stopped_reason": null,
        "started": run_folder::today(),
        "tool": env!("CARGO_PKG_NAME"),
        "tool_version": env!("CARGO_PKG_VERSION"),
        "transport": transport.name(),
        "simulated": transport == TransportKind::Simulated,
    });
    let Value::Object(map) = value else { unreachable!("json! of an object literal is an object") };
    map
}

/// The downloads and steps, in `settings_mapper.py`'s `steps.json` shape.
#[derive(Default)]
struct Steps {
    files: Vec<Value>,
    steps: Vec<Value>,
    first_size: Option<usize>,
}

impl Steps {
    fn add(&mut self, step: Value) {
        let Value::Object(mut step) = step else { unreachable!("steps are objects") };
        step.insert("idx".into(), self.steps.len().into());
        self.steps.push(Value::Object(step));
    }
}

struct Session<'a> {
    camera: BankCamera,
    live: Live,
    folder: RunFolder,
    /// What the run keeps on this computer only: the true first download and the bank backups.
    private_run: PathBuf,
    raw: RawFiles,
    request: Request,
    meta: Map<String, Value>,
    steps: Steps,
    /// Every bank the map read before writing to it; the map's own bank first.
    snapshots: Vec<Snapshot>,
    /// The toning tests run so far.
    toning: Vec<Axis>,
    writes: usize,
    planned: usize,
    stage: Stage,
    stop: &'a AtomicBool,
    progress: &'a mut dyn FnMut(Progress),
}

impl Session<'_> {
    fn run_plan(&mut self) -> Result<(), MapStop> {
        self.report(Stage::Baseline);
        let first = self.download("baseline 1".into(), true)?;
        let second = self.download("baseline 2".into(), false)?;
        let third = self.download("baseline 3".into(), true)?;
        self.steps.add(json!({"kind": "baseline", "file": first}));
        self.steps.add(json!({"kind": "noop", "file": second, "prev_file": first}));
        self.steps.add(json!({"kind": "noop", "file": third, "prev_file": second}));
        self.save()?;
        self.read_banks()?;
        self.write_names()?;
        self.save()?;
        for sweep in plan::sweeps() {
            match sweep.live_override {
                Some(live) => self.run_toning(&sweep, live)?,
                None => {
                    self.with_restored_bank(self.request.bank, |session, changes| session.run_sweep(&sweep, changes))?
                }
            }
            self.save()?;
        }
        for &mode in plan::shift_modes(self.request.level) {
            self.step_shifts(mode)?;
        }
        self.save()?;
        if let Some(check_bank) = self.request.check_bank {
            self.write_check_name(check_bank)?;
            self.save()?;
        }
        Ok(())
    }

    /// Reads every bank the map will write to and saves a backup of each before the first write.
    fn read_banks(&mut self) -> Result<(), MapStop> {
        self.live.remember()?;
        let banks = [Some(self.request.bank), self.request.check_bank];
        for bank in banks.into_iter().flatten() {
            let snapshot = self.camera.snapshot(bank)?;
            let backup = snapshot.backup(self.camera.camera.identity(), Local::now());
            let text = serde_json::to_string_pretty(&backup).map_err(io::Error::other)? + "\n";
            run_folder::write_private(&run_folder::backup_path(&self.private_run, bank.into()), text.as_bytes())?;
            self.snapshots.push(snapshot);
        }
        self.camera.select_or_stop(self.request.bank)
    }

    fn snapshot(&self, bank: u16) -> Snapshot {
        self.snapshots.iter().find(|snapshot| snapshot.bank == bank).expect("every bank written is read first").clone()
    }

    /// Runs `part`, then puts back what it changed in `bank` and checks the bank. A stop from
    /// `part` comes back after the bank is put back, or at once when the camera can't be sent
    /// anything; a failure to put the bank back comes back in its place.
    fn with_restored_bank(
        &mut self,
        bank: u16,
        part: impl FnOnce(&mut Self, &mut Changes) -> Result<(), MapStop>,
    ) -> Result<(), MapStop> {
        let snapshot = self.snapshot(bank);
        let mut changes = Changes::default();
        let outcome = part(self, &mut changes);
        if outcome.as_ref().is_err_and(MapStop::sends_nothing_more) {
            return outcome;
        }
        self.camera.put_back(&snapshot, &changes)?;
        outcome
    }

    fn write_names(&mut self) -> Result<(), MapStop> {
        self.check_for_stop()?;
        self.report(Stage::Names);
        let name = self.snapshot(self.request.bank).name;
        self.with_restored_bank(self.request.bank, |session, changes| {
            changes.remember(NAME, &name);
            let mut last = session.download("reference name".into(), true)?;
            session.steps.add(json!({"kind": "reference", "property": "name", "key": "name", "file": last}));
            for text in plan::NAME_PROBES {
                session.check_for_stop()?;
                let (answer, outcome) = session.write_name(text)?;
                let file = match answer {
                    WriteAnswer::Accepted => Some(session.download(format!("name {} chars", text.len()), true)?),
                    WriteAnswer::Refused(_) => None,
                };
                session.steps.add(json!({
                    "kind": "name", "property": "name", "key": "name", "text": text,
                    "rc": response_name(answer), "outcome": outcome, "file": file,
                    "prev_file": file.map(|_| last),
                }));
                last = file.unwrap_or(last);
            }
            Ok(())
        })
    }

    /// Writes `text` as the selected bank's name and reads it back.
    fn write_name(&mut self, text: &str) -> Result<(WriteAnswer, &'static str), MapStop> {
        self.count_write();
        let answer = self.camera.write(NAME, &ptp::encode_string(text))?;
        let read = match self.camera.read(NAME)? {
            Reading::Value(bytes) => ptp::decode_string(&bytes).ok(),
            _ => None,
        };
        let outcome = match (answer, read) {
            (WriteAnswer::Refused(_), _) => "refused",
            (_, None) => "unavailable",
            (_, Some(read)) if read == text => "matched",
            _ => "mismatched",
        };
        Ok((answer, outcome))
    }

    fn run_sweep(&mut self, sweep: &Sweep, changes: &mut Changes) -> Result<(), MapStop> {
        let Some(ready) = self.prepare_sweep(sweep, changes)? else { return Ok(()) };
        let reference = self.download(format!("reference {}", sweep.key), true)?;
        self.steps.add(json!({
            "kind": "reference", "property": code_name(sweep.code), "key": sweep.key,
            "wire": bank::as_u16(&ready.original), "file": reference, "preconditions": ready.preconditions,
        }));
        self.sweep_values(sweep, reference, None)
    }

    /// Sets `sweep`'s preconditions and readies its property for a change. None, with a skip
    /// recorded, when the camera won't have the sweep.
    fn prepare_sweep(&mut self, sweep: &Sweep, changes: &mut Changes) -> Result<Option<Ready>, MapStop> {
        self.check_for_stop()?;
        if sweep.code == GRAIN && matches!(self.snapshot(self.request.bank).value(GRAIN), Some(6 | 7)) {
            self.skip(sweep, "the bank's grain is Off with a remembered size, which this tool can't restore exactly; set the bank's grain to any On value in the camera menu to map grain".into(), None);
            return Ok(None);
        }
        self.report(Stage::Sweep(sweep.code));
        let Some(preconditions) = self.set_preconditions(sweep, changes)? else { return Ok(None) };
        let original = match self.camera.read(sweep.code)? {
            Reading::Value(bytes) if bytes.len() == 2 => bytes,
            Reading::Refused(code) => {
                self.skip(sweep, format!("value unreadable: {code}"), None);
                return Ok(None);
            }
            Reading::Value(_) | Reading::Empty => {
                self.skip(sweep, format!("value unreadable: {}", ResponseCode::OK), None);
                return Ok(None);
            }
        };
        if let Readiness::HeldValueRefused(code) = self.camera.prepare_change(sweep.code, &original, changes)? {
            self.skip(sweep, format!("held value refused: {code}"), None);
            return Ok(None);
        }
        Ok(Some(Ready { preconditions, original }))
    }

    /// Writes each of `sweep`'s values, with a download after each the camera takes. `last` is the
    /// download the first is compared with. The camera is kept at `live`, when given, as its live
    /// film simulation; the sweep ends early, with a skip recorded, once it won't take that.
    fn sweep_values(&mut self, sweep: &Sweep, mut last: usize, live: Option<u16>) -> Result<(), MapStop> {
        for &value in sweep.values(self.request.level) {
            self.check_for_stop()?;
            self.count_write();
            let check = self.camera.write_and_check(sweep.code, value)?;
            let file = match check.answer {
                WriteAnswer::Accepted => Some(self.download(format!("{} {}", sweep.key, hex(value.into())), true)?),
                WriteAnswer::Refused(_) => None,
            };
            let mut step = json!({
                "kind": "write", "property": code_name(sweep.code), "key": sweep.key, "wire": value,
                "file": file, "prev_file": file.map(|_| last),
            });
            extend(&mut step, write_row(&check, sweep.code, value));
            self.steps.add(step);
            last = file.unwrap_or(last);
            // A download starts a new session, which may change the live film simulation.
            if let (Some(_), Some(live)) = (file, live)
                && !self.hold_live(sweep, live)?
            {
                self.skip(sweep, "the camera didn't keep the live film simulation the test sets".into(), None);
                return Ok(());
            }
        }
        Ok(())
    }

    /// Sets `live` again as the live film simulation when a download changed it, and records the
    /// step when it did. False when the camera didn't take it.
    fn hold_live(&mut self, sweep: &Sweep, live: u16) -> Result<bool, MapStop> {
        let established = self.live.establish(&mut self.camera, live, "after a download")?;
        if !established.already_held {
            let mut step = established.step;
            extend(&mut step, json!({"key": sweep.key}));
            self.steps.add(step);
        }
        Ok(established.ok)
    }

    /// Sets the sweep's preconditions, as `settings_mapper.py` records them; None, with a skip
    /// recorded, when the camera refused one.
    fn set_preconditions(&mut self, sweep: &Sweep, changes: &mut Changes) -> Result<Option<Value>, MapStop> {
        let mut set = Map::new();
        for &(code, wire) in sweep.preconditions {
            let answer = self.camera.set(code, wire, changes)?;
            let read = self.camera.read_u16(code)?;
            let (response, outcome, ok) = match answer {
                SetAnswer::AlreadyHeld => (None, "already held", true),
                SetAnswer::Accepted => (
                    Some(ResponseCode::OK),
                    if read == Some(wire) { "matched" } else { "mismatched" },
                    read == Some(wire),
                ),
                SetAnswer::Refused(code) => (Some(code), "refused", false),
                SetAnswer::Unreadable(code) => (code, "unavailable", false),
                SetAnswer::HeldValueRefused(code) => (Some(code), "held value refused", false),
            };
            let entry = json!({"wire": wire, "rc": response.map(|code| hex(code.0.into())), "read": read, "outcome": outcome, "ok": ok});
            set.insert(code_name(code), entry);
            if !ok {
                self.skip(sweep, "precondition refused".into(), Some(Value::Object(set)));
                return Ok(None);
            }
        }
        Ok(Some(Value::Object(set)))
    }

    fn skip(&mut self, sweep: &Sweep, reason: String, preconditions: Option<Value>) {
        let mut step = json!({"kind": "skip", "property": code_name(sweep.code), "key": sweep.key, "reason": reason});
        if let Some(preconditions) = preconditions {
            extend(&mut step, json!({"preconditions": preconditions}));
        }
        self.steps.add(step);
    }

    /// One step of each white balance shift under `mode`, each with a download before and after.
    fn step_shifts(&mut self, mode: u16) -> Result<(), MapStop> {
        self.check_for_stop()?;
        self.report(Stage::Shifts(mode));
        self.with_restored_bank(self.request.bank, |session, changes| {
            let answer = session.camera.set(WHITE_BALANCE, mode, changes)?;
            if !matches!(answer, SetAnswer::Accepted | SetAnswer::AlreadyHeld) {
                let read = session.camera.read_u16(WHITE_BALANCE)?;
                let response = match answer {
                    SetAnswer::Refused(code) | SetAnswer::HeldValueRefused(code) => Some(code),
                    SetAnswer::Unreadable(code) => code,
                    SetAnswer::Accepted | SetAnswer::AlreadyHeld => None,
                };
                session.steps.add(json!({
                    "kind": "skip", "property": "wb_shift_entries", "mode": hex(mode.into()), "reason": "mode refused",
                    "rc": response.map(|code| hex(code.0.into())), "read": read, "outcome": "refused", "ok": false,
                }));
                return Ok(());
            }
            for code in [plan::SHIFT_RED, plan::SHIFT_BLUE] {
                let held = match session.camera.read(code)? {
                    Reading::Value(bytes) if bytes.len() == 2 => bytes,
                    _ => {
                        session.steps.add(json!({"kind": "skip", "property": code_name(code), "mode": hex(mode.into()), "reason": "shift unreadable"}));
                        continue;
                    }
                };
                changes.remember(code, &held);
                let shift = bank::as_u16(&held).expect("two bytes") as i16;
                // One step, inward from the top of the −9…+9 scale.
                let target = (if shift < 9 { shift + 1 } else { shift - 1 }) as u16;
                let reference = session.download(format!("wb entry ref {} {}", hex(mode.into()), code_name(code)), true)?;
                session.check_for_stop()?;
                session.count_write();
                let check = session.camera.write_and_check(code, target)?;
                let file = match check.answer {
                    WriteAnswer::Accepted => Some(session.download(format!("wb entry {} {}", hex(mode.into()), code_name(code)), true)?),
                    WriteAnswer::Refused(_) => None,
                };
                let mut step = json!({
                    "kind": "wb_entry", "property": code_name(code), "mode": hex(mode.into()), "wire": target,
                    "file": file, "prev_file": file.map(|_| reference), "ref": reference,
                });
                extend(&mut step, write_row(&check, code, target));
                session.steps.add(step);
            }
            Ok(())
        })
    }

    /// A name in a second bank, to measure the distance between banks.
    fn write_check_name(&mut self, check_bank: u16) -> Result<(), MapStop> {
        self.check_for_stop()?;
        self.report(Stage::CheckBank);
        if !self.camera.select(check_bank)? {
            self.steps.add(json!({"kind": "skip", "property": "check_name", "bank": check_bank, "reason": "selecting the check bank was refused"}));
            return Ok(());
        }
        let name = self.snapshot(check_bank).name;
        self.with_restored_bank(check_bank, |session, changes| {
            changes.remember(NAME, &name);
            let reference = session.download("check bank ref".into(), true)?;
            session.check_for_stop()?;
            session.count_write();
            let answer = session.camera.write(NAME, &ptp::encode_string(plan::CHECK_NAME))?;
            let file = match answer {
                WriteAnswer::Accepted => Some(session.download("check bank name".into(), true)?),
                WriteAnswer::Refused(_) => None,
            };
            session.steps.add(json!({
                "kind": "check_name", "property": "name", "bank": check_bank, "text": plan::CHECK_NAME,
                "rc": response_name(answer), "file": file, "prev_file": file.map(|_| reference),
            }));
            Ok(())
        })?;
        self.camera.select_or_stop(self.request.bank)
    }

    /// Downloads the settings file into `raw/`, after a new session when `fresh`.
    fn download(&mut self, purpose: String, fresh: bool) -> Result<usize, MapStop> {
        self.download_bytes(purpose, fresh).map(|(id, _)| id)
    }

    /// `download`, with the file as the camera gave it, before anything is withheld from it.
    fn download_bytes(&mut self, purpose: String, fresh: bool) -> Result<(usize, Vec<u8>), MapStop> {
        if fresh {
            self.camera.renew_session()?;
        }
        let download = self.camera.camera.download_settings_file()?;
        let size = download.bytes.len();
        let expected = *self.steps.first_size.get_or_insert(size);
        if size != expected {
            return Err(MapStop::DownloadSizeChanged { expected, received: size });
        }
        let written = self.raw.write(&download.bytes, &plan::TOOL_TEXT)?;
        let mut file = json!({
            "id": written.id, "purpose": purpose, "size": size,
            "object_format": download.object_info.object_format,
            "object_size": download.object_info.object_size,
            "size_matches_object_info": download.size_matches_object_info(),
        });
        if written.withheld_changes > 0 {
            file["withheld_changes"] = written.withheld_changes.into();
        }
        self.steps.files.push(file);
        Ok((written.id, download.bytes))
    }

    /// After the plan, or a stop that leaves the camera reachable: the banks checked, the selector
    /// put back, and, for a map that completed, the final downloads.
    fn finish(mut self, outcome: Result<(), MapStop>, selector_before: u16) -> Result<Finished, Stopped> {
        let mut outcome = outcome;
        let quiet = |outcome: &Result<(), MapStop>| outcome.as_ref().is_err_and(MapStop::sends_nothing_more);
        if !quiet(&outcome) {
            let selected = self.camera.select_or_stop(selector_before);
            outcome = outcome.and(selected);
        }
        // Before the final downloads, so that they hold the camera as the map leaves it.
        if !quiet(&outcome) {
            let settled = self.live.settle(&mut self.camera);
            outcome = outcome.and(self.live_checked(settled));
        }
        if outcome.is_ok() {
            outcome = self.download_final();
        }
        // The banks are read after the selector and the live film simulation went back, so that
        // nothing the map sent comes between their last write and this reading. Reading them moves
        // the selector, which goes back again.
        let read: Vec<u16> = self.snapshots.iter().map(|snapshot| snapshot.bank).collect();
        let banks = if self.snapshots.is_empty() {
            BankState::Untouched
        } else if quiet(&outcome) {
            BankState::Unknown(read)
        } else {
            match self.check_banks(selector_before) {
                Ok(Checked { banks, changed }) => {
                    outcome = outcome.and(changed.map_or(Ok(()), |code| Err(MapStop::RestoreMismatch(code))));
                    banks
                }
                Err(stop) => {
                    outcome = outcome.and(Err(stop));
                    BankState::Unknown(read)
                }
            }
        };
        // Last, since the final downloads each start a new session and the check above selects
        // banks: the saved value is kept until this reading finds the property as it was.
        if !quiet(&outcome) {
            let confirmed = self.live.confirm(&mut self.camera);
            outcome = outcome.and(self.live_checked(confirmed));
        }
        self.meta.insert("completed".into(), outcome.is_ok().into());
        self.meta.insert("banks".into(), banks.name().into());
        self.meta.insert("live_film_simulation".into(), self.live.meta());
        self.meta.insert("toning_tests".into(), self.toning.iter().map(Axis::record).collect());
        if let Err(stop) = &outcome {
            self.meta.insert("stopped_reason".into(), stop.to_string().into());
        }
        self.meta.insert("downloads".into(), self.steps.files.len().into());
        self.meta.insert("finished".into(), run_folder::today().into());
        let saved = self.save().and_then(|()| {
            let transcript = json!({"meta": self.meta, "transactions": self.camera.camera.transcript()});
            self.folder.write_json("transcript.json", &transcript)
        });
        let folder = self.folder.path().to_path_buf();
        let stop = match (outcome, saved) {
            (Ok(()), Ok(())) => return Ok(Finished { summary: self.summary(), folder }),
            (Err(stop), _) => stop,
            (Ok(()), Err(error)) => error.into(),
        };
        let live = self.live.state();
        Err(Stopped { stop, folder: Some(folder), banks, live, writes: self.writes, planned: self.planned })
    }

    /// Records the step of a reading that found another live film simulation than
    /// before the map; a stop when it wasn't put back.
    fn live_checked(&mut self, checked: Result<Option<(Value, bool)>, MapStop>) -> Result<(), MapStop> {
        let Some((step, back)) = checked? else { return Ok(()) };
        self.steps.add(step);
        if back { Ok(()) } else { Err(MapStop::LiveNotPutBack) }
    }

    /// Reads each bank the map wrote to again, against its snapshot, then selects `selector`.
    fn check_banks(&mut self, selector: u16) -> Result<Checked, MapStop> {
        let mut not_put_back = Vec::new();
        let mut changed = None;
        for snapshot in self.snapshots.clone() {
            self.camera.select_or_stop(snapshot.bank)?;
            if let Some(code) = self.camera.first_difference(&snapshot)? {
                not_put_back.push(snapshot.bank);
                changed = changed.or(Some(code));
            }
        }
        self.camera.select_or_stop(selector)?;
        let banks = if not_put_back.is_empty() { BankState::PutBack } else { BankState::NotPutBack(not_put_back) };
        Ok(Checked { banks, changed })
    }

    fn download_final(&mut self) -> Result<(), MapStop> {
        self.report(Stage::FinalDownloads);
        let first = self.download("final 1".into(), true)?;
        let second = self.download("final 2".into(), false)?;
        self.steps.add(json!({"kind": "final", "file": first}));
        self.steps.add(json!({"kind": "noop", "file": second, "prev_file": first}));
        Ok(())
    }

    fn summary(&self) -> Summary {
        let identity = self.camera.camera.identity();
        let kind = |step: &Value, kind: &str| step["kind"] == kind;
        Summary {
            model: identity.model.clone(),
            firmware: identity.firmware.clone(),
            bank: self.request.bank,
            check_bank: self.request.check_bank,
            downloads: self.steps.files.len(),
            writes: self.writes,
            refused: self.steps.steps.iter().filter(|step| kind(step, "write") && step["rc"] != "0x2001").count(),
            live_held_back: self.live.held_back(),
            toning: self.toning.clone(),
            skipped: self
                .steps
                .steps
                .iter()
                .filter(|step| kind(step, "skip"))
                .map(|step| {
                    let what = step.get("key").or(step.get("mode")).or(step.get("property")).unwrap_or(&Value::Null);
                    (
                        what.as_str().unwrap_or_default().to_owned(),
                        step["reason"].as_str().unwrap_or_default().to_owned(),
                    )
                })
                .collect(),
        }
    }

    fn save(&mut self) -> io::Result<()> {
        self.raw.record(&mut self.meta);
        let document = json!({"meta": self.meta, "files": self.steps.files, "steps": self.steps.steps});
        self.folder.write_json("steps.json", &document)
    }

    fn check_for_stop(&self) -> Result<(), MapStop> {
        if self.stop.load(Ordering::Relaxed) {
            return Err(MapStop::Requested);
        }
        Ok(())
    }

    fn report(&mut self, stage: Stage) {
        self.stage = stage;
        (self.progress)(Progress { stage: self.stage.clone(), writes: self.writes, planned: self.planned });
    }

    fn count_write(&mut self) {
        self.writes += 1;
        (self.progress)(Progress { stage: self.stage.clone(), writes: self.writes, planned: self.planned });
    }
}

/// `settings_mapper.py`'s `rc`, `read`, `outcome` and `ok` for a write.
fn write_row(check: &WriteCheck, code: u16, wrote: u16) -> Value {
    json!({
        "rc": hex(check.response().0.into()),
        "read": check.read,
        "outcome": check.outcome(code, wrote),
        "ok": check.ok(code, wrote),
    })
}

fn response_name(answer: WriteAnswer) -> String {
    let code = match answer {
        WriteAnswer::Accepted => ResponseCode::OK,
        WriteAnswer::Refused(code) => code,
    };
    hex(code.0.into())
}

fn extend(step: &mut Value, more: Value) {
    if let (Value::Object(step), Value::Object(more)) = (step, more) {
        step.extend(more);
    }
}
