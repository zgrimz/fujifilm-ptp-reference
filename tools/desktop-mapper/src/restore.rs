//! Putting a bank back from a map's backup, after a map that couldn't put it back itself.
//!
//! The camera must be the one the map ran on: the same model and firmware as the backup, and the
//! same keyed serial hash ([`crate::serial_hash`]) as the run recorded. Where either side has no
//! hash, nothing shows it is the same camera, so nothing is written.
//!
//! The bank is written back in `bankprobe.py restore`'s order, which follows the dependencies
//! between its settings, and then every setting and the name are read and checked. Toning goes
//! back before that: a bank takes it only under a monochrome simulation, and a map's toning sweeps
//! put one in a bank whose own simulation is a colour one.
//!
//! After the banks the live film simulation goes back ([`crate::live`]), and the selector last.
//! Then every bank is read once more and the selector's bank selected again, and the live film
//! simulation is read last; the value saved for it is kept until that reading finds it as it was.
//!
//! Each attempt is recorded in the run folder's `restore.json`, with the attempts before it. A run
//! stays listed until one of them read everything back as it was, or the operator chose to leave
//! the camera as it is.

use std::collections::BTreeMap;
use std::fmt;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use serde_json::{Value, json};

use crate::bank::{self, BankCamera, NAME, SELECTOR, Snapshot};
use crate::camera::{Camera, CameraError, Reading};
use crate::live;
use crate::map::MapStop;
use crate::plan;
use crate::ptp;
use crate::run_folder::{self, Storage};
use crate::serial_hash::{self, SameCamera, SerialHash};
use crate::transport::Connector;

const RESTORE_FILE: &str = "restore.json";
const MONO_WITH_TONING: [u16; 8] = [6, 7, 8, 9, 12, 13, 14, 15];
const SEPIA: u16 = 10;
const FILM_SIMULATION: u16 = 0xD192;
const TONING: [u16; 2] = [0xD193, 0xD194];
const KELVIN: u16 = 0x8007;
const DYNAMIC_RANGE: u16 = 0xD190;
const D_RANGE_PRIORITY: u16 = 0xD191;
const GRAIN: u16 = 0xD195;
/// Writes to these need D-Range Priority off (record `docs/04-custom-slots.md`).
const NEED_PRIORITY_OFF: [u16; 4] = [0xD190, 0xD191, 0xD19D, 0xD19E];

/// A map run whose banks may not be as they were before it.
#[derive(Clone, Debug)]
pub struct RunToRestore {
    pub folder: PathBuf,
    pub model: String,
    pub firmware: String,
    /// The banks as the map found them, the map's own bank first.
    pub backups: Vec<Snapshot>,
    /// The bank the selector was on before the map, when the run recorded it.
    pub selector_before: Option<u16>,
    /// The camera's serial hash, when the run recorded one.
    pub serial_hash: Option<SerialHash>,
    /// The live film simulation before the map, when the map's last reading didn't find the
    /// camera holding it.
    pub live: Option<live::Pending>,
}

impl RunToRestore {
    pub fn banks(&self) -> Vec<u16> {
        self.backups.iter().map(|backup| backup.bank).collect()
    }

    /// Reads what the map run in `folder` recorded about the camera, and its backups from the
    /// tool's private folder `private`.
    pub fn read(folder: &Path, private: &Path) -> Result<RunToRestore, RestoreStop> {
        let unreadable = |what: &str| RestoreStop::RunUnreadable(what.to_owned());
        let steps = read_json(&folder.join("steps.json")).ok_or_else(|| unreadable("steps.json"))?;
        let meta = &steps["meta"];
        let text = |key: &str| meta[key].as_str().map(str::to_owned).ok_or_else(|| unreadable(key));
        let mut backups = Vec::new();
        for bank in [meta["bank"].as_u64(), meta["check_bank"].as_u64()].into_iter().flatten() {
            let path = run_folder::backup_path(&run_folder::private_run(private, folder), bank);
            if !path.exists() {
                continue;
            }
            let backup = read_json(&path).ok_or_else(|| unreadable("a backup"))?;
            backups.push(Snapshot::from_backup(&backup).map_err(RestoreStop::RunUnreadable)?);
        }
        if backups.is_empty() {
            return Err(unreadable("this computer's backups of the banks"));
        }
        let selector_before = meta["selector_before"]
            .as_u64()
            .and_then(|bank| u16::try_from(bank).ok())
            .or_else(|| first_selector_read(folder));
        Ok(RunToRestore {
            folder: folder.to_path_buf(),
            model: text("model")?,
            firmware: text("firmware")?,
            backups,
            selector_before,
            serial_hash: meta.as_object().and_then(SerialHash::recorded_in),
            live: live::pending(&run_folder::private_run(private, folder)),
        })
    }
}

/// The selector's first reading in the transcript, for a run that predates `selector_before`.
fn first_selector_read(folder: &Path) -> Option<u16> {
    let transcript = read_json(&folder.join("transcript.json"))?;
    let selector = bank::code_name(SELECTOR);
    let first = transcript["transactions"].as_array()?.iter().find(|transaction| {
        transaction["operation"] == "GetDevicePropValue" && transaction["params"][0] == selector.as_str()
    })?;
    let bytes = hex_bytes(first["data_in"].as_str()?)?;
    bank::as_u16(&bytes)
}

fn read_json(path: &Path) -> Option<Value> {
    serde_json::from_str(&fs::read_to_string(path).ok()?).ok()
}

pub(crate) fn hex_bytes(text: &str) -> Option<Vec<u8>> {
    if !text.len().is_multiple_of(2) {
        return None;
    }
    (0..text.len()).step_by(2).map(|at| u8::from_str_radix(text.get(at..at + 2)?, 16).ok()).collect()
}

/// The map runs under `storage.runs` whose banks may not be as they were, oldest first: runs that
/// didn't end with their banks checked, or whose restore didn't read everything back, and that
/// haven't been left as they are since.
/// A run whose backups aren't on this computer can't be restored here, and isn't listed.
pub fn runs_to_restore(storage: &Storage) -> Vec<RunToRestore> {
    let Ok(entries) = fs::read_dir(&storage.runs) else { return Vec::new() };
    let mut folders: Vec<PathBuf> = entries
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| path.file_name().is_some_and(|name| name.to_string_lossy().starts_with("map-")))
        .filter(|path| may_need_restoring(path, &storage.private_run(path)))
        .collect();
    folders.sort();
    folders.iter().filter_map(|folder| RunToRestore::read(folder, &storage.private).ok()).collect()
}

fn may_need_restoring(folder: &Path, private_run: &Path) -> bool {
    if !private_run.join(run_folder::BACKUPS).is_dir() {
        return false;
    }
    match read_json(&folder.join(RESTORE_FILE)).map(|record| settled(&record)) {
        Some(true) => return false,
        // An attempt that didn't finish the job, whatever the map itself recorded.
        Some(false) => return true,
        None => {}
    }
    // A bank that reads as before says nothing of the live film simulation.
    if live::pending(private_run).is_some() {
        return true;
    }
    let Some(steps) = read_json(&folder.join("steps.json")) else { return true };
    let meta = &steps["meta"];
    match meta["banks"].as_str() {
        Some(banks) => !["untouched", "put back"].contains(&banks),
        // A run from before the map recorded its banks: only a completed one checked them.
        None => meta["completed"] != true,
    }
}

/// How an attempt to put a run's camera back ended, as `restore.json` records it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome {
    /// Everything read back as it was before the map.
    Restored,
    /// Some banks, or the live film simulation, read back as before; others didn't.
    PartlyRestored,
    /// Nothing the run had to put back read as before.
    NotRestored,
    /// The camera stopped answering, or the restore stopped, partway.
    Interrupted,
    /// The operator chose to leave the camera as it is.
    LeftAsTheyAre,
}

impl Outcome {
    pub fn name(self) -> &'static str {
        match self {
            Outcome::Restored => "restored",
            Outcome::PartlyRestored => "partly restored",
            Outcome::NotRestored => "not restored",
            Outcome::Interrupted => "interrupted",
            Outcome::LeftAsTheyAre => "left as they are",
        }
    }
}

/// Whether a `restore.json` ends the matter: the operator left the camera as it is, or a restore
/// read everything back. A record from before attempts had outcomes says "restored" whatever it
/// read back, so its readings decide.
fn settled(record: &Value) -> bool {
    let decision = record["decision"].as_str();
    if decision == Some(Outcome::LeftAsTheyAre.name()) {
        return true;
    }
    let all_read_back = record["banks"].as_array().is_some_and(|banks| {
        banks.iter().all(|bank| bank["different"].as_array().is_some_and(|different| different.is_empty()))
    });
    decision == Some(Outcome::Restored.name()) && all_read_back && record["live_film_simulation_put_back"] != false
}

/// Records that the operator chose to leave the run's banks as they are now.
pub fn leave_as_they_are(run: &RunToRestore) -> io::Result<()> {
    let record = json!({"decision": Outcome::LeftAsTheyAre.name(), "banks": run.banks(), "when": run_folder::today()});
    write_record(&run.folder, record)
}

/// How one bank's restore ended.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BankRestored {
    pub bank: u16,
    /// The settings that don't read back exactly as the backup holds them. Grain Off can read back
    /// with another remembered size, which `semantic` lists instead.
    pub different: Vec<u16>,
    pub semantic: Vec<u16>,
}

impl BankRestored {
    pub fn exact(&self) -> bool {
        self.different.is_empty() && self.semantic.is_empty()
    }
}

#[derive(Clone, Debug)]
pub struct Restored {
    pub banks: Vec<BankRestored>,
    /// The bank the selector was put back on, when the run recorded one.
    pub selector: Option<u16>,
    /// Where the live film simulation was left, when the map's last
    /// reading didn't find it as before.
    pub live: Option<LiveRestored>,
}

/// Where a restore left the live film simulation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LiveRestored {
    /// It reads as it did before the map.
    Back,
    /// The restore wrote it, and it doesn't read as before, or the bank's own didn't stay.
    NotBack,
    /// It doesn't read as before, and the restore doesn't write it: the map couldn't either.
    LeftToTheOperator,
}

impl LiveRestored {
    /// As `restore.json` records it.
    pub fn name(self) -> &'static str {
        match self {
            LiveRestored::Back => "put back",
            LiveRestored::NotBack => "not put back",
            LiveRestored::LeftToTheOperator => "left to the operator",
        }
    }
}

impl Restored {
    pub fn all_back(&self) -> bool {
        self.outcome() == Outcome::Restored
    }

    pub fn outcome(&self) -> Outcome {
        let banks = self.banks.iter().map(|bank| bank.different.is_empty());
        let back: Vec<bool> = banks.chain(self.live.map(|live| live == LiveRestored::Back)).collect();
        if back.iter().all(|&back| back) {
            Outcome::Restored
        } else if back.iter().any(|&back| back) {
            Outcome::PartlyRestored
        } else {
            Outcome::NotRestored
        }
    }
}

/// Why the connected camera can't be shown to be the one the map ran on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Unconfirmed {
    /// The run recorded no serial hash.
    RunHasNoHash,
    /// This computer has no serial hash key, so the connected camera's serial can't be hashed.
    NoKey,
    /// The connected camera reports no serial number.
    NoSerial,
}

/// Why a restore couldn't finish.
#[derive(Debug)]
pub enum RestoreStop {
    RunUnreadable(String),
    /// The connected camera isn't the one the map ran on.
    NotTheSameCamera,
    /// Nothing shows the connected camera is the one the map ran on.
    CameraUnconfirmed(Unconfirmed),
    Camera(MapStop),
    Folder(io::Error),
}

impl RestoreStop {
    pub fn advice(&self) -> Option<String> {
        match self {
            RestoreStop::NotTheSameCamera => Some("Connect the camera the map ran on, then try again.".into()),
            RestoreStop::CameraUnconfirmed(_) => Some(
                "Put the bank's settings back in the camera's menu, or ask whoever gave you this program for help."
                    .into(),
            ),
            RestoreStop::Camera(MapStop::Camera(error)) if !error.camera_still_reachable() => Some(
                "Turn the camera off and on again, check that the cable is in and the USB setting is USB RAW \
                 CONV./BACKUP RESTORE, then try again."
                    .into(),
            ),
            RestoreStop::Camera(stop) => stop.advice(),
            _ => None,
        }
    }
}

impl From<MapStop> for RestoreStop {
    fn from(stop: MapStop) -> RestoreStop {
        RestoreStop::Camera(stop)
    }
}

impl From<CameraError> for RestoreStop {
    fn from(error: CameraError) -> RestoreStop {
        RestoreStop::Camera(MapStop::Camera(error))
    }
}

impl From<io::Error> for RestoreStop {
    fn from(error: io::Error) -> RestoreStop {
        RestoreStop::Folder(error)
    }
}

impl fmt::Display for RestoreStop {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            RestoreStop::RunUnreadable(what) => write!(f, "The run folder's {what} couldn't be read."),
            RestoreStop::NotTheSameCamera => {
                f.write_str("This isn't the camera the map ran on, so nothing was written.")
            }
            RestoreStop::CameraUnconfirmed(why) => {
                let reason = match why {
                    Unconfirmed::RunHasNoHash => "the map didn't record which camera it ran on",
                    Unconfirmed::NoKey => {
                        "this computer no longer has the key the map used to record which camera it ran on"
                    }
                    Unconfirmed::NoSerial => "the camera doesn't report its serial number",
                };
                write!(f, "Nothing shows this is the camera the map ran on: {reason}. Nothing was written.")
            }
            RestoreStop::Camera(stop) => stop.fmt(f),
            RestoreStop::Folder(error) => write!(f, "The result couldn't be saved: {error}"),
        }
    }
}

/// Connects to the camera, checks it's the one `run` mapped, with the serial hash key in `private`,
/// and writes each bank back from its backup. Once the camera is confirmed, the attempt is recorded
/// in the run folder's `restore.json`, however it ends; only `Restored::all_back` takes the run off
/// the list of those to restore.
pub fn restore(connector: &dyn Connector, run: &RunToRestore, private: &Path) -> Result<Restored, RestoreStop> {
    let camera = Camera::connect(connector)?;
    confirm_same_camera(&camera, run, private)?;
    match write_everything_back(BankCamera::new(camera), run, private) {
        Ok(restored) => {
            write_record(&run.folder, record(&restored))?;
            Ok(restored)
        }
        Err(stop) => {
            let interrupted = json!({"decision": Outcome::Interrupted.name(), "reason": stop.to_string(), "when": run_folder::today()});
            // The stop is what the operator needs to see, whether or not it could be recorded.
            let _ = write_record(&run.folder, interrupted);
            Err(stop)
        }
    }
}

fn write_everything_back(mut camera: BankCamera, run: &RunToRestore, private: &Path) -> Result<Restored, RestoreStop> {
    let mut banks = Vec::new();
    let may_write_live = run.live.is_some_and(|live| live.may_write);
    for backup in &run.backups {
        banks.push(restore_bank(&mut camera, backup, may_write_live)?);
    }
    // After the banks, whose toning goes back under the live film simulation the map set, and
    // before the selector, which goes back last.
    if let Some(pending) = run.live.filter(|pending| pending.may_write) {
        live::put_back(&mut camera, pending.before, "restore")?;
    }
    if let Some(selector) = run.selector_before {
        camera.select_or_stop(selector)?;
    }
    read_banks_again(&mut camera, run, &mut banks)?;
    // Last: a bank write or a select may change it, and the saved value is kept until this
    // reading finds it as it was.
    let live = match run.live {
        Some(pending) => Some(restore_live(&mut camera, pending, &run_folder::private_run(private, &run.folder))?),
        None => None,
    };
    Ok(Restored { banks, selector: run.selector_before, live })
}

/// Reads every bank once more after the restore's writes, then selects the selector's bank again.
/// A setting that no longer reads as its backup counts as not put back, whatever changed it.
fn read_banks_again(
    camera: &mut BankCamera,
    run: &RunToRestore,
    banks: &mut [BankRestored],
) -> Result<(), RestoreStop> {
    for (backup, restored) in run.backups.iter().zip(banks) {
        camera.select_or_stop(backup.bank)?;
        for code in check(camera, backup)?.different {
            if !restored.different.contains(&code) {
                restored.different.push(code);
            }
        }
    }
    if let Some(selector) = run.selector_before {
        camera.select_or_stop(selector)?;
    }
    Ok(())
}

/// Reads the live film simulation, writes it back to what the map saved
/// when it differs and the map could write it, and forgets the saved value once the camera reads
/// it back.
fn restore_live(
    camera: &mut BankCamera,
    pending: live::Pending,
    private_run: &Path,
) -> Result<LiveRestored, RestoreStop> {
    let held = camera.read_u16(live::FILM_SIMULATION)?;
    if held != Some(pending.before) && !pending.may_write {
        return Ok(LiveRestored::LeftToTheOperator);
    }
    let (_, back) = live::put_back(camera, pending.before, "restore")?;
    if !back {
        return Ok(LiveRestored::NotBack);
    }
    live::clear_pending(private_run)?;
    Ok(LiveRestored::Back)
}

fn confirm_same_camera(camera: &Camera, run: &RunToRestore, private: &Path) -> Result<(), RestoreStop> {
    let identity = camera.identity();
    if identity.model != run.model || identity.firmware != run.firmware {
        return Err(RestoreStop::NotTheSameCamera);
    }
    let connected = serial_hash::connected_hash(private, &identity.serial);
    match serial_hash::same_camera(run.serial_hash.as_ref(), connected.as_ref()) {
        SameCamera::Same => Ok(()),
        SameCamera::Different => Err(RestoreStop::NotTheSameCamera),
        SameCamera::Unknown => {
            let why = if run.serial_hash.is_none() {
                Unconfirmed::RunHasNoHash
            } else if identity.serial.is_empty() {
                Unconfirmed::NoSerial
            } else {
                Unconfirmed::NoKey
            };
            Err(RestoreStop::CameraUnconfirmed(why))
        }
    }
}

fn restore_bank(camera: &mut BankCamera, backup: &Snapshot, may_write_live: bool) -> Result<BankRestored, RestoreStop> {
    let mut current = camera.snapshot(backup.bank)?;
    let mut toning_not_back = Vec::new();
    if TONING.iter().any(|code| current.properties.get(code) != backup.properties.get(code)) {
        toning_not_back = write_toning_back(camera, backup, &current, may_write_live)?;
        current = camera.snapshot(backup.bank)?;
    }
    let changed: Vec<u16> = backup
        .properties
        .keys()
        .copied()
        .filter(|code| current.properties.get(code) != backup.properties.get(code))
        .collect();
    if !changed.is_empty() || current.name != backup.name {
        write_back(camera, backup, &current, changed)?;
    }
    let mut restored = check(camera, backup)?;
    for code in toning_not_back {
        if !restored.different.contains(&code) {
            restored.different.push(code);
        }
    }
    Ok(restored)
}

/// Writes back the toning values that differ from the backup's, under the conditions a map's
/// toning sweeps set: a monochrome simulation with toning in the bank, the backup's own when it
/// holds one and ACROS otherwise, and one as the live film simulation when `may_write_live`. A bank
/// keeps its toning under a colour simulation and refuses a write of it there, so this comes
/// before the bank's own simulation goes back. Returns the values that didn't read back while the
/// bank still held the monochrome simulation; a refusal doesn't stop the rest of the restore.
fn write_toning_back(
    camera: &mut BankCamera,
    backup: &Snapshot,
    current: &Snapshot,
    may_write_live: bool,
) -> Result<Vec<u16>, RestoreStop> {
    let has_toning = |simulation: &u16| MONO_WITH_TONING.contains(simulation);
    let under = backup.value(FILM_SIMULATION).filter(has_toning).unwrap_or(plan::ACROS);
    if current.value(FILM_SIMULATION) != Some(under) {
        camera.write(FILM_SIMULATION, &under.to_le_bytes())?;
    }
    if may_write_live && camera.read_u16(live::FILM_SIMULATION)?.is_some_and(|held| !has_toning(&held)) {
        camera.write(live::FILM_SIMULATION, &plan::ACROS.to_le_bytes())?;
    }
    let mut not_back = Vec::new();
    for code in TONING {
        let Some(bytes) = backup.properties.get(&code) else { continue };
        if current.properties.get(&code) == Some(bytes) {
            continue;
        }
        camera.write(code, bytes)?;
        if camera.read(code)? != Reading::Value(bytes.clone()) {
            not_back.push(code);
        }
    }
    Ok(not_back)
}

/// The name first and last, as `bankprobe.py restore` writes it, and between them each changed
/// setting in `restore_order`. A refusal doesn't stop the others: the check after reports it.
fn write_back(
    camera: &mut BankCamera,
    backup: &Snapshot,
    current: &Snapshot,
    mut changed: Vec<u16>,
) -> Result<(), RestoreStop> {
    camera.write(NAME, &backup.name)?;
    let needs_priority_off = changed.iter().any(|code| NEED_PRIORITY_OFF.contains(code));
    if needs_priority_off && current.value(D_RANGE_PRIORITY) != Some(0) {
        if !camera.write_and_check(D_RANGE_PRIORITY, 0)?.ok(D_RANGE_PRIORITY, 0) {
            return Err(RestoreStop::Camera(MapStop::RestoreMismatch(D_RANGE_PRIORITY)));
        }
        changed.push(D_RANGE_PRIORITY);
    }
    let values: BTreeMap<u16, u16> =
        backup.properties.keys().filter_map(|&code| Some((code, backup.value(code)?))).collect();
    for step in restore_order(&values) {
        if let RestoreStep::Write(code, value) = step
            && changed.contains(&code)
        {
            camera.write(code, &value.to_le_bytes())?;
        }
    }
    camera.write(NAME, &backup.name)?;
    Ok(())
}

fn check(camera: &mut BankCamera, backup: &Snapshot) -> Result<BankRestored, RestoreStop> {
    let mut restored = BankRestored { bank: backup.bank, different: Vec::new(), semantic: Vec::new() };
    for (&code, bytes) in &backup.properties {
        let read = match camera.read(code)? {
            Reading::Value(read) => read,
            _ => Vec::new(),
        };
        if &read == bytes {
            continue;
        }
        let grain_off = |bytes: &[u8]| code == GRAIN && matches!(bank::as_u16(bytes), Some(1 | 6 | 7));
        if grain_off(bytes) && grain_off(&read) {
            restored.semantic.push(code);
        } else {
            restored.different.push(code);
        }
    }
    match camera.read(NAME)? {
        Reading::Value(name) if name == backup.name => {}
        Reading::Value(name) if ptp::decode_string(&name).ok() == ptp::decode_string(&backup.name).ok() => {
            restored.semantic.push(NAME)
        }
        _ => restored.different.push(NAME),
    }
    Ok(restored)
}

/// One step of putting a bank's settings back.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RestoreStep {
    Write(u16, u16),
    /// The camera ignores or refuses this setting in the bank's state, so it isn't written; the
    /// check after compares it all the same.
    Skip(u16),
}

/// `bankprobe.py`'s `restore_plan`: Image Size and Quality, then Dynamic Range with the priority
/// off, the settings in code order with white balance as mode, Kelvin, shifts and the tones
/// before Color, and the priority last when the bank has it on. Grain Off with a remembered size
/// is written as plain Off, since the size can't be written.
pub fn restore_order(values: &BTreeMap<u16, u16>) -> Vec<RestoreStep> {
    let simulation = values.get(&0xD192).copied();
    let white_balance = values.get(&0xD199).copied();
    let priority = values.get(&D_RANGE_PRIORITY).copied();
    let mut steps = Vec::new();
    let mut add = |code: u16| {
        let Some(&value) = values.get(&code) else { return };
        let monochrome_with_toning = simulation.is_some_and(|sim| MONO_WITH_TONING.contains(&sim));
        let step = match code {
            0xD193 | 0xD194 if !monochrome_with_toning => RestoreStep::Skip(code),
            0xD19C if white_balance != Some(KELVIN) => RestoreStep::Skip(code),
            0xD19F if monochrome_with_toning || simulation == Some(SEPIA) => RestoreStep::Skip(code),
            GRAIN if [6, 7].contains(&value) => RestoreStep::Write(code, 1),
            _ => RestoreStep::Write(code, value),
        };
        steps.push(step);
    };
    add(0xD18E);
    add(0xD18F);
    if priority == Some(0) {
        add(D_RANGE_PRIORITY);
        add(DYNAMIC_RANGE);
    }
    let grouped = [0xD18E, 0xD18F, 0xD190, 0xD191, 0xD199, 0xD19A, 0xD19B, 0xD19C, 0xD19D, 0xD19E];
    for code in bank::PROPERTIES.filter(|code| !grouped.contains(code)) {
        if code == 0xD19F {
            for white_balance_code in [0xD199, 0xD19C, 0xD19A, 0xD19B] {
                add(white_balance_code);
            }
            if priority != Some(0) {
                add(DYNAMIC_RANGE);
            }
            add(0xD19D);
            add(0xD19E);
        }
        add(code);
    }
    if priority.is_some_and(|priority| priority != 0) {
        add(D_RANGE_PRIORITY);
    }
    steps
}

fn record(restored: &Restored) -> Value {
    let banks: Vec<Value> = restored
        .banks
        .iter()
        .map(|bank| {
            let codes = |codes: &[u16]| codes.iter().map(|&code| bank::code_name(code)).collect::<Vec<_>>();
            json!({"bank": bank.bank, "different": codes(&bank.different), "semantic_only": codes(&bank.semantic)})
        })
        .collect();
    json!({
        "decision": restored.outcome().name(), "banks": banks, "selector": restored.selector,
        "live_film_simulation": restored.live.map(LiveRestored::name),
        "live_film_simulation_put_back": restored.live.map(|live| live == LiveRestored::Back), "when": run_folder::today(),
    })
}

/// Writes `record` as the run's `restore.json`, with the attempts already there kept under
/// `earlier_attempts`, oldest first.
fn write_record(folder: &Path, mut record: Value) -> io::Result<()> {
    if let Some(mut last) = read_json(&folder.join(RESTORE_FILE)) {
        let mut earlier = match last["earlier_attempts"].take() {
            Value::Array(earlier) => earlier,
            _ => Vec::new(),
        };
        if let Value::Object(last) = &mut last {
            last.remove("earlier_attempts");
        }
        earlier.push(last);
        record["earlier_attempts"] = Value::Array(earlier);
    }
    let text = serde_json::to_string_pretty(&record).map_err(io::Error::other)?;
    fs::write(folder.join(RESTORE_FILE), text + "\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bank(entries: &[(u16, u16)]) -> BTreeMap<u16, u16> {
        entries.iter().copied().collect()
    }

    #[test]
    fn writes_the_priority_last_when_the_bank_has_it_on() {
        let order = restore_order(&bank(&[(0xD190, 200), (0xD191, 1), (0xD19D, 2), (0xD19F, 0), (0xD192, 1)]));
        assert_eq!(
            order,
            [
                RestoreStep::Write(0xD192, 1),
                RestoreStep::Write(0xD190, 200),
                RestoreStep::Write(0xD19D, 2),
                RestoreStep::Write(0xD19F, 0),
                RestoreStep::Write(0xD191, 1),
            ]
        );
    }

    #[test]
    fn writes_the_priority_off_before_dynamic_range() {
        let order = restore_order(&bank(&[(0xD18E, 7), (0xD190, 200), (0xD191, 0)]));
        assert_eq!(
            order,
            [RestoreStep::Write(0xD18E, 7), RestoreStep::Write(0xD191, 0), RestoreStep::Write(0xD190, 200)]
        );
    }

    #[test]
    fn skips_what_the_bank_state_ignores_and_writes_grain_off_plainly() {
        let order =
            restore_order(&bank(&[(0xD192, 10), (0xD193, 5), (0xD195, 7), (0xD199, 2), (0xD19C, 5300), (0xD19F, 1)]));
        assert_eq!(
            order,
            [
                RestoreStep::Write(0xD192, 10),
                RestoreStep::Skip(0xD193),
                RestoreStep::Write(0xD195, 1),
                RestoreStep::Write(0xD199, 2),
                RestoreStep::Skip(0xD19C),
                RestoreStep::Skip(0xD19F),
            ]
        );
    }
}
