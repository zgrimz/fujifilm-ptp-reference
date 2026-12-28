//! ISO set by hand, after a map: the operator sets each value on the camera and saves it into the
//! map's bank, and each download goes into the map's own run folder, which `settings_mapper.py
//! analyze` then reads.
//!
//! ISO has no bank property, so nothing here writes to the camera. The X-T50's menus don't open
//! while it's connected in USB RAW CONV./BACKUP RESTORE, so each value is its own connection, and
//! every download must come from the body the map ran on: the same model and firmware, and the
//! same keyed serial hash as the map recorded ([`crate::serial_hash`]). Where either side has no
//! hash, model and firmware decide: nothing here writes to the camera. The operator puts the bank's
//! ISO back at the end, and `check_put_back` compares the field with the run's first download.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use serde_json::{Map, Value, json};

use crate::camera::{Camera, CameraError, Transaction};
use crate::plan::TOOL_TEXT;
use crate::run_folder::{self, FIRST_DOWNLOAD, RawFiles};
use crate::serial_hash::{self, SameCamera, SerialHash};
use crate::settings_file::changed_offsets;
use crate::transport::Connector;
use crate::withhold::Withholding;

/// The setting's key, as the profile and `analyze` name it.
pub const SETTING: &str = "iso";

/// The values the operator is asked for: the X-T50's ISO item (record `docs/12-settings-file.md`,
/// "Fields"), and L 125, which the X-T50 lacks, for bodies that offer it. The operator says when
/// the camera has no such value, and it is recorded as not offered.
pub const ISO_VALUES: [&str; 30] = [
    "L 64", "L 80", "L 100", "L 125", "125", "160", "200", "250", "320", "400", "500", "640", "800", "1000", "1250",
    "1600", "2000", "2500", "3200", "4000", "5000", "6400", "8000", "10000", "12800", "H 25600", "H 51200", "AUTO1",
    "AUTO2", "AUTO3",
];

/// A share of the map's own steps a byte changed in, above which it's the checksum or another
/// byte that follows every change, not one of the bank's.
const FOLLOWS_EVERY_CHANGE: f64 = 0.9;
const TRANSCRIPT: &str = "transcript-by-hand.json";
/// The meta key for the operator's answer to which ISO the bank held before the values.
const STARTING: &str = "iso_at_start";
/// The meta key for the operator turning AUTO UPDATE CUSTOM SETTING on for the values.
const AUTO_UPDATE_TURNED_ON: &str = "auto_update_turned_on_for_by_hand";

/// The bank's ISO before the values, as the operator said.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StartingIso {
    Known(&'static str),
    NotSure,
}

/// Where one guided value stands.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ValueStatus {
    ToDo,
    Recorded,
    NotOffered,
}

/// Another guided value that shows the same number, one extended and one standard, such as L 125
/// and 125: an operator asked for one can set the other.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Lookalike {
    /// The value asked for is the extended one.
    Extended { standard: &'static str },
    /// The value asked for is the standard one.
    Standard { extended: &'static str },
}

pub fn lookalike(value: &str) -> Option<Lookalike> {
    let number = |label: &str| label.rsplit(' ').next().map(str::to_owned);
    let other = ISO_VALUES.iter().copied().find(|&other| other != value && number(other) == number(value))?;
    Some(if value.contains(' ') {
        Lookalike::Extended { standard: other }
    } else {
        Lookalike::Standard { extended: other }
    })
}

/// Why the hand flow can't record a value, or can't go on.
#[derive(Debug)]
pub enum HandStop {
    RunUnreadable(&'static str),
    /// Only a map that completed has its bank as it started, and every download a value needs.
    MapNotCompleted,
    DifferentCamera,
    /// The settings file is another size than the run's, so its offsets don't line up.
    SizeChanged {
        expected: usize,
        received: usize,
    },
    Camera(CameraError),
    Folder(io::Error),
}

impl HandStop {
    /// Whether nothing more can be recorded into the run.
    pub fn ends_mapping(&self) -> bool {
        matches!(self, HandStop::RunUnreadable(_) | HandStop::MapNotCompleted | HandStop::SizeChanged { .. })
    }

    pub fn advice(&self) -> Option<&'static str> {
        match self {
            HandStop::DifferentCamera => Some("Connect the camera you mapped, then try again."),
            HandStop::Camera(error) => error.advice(),
            _ => None,
        }
    }
}

impl From<CameraError> for HandStop {
    fn from(error: CameraError) -> HandStop {
        HandStop::Camera(error)
    }
}

impl From<io::Error> for HandStop {
    fn from(error: io::Error) -> HandStop {
        HandStop::Folder(error)
    }
}

impl fmt::Display for HandStop {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            HandStop::RunUnreadable(what) => write!(f, "The map's folder couldn't be read ({what})."),
            HandStop::MapNotCompleted => f.write_str("ISO can be added only to a map that finished."),
            HandStop::DifferentCamera => f.write_str("This isn't the camera the map ran on."),
            HandStop::SizeChanged { expected, received } => write!(
                f,
                "The camera's settings file changed size ({received} bytes, not {expected}), so nothing more can \
                 be compared with the map."
            ),
            HandStop::Camera(error) => error.fmt(f),
            HandStop::Folder(error) => write!(f, "The download couldn't be saved: {error}"),
        }
    }
}

/// Two downloads, not yet recorded as a step.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Pending {
    /// The value set between them; none for a reconnect with nothing set.
    label: Option<String>,
    before: usize,
    after: usize,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NothingSet {
    Recorded,
    /// Not recorded: something in the bank changed though nothing was to be set. Kept, it would
    /// hide those bytes from every value after it; `keep` records it all the same.
    BankChanged(Pending),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Recorded {
    Changed,
    /// Not recorded: the bank reads as before, apart from bytes that change on their own, or as an
    /// earlier value left it. It wasn't saved, or the camera stores it that way; `keep` records it.
    Unchanged {
        pending: Pending,
        stored_like: Option<String>,
    },
}

/// What the bank's ISO was before the run, as far as the file tells. Shown to the operator only:
/// nothing the run writes says which value it was.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Original {
    /// The values set whose bytes match the run's first download.
    Matches(Vec<String>),
    NoValueMatches,
    FieldNotFound,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PutBack {
    Matches,
    Differs,
    FieldNotFound,
}

impl PutBack {
    fn name(self) -> &'static str {
        match self {
            PutBack::Matches => "matches",
            PutBack::Differs => "differs",
            PutBack::FieldNotFound => "field not found",
        }
    }
}

/// The completed map runs under `root` that ISO hasn't been finished for, oldest first.
pub fn maps_without_iso(root: &Path) -> Vec<PathBuf> {
    let Ok(entries) = fs::read_dir(root) else { return Vec::new() };
    let mut folders: Vec<PathBuf> = entries
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| path.file_name().is_some_and(|name| name.to_string_lossy().starts_with("map-")))
        .filter(|path| {
            let Some(steps) = fs::read_to_string(path.join("steps.json")).ok() else { return false };
            let Ok(steps) = serde_json::from_str::<Value>(&steps) else { return false };
            steps["meta"]["completed"] == true && steps["meta"]["by_hand"].is_null()
        })
        .collect();
    folders.sort();
    folders
}

/// A completed map run, which the hand flow continues.
pub struct HandRun {
    folder: PathBuf,
    /// The tool's private folder, which holds the serial hash key.
    private: PathBuf,
    meta: Map<String, Value>,
    files: Vec<Value>,
    steps: Vec<Value>,
    /// The run's files as `raw/` holds them.
    downloads: Vec<Vec<u8>>,
    /// Writes each new download as the map wrote its own; none for a run whose files withhold
    /// nothing.
    raw: Option<RawFiles>,
    /// The bank the operator saves each value into: the map's.
    pub bank: u16,
    /// The first byte any of the map's own changes moved in its bank; none when the map changed
    /// nothing there.
    bank_start: Option<usize>,
}

impl HandRun {
    /// Opens the map in `folder`, with the tool's private folder `private`.
    pub fn open(folder: &Path, private: &Path) -> Result<HandRun, HandStop> {
        let text = fs::read_to_string(folder.join("steps.json")).map_err(|_| HandStop::RunUnreadable("steps.json"))?;
        let Ok(Value::Object(mut document)) = serde_json::from_str(&text) else {
            return Err(HandStop::RunUnreadable("steps.json"));
        };
        let mut take = |key: &str| document.remove(key);
        let (Some(Value::Object(meta)), Some(Value::Array(files)), Some(Value::Array(steps))) =
            (take("meta"), take("files"), take("steps"))
        else {
            return Err(HandStop::RunUnreadable("steps.json"));
        };
        if meta["completed"] != true {
            return Err(HandStop::MapNotCompleted);
        }
        let bank = meta["bank"].as_u64().and_then(|bank| u16::try_from(bank).ok());
        let bank = bank.ok_or(HandStop::RunUnreadable("the map's bank"))?;
        let mut downloads = Vec::new();
        for id in 0..files.len() {
            let path = folder.join("raw").join(format!("{id:04}.bin"));
            downloads.push(fs::read(path).map_err(|_| HandStop::RunUnreadable("raw/"))?);
        }
        if downloads.is_empty() {
            return Err(HandStop::RunUnreadable("raw/"));
        }
        let raw = match meta.contains_key("withheld") {
            true => {
                let first = fs::read(run_folder::private_run(private, folder).join(FIRST_DOWNLOAD));
                let first = first.map_err(|_| HandStop::RunUnreadable("this computer's copy of the first download"))?;
                let withholding = Withholding::recorded(first, &meta).ok_or(HandStop::RunUnreadable("steps.json"))?;
                Some(RawFiles::resume(folder, withholding, downloads.len()))
            }
            false => None,
        };
        let mut run = HandRun {
            folder: folder.to_path_buf(),
            private: private.to_path_buf(),
            meta,
            files,
            steps,
            downloads,
            raw,
            bank,
            bank_start: None,
        };
        run.bank_start = run.find_bank_start();
        Ok(run)
    }

    pub fn folder(&self) -> &Path {
        &self.folder
    }

    /// The operator's AUTO UPDATE CUSTOM SETTING answer, as the map recorded it.
    pub fn auto_update(&self) -> &str {
        self.meta["auto_update"].as_str().unwrap_or("unknown")
    }

    /// The value recorded last.
    pub fn last_recorded(&self) -> Option<String> {
        let set = self.hand_steps().filter(|step| step["kind"] == "by_hand");
        set.last().and_then(|step| step["label"].as_str().map(str::to_owned))
    }

    /// Whether a reconnect with nothing set has been recorded, so the bytes a reconnect changes
    /// aren't taken for the setting's.
    pub fn has_control(&self) -> bool {
        self.steps.iter().any(|step| step["kind"] == "unchanged")
    }

    /// The values recorded so far, set or not offered. A withdrawn value isn't.
    pub fn done(&self) -> BTreeSet<String> {
        self.value_steps().filter_map(|step| step["label"].as_str().map(str::to_owned)).collect()
    }

    pub fn status(&self, label: &str) -> ValueStatus {
        match self.value_steps().rev().find(|step| step["label"] == label) {
            Some(step) if step["kind"] == "by_hand" => ValueStatus::Recorded,
            Some(_) => ValueStatus::NotOffered,
            None => ValueStatus::ToDo,
        }
    }

    /// The value recorded or skipped last, which `withdraw` can take back.
    pub fn last_done(&self) -> Option<String> {
        self.value_steps().last().and_then(|step| step["label"].as_str().map(str::to_owned))
    }

    /// Takes back what was recorded for `label`, so it's asked again next. The step stays in the
    /// run, marked `withdrawn` with the kind it had, so the run keeps every download and `analyze`
    /// reads only the kinds it knows. False when nothing was recorded for `label`.
    pub fn withdraw(&mut self, label: &str) -> io::Result<bool> {
        let index = self.steps.iter().rposition(|step| {
            step["setting"] == SETTING && step["label"] == label && ["by_hand", "not_offered"].contains(&kind(step))
        });
        let Some(Value::Object(step)) = index.map(|index| &mut self.steps[index]) else { return Ok(false) };
        let was = step.insert("kind".into(), "withdrawn".into()).unwrap_or(Value::Null);
        step.insert("withdrawn_kind".into(), was);
        self.save()?;
        Ok(true)
    }

    /// The operator's answer to which ISO the bank held before the values, once given.
    pub fn starting(&self) -> Option<StartingIso> {
        match self.meta.get(STARTING)?.as_str()? {
            "not sure" => Some(StartingIso::NotSure),
            label => ISO_VALUES.iter().copied().find(|value| *value == label).map(StartingIso::Known),
        }
    }

    pub fn set_starting(&mut self, starting: StartingIso) -> io::Result<()> {
        let answer = match starting {
            StartingIso::Known(label) => label,
            StartingIso::NotSure => "not sure",
        };
        self.meta.insert(STARTING.into(), answer.into());
        self.save()
    }

    /// Whether the operator turned AUTO UPDATE CUSTOM SETTING on for the values, so the end of the
    /// flow reminds them to turn it back off.
    pub fn auto_update_turned_on(&self) -> bool {
        self.meta.get(AUTO_UPDATE_TURNED_ON) == Some(&Value::Bool(true))
    }

    pub fn set_auto_update_turned_on(&mut self, turned_on: bool) -> io::Result<()> {
        self.meta.insert(AUTO_UPDATE_TURNED_ON.into(), turned_on.into());
        self.save()
    }

    /// The guided values in the order they're asked: the bank's starting ISO last, so setting it
    /// puts the bank back.
    pub fn values_in_order(&self) -> Vec<&'static str> {
        let starting = match self.starting() {
            Some(StartingIso::Known(label)) => Some(label),
            _ => None,
        };
        let mut values: Vec<&'static str> =
            ISO_VALUES.iter().copied().filter(|value| Some(*value) != starting).collect();
        values.extend(starting);
        values
    }

    /// The value recorded in the bank's latest download, when it matches one: what the bank reads as
    /// now.
    pub fn reads_as_now(&self) -> Option<String> {
        self.stored_like(self.downloads.len() - 1, &self.changed_on_their_own())
    }

    pub fn recorded(&self) -> usize {
        self.hand_steps().filter(|step| step["kind"] == "by_hand").count()
    }

    /// The first value, in the order they're asked, with nothing recorded.
    pub fn next_value(&self) -> Option<&'static str> {
        let done = self.done();
        self.values_in_order().into_iter().find(|value| !done.contains(*value))
    }

    /// Downloads after a reconnect with nothing set, and records it unless the bank changed.
    pub fn record_nothing_changed(&mut self, connector: &dyn Connector) -> Result<NothingSet, HandStop> {
        let pending = self.download_pair(connector, None)?;
        if self.bank_differs(pending.before, pending.after, &self.changed_on_their_own()) {
            return Ok(NothingSet::BankChanged(pending));
        }
        self.keep(pending)?;
        Ok(NothingSet::Recorded)
    }

    /// Downloads after the operator saved `label`, and records it unless the bank is unchanged or
    /// holds what an earlier value left.
    pub fn record(&mut self, connector: &dyn Connector, label: &str) -> Result<Recorded, HandStop> {
        let pending = self.download_pair(connector, Some(label))?;
        let ignored = self.changed_on_their_own();
        let stored_like = self.stored_like(pending.after, &ignored);
        if stored_like.is_some() || !self.bank_differs(pending.before, pending.after, &ignored) {
            return Ok(Recorded::Unchanged { pending, stored_like });
        }
        self.keep(pending)?;
        Ok(Recorded::Changed)
    }

    /// Records downloads the operator says to keep.
    pub fn keep(&mut self, pending: Pending) -> io::Result<()> {
        let step = match pending.label {
            Some(label) => json!({
                "kind": "by_hand", "setting": SETTING, "label": label, "file": pending.after, "prev_file": pending.before,
            }),
            None => json!({"kind": "unchanged", "file": pending.after, "prev_file": pending.before}),
        };
        self.add(step);
        self.save()
    }

    pub fn record_not_offered(&mut self, label: &str) -> io::Result<()> {
        self.add(json!({"kind": "not_offered", "setting": SETTING, "label": label}));
        self.save()
    }

    pub fn original(&self) -> Original {
        let Some(field) = self.field() else { return Original::FieldNotFound };
        let before = &self.downloads[0][field.clone()];
        let mut labels: Vec<String> = Vec::new();
        for step in self.hand_steps().filter(|step| step["kind"] == "by_hand") {
            let (Some(label), Some(after)) = (step["label"].as_str(), file(step, "file")) else { continue };
            if &self.downloads[after][field.clone()] == before && !labels.iter().any(|seen| seen == label) {
                labels.push(label.to_owned());
            }
        }
        if labels.is_empty() { Original::NoValueMatches } else { Original::Matches(labels) }
    }

    /// Downloads after the operator put the bank's ISO back, and compares the field with the run's
    /// first download.
    pub fn check_put_back(&mut self, connector: &dyn Connector) -> Result<PutBack, HandStop> {
        let before = self.downloads.len() - 1;
        let after = self.download(connector, "put back".into())?;
        self.add(json!({"kind": "put_back", "setting": SETTING, "file": after, "prev_file": before}));
        let put_back = match self.field() {
            None => PutBack::FieldNotFound,
            Some(field) if self.downloads[after][field.clone()] == self.downloads[0][field.clone()] => PutBack::Matches,
            Some(_) => PutBack::Differs,
        };
        self.finish(Some(put_back))?;
        Ok(put_back)
    }

    /// Records where the flow ended: with the put-back checked, or without.
    pub fn finish(&mut self, put_back: Option<PutBack>) -> io::Result<()> {
        let put_back = put_back.map_or("not checked", PutBack::name);
        self.meta.insert("by_hand".into(), json!({SETTING: {"bank": self.bank, "put_back": put_back}}));
        self.save()
    }

    fn hand_steps(&self) -> impl Iterator<Item = &Value> {
        self.steps.iter().filter(|step| step["setting"] == SETTING)
    }

    /// The download a new value is compared with: the latest, unless a withdrawn value left it,
    /// then the one before that value. A value redone straight after its undo then reads as a
    /// change from the bank before the mistake, not as no change from the mistake itself.
    fn comparison_base(&self) -> usize {
        let mut base = self.downloads.len() - 1;
        while let Some(step) =
            self.steps.iter().rev().find(|step| kind(step) == "withdrawn" && file(step, "file") == Some(base))
        {
            match file(step, "prev_file") {
                Some(before) if before < base => base = before,
                _ => break,
            }
        }
        base
    }

    /// The steps that answer a value: recorded or not offered, and not withdrawn.
    fn value_steps(&self) -> impl DoubleEndedIterator<Item = &Value> {
        self.steps.iter().filter(|step| step["setting"] == SETTING && ["by_hand", "not_offered"].contains(&kind(step)))
    }

    fn download_pair(&mut self, connector: &dyn Connector, label: Option<&str>) -> Result<Pending, HandStop> {
        let before = self.comparison_base();
        let purpose = label.map_or("nothing set".to_owned(), |label| format!("ISO {label} set by hand"));
        let after = self.download(connector, purpose)?;
        Ok(Pending { label: label.map(str::to_owned), before, after })
    }

    /// Downloads the settings file from the camera the run mapped, as one connection.
    fn download(&mut self, connector: &dyn Connector, purpose: String) -> Result<usize, HandStop> {
        let mut camera = Camera::connect(connector)?;
        let serial_hash = serial_hash::connected_hash(&self.private, &camera.identity().serial);
        let result = self.download_from(&mut camera, serial_hash.as_ref(), purpose);
        self.append_transcript(camera.transcript(), serial_hash.as_ref())?;
        result
    }

    fn download_from(
        &mut self,
        camera: &mut Camera,
        serial_hash: Option<&SerialHash>,
        purpose: String,
    ) -> Result<usize, HandStop> {
        let identity = camera.identity();
        if self.meta["model"] != identity.model.as_str() || self.meta["firmware"] != identity.firmware.as_str() {
            return Err(HandStop::DifferentCamera);
        }
        let recorded = SerialHash::recorded_in(&self.meta);
        if serial_hash::same_camera(recorded.as_ref(), serial_hash) == SameCamera::Different {
            return Err(HandStop::DifferentCamera);
        }
        let download = camera.download_settings_file()?;
        let first = &self.downloads[0];
        if download.bytes.len() != first.len() {
            return Err(HandStop::SizeChanged { expected: first.len(), received: download.bytes.len() });
        }
        let id = self.downloads.len();
        let mut file = json!({
            "id": id, "purpose": purpose, "size": download.bytes.len(),
            "object_format": download.object_info.object_format,
            "object_size": download.object_info.object_size,
            "size_matches_object_info": download.size_matches_object_info(),
        });
        let bytes = match &mut self.raw {
            Some(raw) => {
                let written = raw.write(&download.bytes, &TOOL_TEXT)?;
                for earlier in &mut self.downloads {
                    run_folder::apply(&written.earlier, earlier);
                }
                if written.withheld_changes > 0 {
                    file["withheld_changes"] = written.withheld_changes.into();
                }
                raw.record(&mut self.meta);
                written.bytes
            }
            None => {
                fs::write(self.folder.join("raw").join(format!("{id:04}.bin")), &download.bytes)?;
                download.bytes
            }
        };
        self.files.push(file);
        self.downloads.push(bytes);
        self.save()?;
        Ok(id)
    }

    /// Adds one connection's transactions, with its camera's serial hash when there is one.
    fn append_transcript(&self, transactions: &[Transaction], serial_hash: Option<&SerialHash>) -> io::Result<()> {
        let path = self.folder.join(TRANSCRIPT);
        let mut kept: Vec<Value> = fs::read_to_string(&path)
            .ok()
            .and_then(|text| serde_json::from_str::<Value>(&text).ok())
            .and_then(|document| document["connections"].as_array().cloned())
            .unwrap_or_default();
        let mut connection = Map::new();
        if let Some(hash) = serial_hash {
            hash.record(&mut connection);
        }
        connection.insert("transactions".into(), serde_json::to_value(transactions).map_err(io::Error::other)?);
        kept.push(Value::Object(connection));
        let text = serde_json::to_string_pretty(&json!({"connections": kept})).map_err(io::Error::other)?;
        fs::write(path, text + "\n")
    }

    fn add(&mut self, step: Value) {
        let Value::Object(mut step) = step else { unreachable!("steps are objects") };
        step.insert("idx".into(), self.steps.len().into());
        self.steps.push(Value::Object(step));
    }

    fn save(&self) -> io::Result<()> {
        let document = json!({"meta": self.meta, "files": self.files, "steps": self.steps});
        let text = serde_json::to_string_pretty(&document).map_err(io::Error::other)?;
        fs::write(self.folder.join("steps.json"), text + "\n")
    }

    fn changed(&self, before: usize, after: usize) -> Vec<usize> {
        changed_offsets(&self.downloads[before], &self.downloads[after])
    }

    fn pairs<'a>(&'a self, kinds: &'a [&str]) -> impl Iterator<Item = (usize, usize)> + 'a {
        self.steps
            .iter()
            .filter(|step| kinds.iter().any(|kind| step["kind"] == *kind))
            .filter_map(|step| Some((file(step, "prev_file")?, file(step, "file")?)))
    }

    /// The first byte the map's own changes to its bank moved, leaving out the bytes that changed
    /// with nothing written, the check bank's change, and the checksum, which follows them all.
    fn find_bank_start(&self) -> Option<usize> {
        let mut leave_out: BTreeSet<usize> = BTreeSet::new();
        for (before, after) in self.pairs(&["noop", "check_name"]) {
            leave_out.extend(self.changed(before, after));
        }
        let mut counts: BTreeMap<usize, usize> = BTreeMap::new();
        let mut steps = 0;
        for (before, after) in self.pairs(&["write", "name", "wb_entry"]) {
            steps += 1;
            for offset in self.changed(before, after) {
                *counts.entry(offset).or_default() += 1;
            }
        }
        let follows_every_change = |count: usize| count as f64 >= FOLLOWS_EVERY_CHANGE * steps as f64;
        counts
            .into_iter()
            .find(|&(offset, count)| !leave_out.contains(&offset) && !follows_every_change(count))
            .map(|(offset, _)| offset)
    }

    /// The bytes that changed across a pair of downloads with nothing set between them.
    fn changed_on_their_own(&self) -> BTreeSet<usize> {
        self.pairs(&["noop", "unchanged"]).flat_map(|(before, after)| self.changed(before, after)).collect()
    }

    /// Whether the downloads differ in the bank, apart from `ignored`. On the X-T50 an ISO set and
    /// not saved changes a byte outside the banks and leaves the bank's ISO as it was, and the bytes
    /// that change on their own lie outside the banks too (record `docs/12-settings-file.md`,
    /// "Fields" and "Bytes that change on their own"), so neither passes for a value saved.
    fn bank_differs(&self, before: usize, after: usize, ignored: &BTreeSet<usize>) -> bool {
        let start = self.bank_start.unwrap_or(0);
        self.changed(before, after).into_iter().any(|offset| offset >= start && !ignored.contains(&offset))
    }

    /// The latest value recorded whose download the bank matches in `download`.
    fn stored_like(&self, download: usize, ignored: &BTreeSet<usize>) -> Option<String> {
        let set: Vec<&Value> = self.hand_steps().filter(|step| step["kind"] == "by_hand").collect();
        set.into_iter().rev().find_map(|step| {
            let after = file(step, "file")?;
            if self.bank_differs(after, download, ignored) {
                return None;
            }
            step["label"].as_str().map(str::to_owned)
        })
    }

    /// Where the values set changed the bank, found as `analyze` finds a field: the run of
    /// neighbouring bytes in the bank that changed most often. Bytes elsewhere that changed with it
    /// aren't part of it: on the X-T50, `0x92C` took the ISO set on the camera, saved or not, and held
    /// another code than C7 in some downloads (record `docs/12-settings-file.md`, "Fields").
    fn field(&self) -> Option<std::ops::Range<usize>> {
        let ignored = self.changed_on_their_own();
        let start = self.bank_start.unwrap_or(0);
        let mut counts: BTreeMap<usize, usize> = BTreeMap::new();
        for (before, after) in self.pairs(&["by_hand"]) {
            for offset in self.changed(before, after) {
                if offset >= start && !ignored.contains(&offset) {
                    *counts.entry(offset).or_default() += 1;
                }
            }
        }
        primary_span(&counts)
    }
}

fn kind(step: &Value) -> &str {
    step["kind"].as_str().unwrap_or_default()
}

fn file(step: &Value, key: &str) -> Option<usize> {
    step[key].as_u64().and_then(|id| usize::try_from(id).ok())
}

/// `settings_mapper.py`'s `primary_span`: the bytes changed most often, grown through changed
/// neighbours, and of the runs that leaves, the one holding the most changes.
fn primary_span(counts: &BTreeMap<usize, usize>) -> Option<std::ops::Range<usize>> {
    let most = *counts.values().max()?;
    let mut grown: BTreeSet<usize> =
        counts.iter().filter(|&(_, &count)| count == most).map(|(&offset, _)| offset).collect();
    loop {
        let neighbours: Vec<usize> = grown
            .iter()
            .flat_map(|&offset| [offset.wrapping_sub(1), offset + 1])
            .filter(|offset| counts.contains_key(offset) && !grown.contains(offset))
            .collect();
        if neighbours.is_empty() {
            break;
        }
        grown.extend(neighbours);
    }
    let mut runs: Vec<std::ops::Range<usize>> = Vec::new();
    for offset in grown {
        match runs.last_mut() {
            Some(run) if run.end == offset => run.end += 1,
            _ => runs.push(offset..offset + 1),
        }
    }
    runs.into_iter().max_by_key(|run| run.clone().map(|offset| counts[&offset]).sum::<usize>())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pairs_the_extended_and_standard_values_that_show_the_same_number() {
        assert_eq!(lookalike("L 125"), Some(Lookalike::Extended { standard: "125" }));
        assert_eq!(lookalike("125"), Some(Lookalike::Standard { extended: "L 125" }));
        assert_eq!(lookalike("200"), None);
        assert_eq!(lookalike("H 51200"), None);
    }

    #[test]
    fn finds_the_span_that_changed_most() {
        let counts = BTreeMap::from([(10, 1), (20, 3), (21, 2), (22, 3), (40, 3)]);
        assert_eq!(primary_span(&counts), Some(20..23));
    }
}
