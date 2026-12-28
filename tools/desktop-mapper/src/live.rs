//! The live film simulation, `0xD001`, which the camera keeps apart from a bank's own `0xD192`
//! (record `docs/02-properties.md#live-shooting-properties`).
//!
//! A map reads it before it selects any bank. A toning sweep's second test has it set here, and
//! the map puts it back after that test's bank is put back ([`crate::toning`]).
//! The record doesn't say whether any body's bank writes depend on it, so each reading, write and
//! answer goes into the run's steps for the record to settle.
//!
//! It is written only while the operator reports **AUTO UPDATE CUSTOM SETTING** off: the record
//! leaves open whether a live write then changes the bank the camera is on
//! (`docs/open-questions.md`). A write that puts it back reads the selected bank's own simulation
//! on either side, and writes that back too if it moved.
//!
//! A bank write may move it as well, without the map writing it. So the value to put back is saved
//! in the run's private folder before the map's first bank operation, and stays there until the
//! map's last reading, after its last download, finds it as it was.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use serde_json::{Value, json};

use crate::bank::{self, BankCamera};
use crate::camera::{Reading, WriteAnswer};
use crate::map::MapStop;
use crate::ptp::ResponseCode;
use crate::run_folder;
use crate::settings_file::hex;

pub const FILM_SIMULATION: u16 = 0xD001;
/// The selected bank's own film simulation.
const BANK_FILM_SIMULATION: u16 = 0xD192;
const PENDING_FILE: &str = "live-film-simulation.json";

/// Where a map left the live film simulation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LiveState {
    /// The map never wrote it, and it reads as it did before the map or never read as a value.
    Untouched,
    /// It reads as it did before the map.
    PutBack,
    /// It doesn't read as `before`, its value before the map.
    NotPutBack { before: u16 },
    /// The camera stopped answering after the map began changing a bank; `before` is its value
    /// before the map.
    Unknown { before: u16 },
}

impl LiveState {
    /// The state as `steps.json` records it.
    pub fn name(self) -> &'static str {
        match self {
            LiveState::Untouched => "untouched",
            LiveState::PutBack => "put back",
            LiveState::NotPutBack { .. } => "not put back",
            LiveState::Unknown { .. } => "unknown",
        }
    }

    pub fn known_put_back(self) -> bool {
        matches!(self, LiveState::Untouched | LiveState::PutBack)
    }
}

/// Why a map doesn't write the property.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HeldBack {
    /// The operator didn't report **AUTO UPDATE CUSTOM SETTING** off.
    AutoUpdateNotOff,
    /// The first reading wasn't a value.
    NotRead,
}

impl HeldBack {
    /// The reason as the run's steps record it and the operator reads it.
    pub fn reason(self) -> &'static str {
        match self {
            HeldBack::AutoUpdateNotOff => "AUTO UPDATE CUSTOM SETTING isn't reported off",
            HeldBack::NotRead => "it didn't read as a value before the map, so there is nothing to put back",
        }
    }
}

/// One reading of the property: the value, when it read as one, and the camera's answer.
#[derive(Clone, Copy, Debug)]
pub struct Read {
    pub value: Option<u16>,
    response: ResponseCode,
}

/// A map's readings of the property before its own first bank write.
#[derive(Clone, Copy, Debug)]
pub struct Baseline {
    /// The setup's camera check's reading, before that check selected any bank; None when no check
    /// ran or it read no value. The operator uses the camera's menus between the check and the
    /// map, so this is recorded and never put back.
    pub at_check: Option<u16>,
    /// The map's first reading, before it selects any bank. This is what the map puts back.
    pub first: Read,
    /// After the map counted the banks, which selects each in turn.
    pub after_counting_banks: Read,
}

pub fn read(camera: &mut BankCamera) -> Result<Read, MapStop> {
    Ok(match camera.read(FILM_SIMULATION)? {
        Reading::Value(bytes) => Read { value: bank::as_u16(&bytes), response: ResponseCode::OK },
        Reading::Empty => Read { value: None, response: ResponseCode::OK },
        Reading::Refused(response) => Read { value: None, response },
    })
}

fn step(at: &str, read: &Read) -> Value {
    json!({
        "kind": "live", "property": bank::code_name(FILM_SIMULATION), "at": at,
        "rc": hex(read.response.0.into()), "read": read.value,
    })
}

fn extend(step: &mut Value, more: Value) {
    if let (Value::Object(step), Value::Object(more)) = (step, more) {
        step.extend(more);
    }
}

/// How `Live::establish` left the property, as a step for `steps.json`.
pub struct Established {
    pub step: Value,
    /// False when the map wrote the simulation and the camera didn't read it back.
    pub ok: bool,
    /// Whether the property already read as the simulation wanted, so nothing was sent.
    pub already_held: bool,
}

/// The live film simulation over one map.
pub struct Live {
    baseline: Baseline,
    /// The first reading, before the map selected any bank; None when it didn't read as a value.
    before: Option<u16>,
    /// Why the map doesn't write the property, when it doesn't.
    held_back: Option<HeldBack>,
    private_run: PathBuf,
    /// Whether the map ever wrote the property.
    written: bool,
    /// Whether the map wrote the property and hasn't read it back as it was since.
    owes_put_back: bool,
    left: Left,
}

/// What the map knows of the property against its first reading.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Left {
    /// Nothing the map did so far can have changed it, or its last reading found it as before.
    AsBefore,
    /// The map is changing a bank, or wrote the property, and hasn't made its last reading.
    AtRisk,
    NotPutBack,
}

impl Live {
    /// `held_back` is why the map may not write the property, when something other than its first
    /// reading says so.
    pub fn new(baseline: Baseline, held_back: Option<HeldBack>, private_run: &Path) -> Live {
        let before = baseline.first.value;
        Live {
            baseline,
            before,
            held_back: if before.is_none() { Some(HeldBack::NotRead) } else { held_back },
            private_run: private_run.to_path_buf(),
            written: false,
            owes_put_back: false,
            left: Left::AsBefore,
        }
    }

    /// Saves the first reading in the run's private folder, with whether a restore may write it.
    /// Called before the map's first bank operation: from there on a bank write may change what the
    /// live film simulation.
    pub fn remember(&mut self) -> io::Result<()> {
        let Some(before) = self.before else { return Ok(()) };
        save_pending(&self.private_run, Pending { before, may_write: self.held_back.is_none() })?;
        self.left = Left::AtRisk;
        Ok(())
    }

    /// What `steps.json`'s `meta` records of the property: the readings before the map's first
    /// bank write and where it was left.
    pub fn meta(&self) -> Value {
        json!({
            "property": bank::code_name(FILM_SIMULATION),
            "at_check": self.baseline.at_check,
            "before": self.before,
            "before_rc": hex(self.baseline.first.response.0.into()),
            "after_counting_banks": self.baseline.after_counting_banks.value,
            "state": self.state().name(),
            "not_written_because": self.held_back.map(HeldBack::reason),
        })
    }

    /// Why the map doesn't write the property, when it doesn't.
    pub fn held_back(&self) -> Option<HeldBack> {
        self.held_back
    }

    /// The map's first reading, which it puts back; None when that read no value.
    pub fn before(&self) -> Option<u16> {
        self.before
    }

    /// Reads the property and writes nothing: the step, and the value when it read as one.
    pub fn note(&self, camera: &mut BankCamera, at: &str) -> Result<(Value, Option<u16>), MapStop> {
        let held = read(camera)?;
        let mut step = step(at, &held);
        extend(&mut step, json!({"outcome": "read only"}));
        Ok((step, held.value))
    }

    pub fn state(&self) -> LiveState {
        match (self.left, self.before) {
            (Left::AtRisk, Some(before)) => LiveState::Unknown { before },
            (Left::NotPutBack, Some(before)) => LiveState::NotPutBack { before },
            _ if self.written => LiveState::PutBack,
            _ => LiveState::Untouched,
        }
    }

    /// Sets the property to `wanted`: nothing is sent when it already does, or when the map
    /// doesn't write the property. `at` says where in the map this is, for the step.
    pub fn establish(&mut self, camera: &mut BankCamera, wanted: u16, at: &str) -> Result<Established, MapStop> {
        let held = read(camera)?;
        let mut step = step(at, &held);
        extend(&mut step, json!({"wanted": wanted}));
        let settled = |mut step: Value, outcome: &str, reason: Option<&str>| {
            extend(&mut step, json!({"outcome": outcome, "reason": reason}));
            Established { step, ok: true, already_held: outcome == "already held" }
        };
        if held.value == Some(wanted) {
            return Ok(settled(step, "already held", None));
        }
        if held.value.is_none() {
            return Ok(settled(step, "not written", Some("it didn't read as a value")));
        }
        if self.before.is_none() || self.held_back.is_some() {
            return Ok(settled(step, "not written", self.held_back.map(HeldBack::reason)));
        }
        self.written = true;
        self.owes_put_back = true;
        let answer = camera.write(FILM_SIMULATION, &wanted.to_le_bytes())?;
        let after = read(camera)?;
        let (outcome, ok) = match answer {
            WriteAnswer::Refused(_) => ("refused", false),
            WriteAnswer::Accepted if after.value == Some(wanted) => ("matched", true),
            WriteAnswer::Accepted => ("mismatched", false),
        };
        extend(
            &mut step,
            json!({
                "write_rc": hex(response(answer).0.into()), "read_after": after.value, "outcome": outcome,
                "reason": null,
            }),
        );
        Ok(Established { step, ok, already_held: false })
    }

    /// Puts the property back as it was before the map and reads it to check, when the map wrote
    /// it. None when it didn't; otherwise the step, and whether the property reads as before.
    pub fn put_back(&mut self, camera: &mut BankCamera) -> Result<Option<(Value, bool)>, MapStop> {
        let Some(before) = self.before.filter(|_| self.owes_put_back) else { return Ok(None) };
        let (step, back) = put_back(camera, before, "put back")?;
        self.owes_put_back = !back;
        if !back {
            self.left = Left::NotPutBack;
        }
        Ok(Some((step, back)))
    }

    /// Reads the property, and puts it back when it no longer reads as it did before the map,
    /// whether the map wrote it or the camera changed it with a bank. A bank that reads as before
    /// doesn't show that this does. None when it reads as before; otherwise the step, and whether
    /// it was put back.
    pub fn settle(&mut self, camera: &mut BankCamera) -> Result<Option<(Value, bool)>, MapStop> {
        let Some(before) = self.before else { return Ok(None) };
        let held = read(camera)?;
        if held.value == Some(before) {
            self.owes_put_back = false;
            return Ok(None);
        }
        if let Some(held_back) = self.held_back {
            self.left = Left::NotPutBack;
            let mut step = step("end of the map", &held);
            extend(&mut step, json!({"wanted": before, "outcome": "not written", "reason": held_back.reason()}));
            return Ok(Some((step, false)));
        }
        self.written = true;
        self.owes_put_back = true;
        self.put_back(camera)
    }

    /// The map's last reading, after everything else it sends the camera: `settle` once more, and
    /// the saved value forgotten when the property reads as it did before the map.
    pub fn confirm(&mut self, camera: &mut BankCamera) -> Result<Option<(Value, bool)>, MapStop> {
        if self.left != Left::AtRisk {
            return Ok(None);
        }
        let settled = self.settle(camera)?;
        if settled.as_ref().is_none_or(|(_, back)| *back) {
            clear_pending(&self.private_run)?;
            self.left = Left::AsBefore;
        }
        Ok(settled)
    }
}

/// Writes `before` to the property unless it already reads so, then reads it. Should the write
/// change the selected bank's own simulation, that is written back as it read just before. The
/// step, and whether the property reads as `before` with the bank's simulation as it was.
pub fn put_back(camera: &mut BankCamera, before: u16, at: &str) -> Result<(Value, bool), MapStop> {
    let held = read(camera)?;
    let mut step = step(at, &held);
    extend(&mut step, json!({"wanted": before}));
    if held.value == Some(before) {
        extend(&mut step, json!({"outcome": "already held"}));
        return Ok((step, true));
    }
    let bank_held = camera.read_u16(BANK_FILM_SIMULATION)?;
    let answer = camera.write(FILM_SIMULATION, &before.to_le_bytes())?;
    let mut bank_kept = true;
    if let Some(bank_held) = bank_held
        && camera.read_u16(BANK_FILM_SIMULATION)? != Some(bank_held)
    {
        camera.write(BANK_FILM_SIMULATION, &bank_held.to_le_bytes())?;
        bank_kept = camera.read_u16(BANK_FILM_SIMULATION)? == Some(bank_held);
        extend(&mut step, json!({"bank_film_simulation_changed": true, "bank_film_simulation_put_back": bank_kept}));
    }
    let after = read(camera)?;
    let back = after.value == Some(before) && bank_kept;
    let outcome = match answer {
        WriteAnswer::Refused(_) => "refused",
        WriteAnswer::Accepted if back => "matched",
        WriteAnswer::Accepted => "mismatched",
    };
    extend(
        &mut step,
        json!({"write_rc": hex(response(answer).0.into()), "read_after": after.value, "outcome": outcome}),
    );
    Ok((step, back))
}

fn response(answer: WriteAnswer) -> ResponseCode {
    match answer {
        WriteAnswer::Accepted => ResponseCode::OK,
        WriteAnswer::Refused(code) => code,
    }
}

fn pending_path(private_run: &Path) -> PathBuf {
    private_run.join(PENDING_FILE)
}

/// What a map saved of the property before its first bank operation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Pending {
    /// What the property read before the map.
    pub before: u16,
    /// Whether the map could write the property, so that a restore may.
    pub may_write: bool,
}

fn save_pending(private_run: &Path, pending: Pending) -> io::Result<()> {
    let record = json!({
        "property": bank::code_name(FILM_SIMULATION), "before": pending.before, "may_write": pending.may_write,
    });
    let text = serde_json::to_string_pretty(&record).map_err(io::Error::other)? + "\n";
    run_folder::write_private(&pending_path(private_run), text.as_bytes())
}

/// What a map saved to put back and hasn't yet read back from the camera. A file from before
/// `may_write` was recorded was saved only by a map about to write the property.
pub fn pending(private_run: &Path) -> Option<Pending> {
    let record: Value = serde_json::from_str(&fs::read_to_string(pending_path(private_run)).ok()?).ok()?;
    let before = record["before"].as_u64().and_then(|before| u16::try_from(before).ok())?;
    Some(Pending { before, may_write: record["may_write"].as_bool().unwrap_or(true) })
}

pub fn clear_pending(private_run: &Path) -> io::Result<()> {
    match fs::remove_file(pending_path(private_run)) {
        Err(error) if error.kind() != io::ErrorKind::NotFound => Err(error),
        _ => Ok(()),
    }
}
