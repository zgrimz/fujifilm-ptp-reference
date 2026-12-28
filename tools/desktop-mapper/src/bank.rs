//! A camera's custom settings banks as a map writes them: selecting one, a snapshot of what it
//! holds, and putting back what a part of the map changed.
//!
//! The way back follows Fuji Cookbook's in-app map, which ran on an X-T50: each part of a map
//! records the value each setting held before its first change, and afterwards writes those back,
//! last change first, then checks every setting and the name against the snapshot.

use std::collections::BTreeMap;
use std::ops::RangeInclusive;

use chrono::{DateTime, Local};
use serde_json::{Map, Value, json};

use crate::camera::{Camera, Reading, WriteAnswer};
use crate::map::MapStop;
use crate::ptp::{self, DeviceIdentity, ResponseCode};
use crate::settings_file::hex;

pub const SELECTOR: u16 = 0xD18C;
pub const NAME: u16 = 0xD18D;
/// The 23 bank properties (record ch. 2).
pub const PROPERTIES: RangeInclusive<u16> = 0xD18E..=0xD1A4;
/// Writes to Dynamic Range and D-Range Priority depend on the bank's ISO, and a bank keeps the
/// value it holds when its ISO is lowered on the camera, so it can hold one the camera won't take
/// back (record `docs/04-custom-slots.md#iso-gating`).
const GATED_ON_BANK_ISO: [u16; 2] = [0xD190, 0xD191];
/// The grain values that all mean Off (record ch. 3); `6` and `7` also remember a size.
const GRAIN: u16 = 0xD195;
const GRAIN_OFF: [u16; 3] = [1, 6, 7];

/// A bank's name and settings as the map found them, before it changed anything.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Snapshot {
    pub bank: u16,
    /// Each property's bytes, as read.
    pub properties: BTreeMap<u16, Vec<u8>>,
    /// The properties the camera answered DeviceProp Not Supported (`0x200A`) for: the body has no
    /// such setting, as the X100V has no `0xD18E` (record `docs/07-cameras.md#summary`), so there
    /// is nothing to change or put back.
    pub absent: Vec<u16>,
    /// The name's bytes, as read, so that the unnamed form goes back as the camera gave it.
    pub name: Vec<u8>,
}

impl Snapshot {
    /// What `property` held, as a number.
    pub fn value(&self, property: u16) -> Option<u16> {
        self.properties.get(&property).and_then(|bytes| as_u16(bytes))
    }

    /// Reads a backup that `backup` wrote: the 23 properties, `null` for one the body lacks, and
    /// the name's bytes.
    pub fn from_backup(backup: &Value) -> Result<Snapshot, String> {
        let bank = backup["bank"].as_u64().and_then(|bank| u16::try_from(bank).ok()).ok_or("a backup's bank")?;
        let name = backup["name_raw"].as_str().and_then(crate::restore::hex_bytes).ok_or("a backup's name")?;
        let mut properties = BTreeMap::new();
        let mut absent = Vec::new();
        for code in PROPERTIES {
            let held = &backup["props"][code_name(code)];
            if held.is_null() && backup["refused"][code_name(code)].is_string() {
                absent.push(code);
                continue;
            }
            let value = held
                .as_str()
                .and_then(|text| u16::from_str_radix(text.trim_start_matches("0x"), 16).ok())
                .ok_or("a backup's settings")?;
            properties.insert(code, value.to_le_bytes().to_vec());
        }
        Ok(Snapshot { bank, properties, absent, name })
    }

    /// The snapshot in `bankprobe.py`'s version-2 backup format, so that `bankprobe.py restore`
    /// can put the bank back by hand. A property the body lacks is `null`, with its refusal under
    /// `refused`, as `bankprobe.py` records one; `bankprobe.py restore` skips such a property.
    pub fn backup(&self, camera: &DeviceIdentity, taken: DateTime<Local>) -> Value {
        let properties: Map<String, Value> = PROPERTIES
            .map(|code| {
                let value = self.value(code).map(|value| Value::from(format!("0x{value:04X}")));
                (code_name(code), value.unwrap_or(Value::Null))
            })
            .collect();
        let refused: Map<String, Value> = self
            .absent
            .iter()
            .map(|&code| (code_name(code), Value::from(format!("0x{:04X}", ResponseCode::DEVICE_PROP_NOT_SUPPORTED.0))))
            .collect();
        json!({
            "schema_version": 2,
            "namespace": "bank",
            "model": camera.model,
            "firmware": camera.firmware,
            "bank": self.bank,
            "taken": taken.format("%Y-%m-%dT%H:%M:%S").to_string(),
            "name": ptp::decode_string(&self.name).expect("a snapshot's name decodes"),
            "name_raw": self.name.iter().map(|byte| format!("{byte:02x}")).collect::<String>(),
            "props": properties,
            "refused": refused,
        })
    }
}

/// What one part of a map changed in a bank, in order, each with the bytes from before its first
/// change.
#[derive(Default)]
pub struct Changes {
    originals: Vec<(u16, Vec<u8>)>,
}

impl Changes {
    /// Records `bytes` as what `code` held, unless an earlier change already recorded it.
    pub fn remember(&mut self, code: u16, bytes: &[u8]) {
        if !self.holds_original_of(code) {
            self.originals.push((code, bytes.to_vec()));
        }
    }

    fn holds_original_of(&self, code: u16) -> bool {
        self.originals.iter().any(|(each, _)| *each == code)
    }
}

/// How `BankCamera::set` went.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SetAnswer {
    /// The setting already held the value, so nothing was sent.
    AlreadyHeld,
    Accepted,
    Refused(ResponseCode),
    /// The setting couldn't be read, so it wasn't written.
    Unreadable(Option<ResponseCode>),
    /// The camera refused the value the setting holds, so it wasn't changed.
    HeldValueRefused(ResponseCode),
}

/// Whether a setting may be changed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Readiness {
    Ready,
    /// The camera refused the value the setting holds: a change couldn't be put back.
    HeldValueRefused(ResponseCode),
}

/// One write and the read after it, as `settings_mapper.py` records a write.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct WriteCheck {
    pub answer: WriteAnswer,
    pub read: Option<u16>,
}

impl WriteCheck {
    pub fn response(&self) -> ResponseCode {
        match self.answer {
            WriteAnswer::Accepted => ResponseCode::OK,
            WriteAnswer::Refused(code) => code,
        }
    }

    /// `settings_mapper.py`'s outcome for a write of `wrote` to `property`.
    pub fn outcome(&self, property: u16, wrote: u16) -> &'static str {
        match (self.answer, self.read) {
            (WriteAnswer::Refused(_), _) => "refused",
            (_, None) => "unavailable",
            (_, Some(read)) if read == wrote => "matched",
            (_, Some(read)) if same_meaning(property, wrote, read) => "semantic-only",
            _ => "mismatched",
        }
    }

    pub fn ok(&self, property: u16, wrote: u16) -> bool {
        matches!(self.outcome(property, wrote), "matched" | "semantic-only")
    }
}

/// Grain Off reads back as `6` or `7`, which remember the size it was written over.
fn same_meaning(property: u16, wrote: u16, read: u16) -> bool {
    wrote == read || (property == GRAIN && GRAIN_OFF.contains(&wrote) && GRAIN_OFF.contains(&read))
}

/// The camera, with the bank the map last selected.
pub struct BankCamera {
    pub camera: Camera,
    selected: Option<u16>,
}

impl BankCamera {
    pub fn new(camera: Camera) -> BankCamera {
        BankCamera { camera, selected: None }
    }

    /// Selects `bank` and confirms the selector reads it back. False when the camera refused it.
    pub fn select(&mut self, bank: u16) -> Result<bool, MapStop> {
        if let WriteAnswer::Refused(_) = self.camera.write_property(SELECTOR, &bank.to_le_bytes())? {
            return Ok(false);
        }
        if self.read_u16(SELECTOR)? != Some(bank) {
            self.selected = None;
            return Err(MapStop::BankNotSelected(bank));
        }
        self.selected = Some(bank);
        Ok(true)
    }

    /// Selects `bank`, which must be accepted.
    pub fn select_or_stop(&mut self, bank: u16) -> Result<(), MapStop> {
        if !self.select(bank)? {
            return Err(MapStop::BankNotSelected(bank));
        }
        Ok(())
    }

    /// Starts a new session and selects again the bank that was selected.
    pub fn renew_session(&mut self) -> Result<(), MapStop> {
        self.camera.renew_session()?;
        if let Some(bank) = self.selected {
            self.select_or_stop(bank)?;
        }
        Ok(())
    }

    pub fn read(&mut self, code: u16) -> Result<Reading, MapStop> {
        Ok(self.camera.read_property(code)?)
    }

    pub fn read_u16(&mut self, code: u16) -> Result<Option<u16>, MapStop> {
        Ok(match self.read(code)? {
            Reading::Value(bytes) => as_u16(&bytes),
            _ => None,
        })
    }

    pub fn write(&mut self, code: u16, bytes: &[u8]) -> Result<WriteAnswer, MapStop> {
        Ok(self.camera.write_property(code, bytes)?)
    }

    /// Writes `value` and reads the property back.
    pub fn write_and_check(&mut self, code: u16, value: u16) -> Result<WriteCheck, MapStop> {
        let answer = self.write(code, &value.to_le_bytes())?;
        let read = self.read_u16(code)?;
        Ok(WriteCheck { answer, read })
    }

    /// Selects `bank` and reads its name and the 23 properties. Stops when one doesn't read as a
    /// value and the body doesn't answer that it lacks it: the map couldn't put it back.
    pub fn snapshot(&mut self, bank: u16) -> Result<Snapshot, MapStop> {
        self.select_or_stop(bank)?;
        let mut properties = BTreeMap::new();
        let mut absent = Vec::new();
        for code in PROPERTIES {
            match self.read(code)? {
                Reading::Value(bytes) if bytes.len() == 2 => {
                    properties.insert(code, bytes);
                }
                Reading::Refused(ResponseCode::DEVICE_PROP_NOT_SUPPORTED) => absent.push(code),
                _ => return Err(MapStop::BankUnreadable(code)),
            }
        }
        let name = match self.read(NAME)? {
            Reading::Value(bytes) if ptp::decode_string(&bytes).is_ok() => bytes,
            _ => return Err(MapStop::BankUnreadable(NAME)),
        };
        Ok(Snapshot { bank, properties, absent, name })
    }

    /// Writes `wire` to `property` unless it already holds it, after `prepare_change`. A bank can
    /// refuse even a write of the value it holds (record `docs/04-custom-slots.md`), so a setting
    /// that holds `wire` is sent nothing.
    pub fn set(&mut self, property: u16, wire: u16, changes: &mut Changes) -> Result<SetAnswer, MapStop> {
        let held = match self.read(property)? {
            Reading::Value(bytes) => bytes,
            Reading::Refused(code) => return Ok(SetAnswer::Unreadable(Some(code))),
            Reading::Empty => return Ok(SetAnswer::Unreadable(None)),
        };
        if held == wire.to_le_bytes() {
            return Ok(SetAnswer::AlreadyHeld);
        }
        if let Readiness::HeldValueRefused(code) = self.prepare_change(property, &held, changes)? {
            return Ok(SetAnswer::HeldValueRefused(code));
        }
        Ok(match self.write(property, &wire.to_le_bytes())? {
            WriteAnswer::Accepted => SetAnswer::Accepted,
            WriteAnswer::Refused(code) => SetAnswer::Refused(code),
        })
    }

    /// Records `held` as what `property` holds, before its first change in `changes`. A setting
    /// gated on the bank's ISO is first written its own value, and isn't recorded when the camera
    /// refuses it: the change would be one the map couldn't put back.
    pub fn prepare_change(&mut self, property: u16, held: &[u8], changes: &mut Changes) -> Result<Readiness, MapStop> {
        if GATED_ON_BANK_ISO.contains(&property)
            && !changes.holds_original_of(property)
            && let WriteAnswer::Refused(code) = self.write(property, held)?
        {
            return Ok(Readiness::HeldValueRefused(code));
        }
        changes.remember(property, held);
        Ok(Readiness::Ready)
    }

    /// Writes back what `changes` recorded, last change first, then checks the bank against
    /// `snapshot`. A setting the camera refuses to take back doesn't keep the others from going
    /// back; the first refusal then stops the map.
    pub fn put_back(&mut self, snapshot: &Snapshot, changes: &Changes) -> Result<(), MapStop> {
        if changes.originals.is_empty() {
            return Ok(());
        }
        self.select_or_stop(snapshot.bank)?;
        let mut first_refusal = None;
        for (code, bytes) in changes.originals.iter().rev() {
            if self.read(*code)? == Reading::Value(bytes.clone()) {
                continue;
            }
            if let WriteAnswer::Refused(response) = self.write(*code, bytes)? {
                first_refusal.get_or_insert(MapStop::RestoreRefused { code: *code, response });
            }
        }
        if let Some(refusal) = first_refusal {
            return Err(refusal);
        }
        match self.first_difference(snapshot)? {
            Some(code) => Err(MapStop::RestoreMismatch(code)),
            None => Ok(()),
        }
    }

    /// The first setting of the selected bank that doesn't read as `snapshot` holds it, the name
    /// last; None when all do. Bytes must match exactly, grain's included.
    pub fn first_difference(&mut self, snapshot: &Snapshot) -> Result<Option<u16>, MapStop> {
        for (&code, bytes) in &snapshot.properties {
            if self.read(code)? != Reading::Value(bytes.clone()) {
                return Ok(Some(code));
            }
        }
        if self.read(NAME)? != Reading::Value(snapshot.name.clone()) {
            return Ok(Some(NAME));
        }
        Ok(None)
    }
}

pub fn as_u16(bytes: &[u8]) -> Option<u16> {
    <[u8; 2]>::try_from(bytes).ok().map(u16::from_le_bytes)
}

/// A setting's name, as bankprobe.py's table names it, for messages.
pub fn setting_name(code: u16) -> String {
    let name = match code {
        SELECTOR => "the bank selector",
        NAME => "the bank's name",
        0xD18E => "Image Size",
        0xD18F => "Image Quality",
        0xD190 => "Dynamic Range",
        0xD191 => "D-Range Priority",
        0xD192 => "Film Simulation",
        0xD193 => "Monochromatic Color (warm-cool)",
        0xD194 => "Monochromatic Color (magenta-green)",
        0xD195 => "Grain Effect",
        0xD196 => "Color Chrome Effect",
        0xD197 => "Color Chrome FX Blue",
        0xD198 => "Smooth Skin Effect",
        0xD199 => "White Balance",
        0xD19A => "the red white balance shift",
        0xD19B => "the blue white balance shift",
        0xD19C => "Color Temperature",
        0xD19D => "Highlight Tone",
        0xD19E => "Shadow Tone",
        0xD19F => "Color",
        0xD1A0 => "Sharpness",
        0xD1A1 => "High ISO NR",
        0xD1A2 => "Clarity",
        0xD1A3 => "Lens Modulation Optimizer",
        0xD1A4 => "Color Space",
        _ => return format!("property 0x{code:04X}"),
    };
    name.to_owned()
}

/// A property code as `settings_mapper.py` writes one.
pub fn code_name(code: u16) -> String {
    hex(code.into())
}
