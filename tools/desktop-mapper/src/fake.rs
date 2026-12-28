//! A simulated camera, for the tests and for trying the window without one (`--simulated`).
//!
//! A port of `tools/settings_mapper_fake.py`: seven banks of the 23 bank properties and a name, the
//! gating rules the record measured on the X-T50, and a settings file built from the banks. The
//! file's layout is the published X100VI fw 1.10 map in maam00/dialin-tools, as the Python fake
//! takes it, with the same invented values where that map gives none. It is test data, not a
//! description of any body's file: the camera reports itself as `SIMULATED`.

use std::collections::{BTreeMap, BTreeSet};
use std::ops::Range;
use std::sync::{Arc, Mutex};

use crate::ptp::{self, Operation, Reply, Request, ResponseCode};
use crate::settings_file::MAGIC;
use crate::transport::{ConnectError, Connector, Transport, TransportError, TransportKind};

pub const MODEL: &str = "SIMULATED";
pub const FIRMWARE: &str = "0.00";
pub const SERIAL: &str = "SIM-0001";
/// Text a body may keep about its owner and their photos outside the banks, such as an author name
/// or a photo's path, in more than one encoding, and a second copy of the serial: invented values at
/// invented places, so that tests show a run leaves them out wherever they are and whatever form
/// they take. `settings_mapper_fake.py` has none of them.
pub const OWNER: &str = "Avery Example";
pub const PHOTO_PATH: &str = "DCIM/100_FUJI/DSCF0001.JPG";
pub const OWNER_UTF16: &str = "Sam Example";
pub const OWNER_OFFSET: usize = 0x1180;
pub const PHOTO_PATH_OFFSET: usize = 0xFE8;
pub const OWNER_UTF16_OFFSET: usize = 0x1300;
pub const SERIAL_COPY_OFFSET: usize = 0x2000;
/// Binary data a body may keep about other devices, such as an address and a key, that no text
/// rule can recognise: invented bytes, none of them zero.
pub const DEVICE_RECORD_OFFSET: usize = 0x3000;
pub const DEVICE_RECORD: [u8; 24] = [
    0x4C, 0x91, 0x3E, 0xA7, 0x12, 0xF0, 0x01, 0x9B, 0x6D, 0xE2, 0x35, 0x88, 0xC4, 0x1F, 0x7A, 0xD3, 0x56, 0xB9, 0x2E,
    0x81, 0xFA, 0x47, 0x0C, 0x63,
];
pub const FILE_SIZE: usize = 70_524;
pub const BANKS: u16 = 7;
pub const RECORD_C1: usize = 0xF800;
pub const STRIDE: usize = 0x400;
pub const CHECKSUM_OFFSET: usize = 0x108;
/// Bytes that change with every download, as `0xF6BC`–`0xF6D5` and `0xF71E`–`0xF729` do on an
/// X-T50 (record ch. 12); these are the Python fake's spans.
pub const VOLATILE: [Range<usize>; 2] = [0xF6BC..0xF6C6, 0xF71E..0xF72A];
pub const NAME_RELATIVE: usize = 0x1E5;
/// A byte the camera keeps that no bank property reads back: the last monochrome simulation.
pub const MONO_MEMORY_RELATIVE: usize = 0x6A;
const PAYLOAD_START: usize = 0xA8;
/// Where a bank keeps its ISO, and a place outside the banks that took the ISO set on the camera,
/// saved or not: the X-T50's (record `docs/12-settings-file.md`, "Fields").
const ISO_RELATIVE: isize = 0xA2;
const DIALED_ISO_OFFSET: usize = 0x92C;
/// The simulated C7's ISO before any is set by hand: 500, the X-T50's DR400 floor.
const ISO_C7: u8 = 11;
const CHECKSUM_CONSTANT: u16 = 0x3A5C; // invented
const SELECTOR: u16 = 0xD18C;
const NAME: u16 = 0xD18D;
const LIVE_SIMULATION: u16 = 0xD001;
const BANK_PROPERTIES: Range<u16> = 0xD18E..0xD1A5;
const KELVIN_MODE: u16 = 0x8007;
const MONO_WITH_TONING: [u16; 8] = [6, 7, 8, 9, 12, 13, 14, 15];
/// Monochromatic Color's two axes.
const TONING: [u16; 2] = [0xD193, 0xD194];
const SEPIA: u16 = 10;

/// Ways the simulated camera misbehaves, each chosen by a test.
#[derive(Clone, Copy, Debug, Default)]
pub struct Faults {
    /// Answers OpenSession with Session Already Open the first time.
    pub session_left_open: bool,
    /// Refuses `GetObjectInfo(0)` with General Error, as a body outside the backup mode might.
    pub refuse_settings_file: bool,
    /// Reports another serial number after the first CloseSession.
    pub another_camera_after_close: bool,
    /// Reports an empty serial number, as a body that fills in no serial would.
    pub no_serial: bool,
    /// Drops off the bus at this transaction, counted from 0.
    pub disconnect_at: Option<usize>,
    /// Changes the banks before the first transaction.
    pub prepare: Option<fn(&mut Body)>,
    /// Refuses every write to this property after it has accepted this many.
    pub refuse_writes_after: Option<(u16, usize)>,
    /// Answers General Error to every read of this property.
    pub refuse_reads_of: Option<u16>,
    /// Has no live film simulation: `0xD001` answers DeviceProp Not Supported.
    pub no_live_simulation: bool,
    /// Answers a read of the live film simulation with one byte.
    pub live_reads_malformed: bool,
    /// Accepts a write of the live film simulation and keeps the one it had.
    pub live_write_ignored: bool,
    /// Takes as its live film simulation whatever film simulation is written to the selected bank.
    pub live_follows_bank: bool,
    /// Sets its live film simulation back to this whenever a session opens.
    pub live_reset_by_session: Option<u16>,
    /// How many sessions open before `live_reset_by_session` starts.
    pub live_reset_spares_sessions: usize,
    /// Selects this bank whenever a session opens. It stands in for a body whose selector doesn't
    /// outlast a session.
    pub selector_reset_by_session: Option<u16>,
    /// Stores a film simulation written to `0xD001` in the selected bank too. No body is known to:
    /// it stands in for what the record leaves open about a live write under AUTO UPDATE CUSTOM
    /// SETTING (`docs/open-questions.md`).
    pub live_changes_bank: bool,
    /// Takes a write to each of these toning properties only while its live film simulation is a
    /// monochrome one with toning. No body is known to: it stands in for the dependency a map's
    /// toning tests are recorded to settle.
    pub toning_needs_live: &'static [u16],
    /// Refuses every write to each of these toning properties, whatever the bank and the live film
    /// simulation hold. It stands in for a refusal on an ACROS bank whose cause the record doesn't
    /// have.
    pub toning_refused: &'static [u16],
    /// Takes toning writes and reads them back, and leaves the settings file as it was. No body is
    /// known to: it stands in for a write that the file gives no sign of.
    pub toning_kept_out_of_file: bool,
    /// Changes a bank setting nobody wrote. No body is known to: it stands in for any change a
    /// restore didn't make and must still find.
    pub stray_change: Option<StrayChange>,
}

/// A bank setting that takes `value` as the camera takes one write of another property.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct StrayChange {
    /// The property whose write sets it off.
    pub with_write_of: u16,
    /// How many writes of that property the camera takes first.
    pub after: usize,
    pub bank: u16,
    pub property: u16,
    pub value: u16,
}

/// One bank as the camera holds it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Bank {
    pub name: String,
    /// The bank properties `0xD18E`–`0xD1A4` by code, except the two shifts: each white balance
    /// mode keeps its own, in `shifts`.
    pub properties: BTreeMap<u16, u16>,
    /// Red and blue shift, by white balance mode.
    pub shifts: BTreeMap<u16, (i16, i16)>,
    /// A byte the file keeps that no property reads back: a restore can't reach it.
    pub mono_memory: u8,
    /// The bank's ISO, which no property reads or writes: the operator sets it on the camera.
    pub iso: u8,
}

impl Bank {
    /// Whether `other` holds the same name and settings; the monochrome memory isn't compared.
    pub fn same_settings(&self, other: &Bank) -> bool {
        (&self.name, &self.properties, &self.shifts) == (&other.name, &other.properties, &other.shifts)
    }
}

/// The camera's banks and which one the selector points at.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Body {
    /// The model `GetDeviceInfo` reports, so that a test can stand in for another body.
    pub model: &'static str,
    /// The banks the selector accepts, by number from 1.
    pub banks: BTreeMap<u16, Bank>,
    /// Bank properties the body lacks: reads and writes answer DeviceProp Not Supported.
    pub absent: BTreeSet<u16>,
    pub selector: u16,
    /// The ISO last set on the camera, saved into a bank or not.
    pub dialed_iso: u8,
    /// The live film simulation, `0xD001`, apart from any bank's own.
    pub live_simulation: u16,
}

impl Default for Body {
    fn default() -> Body {
        Body {
            model: MODEL,
            banks: (1..=BANKS).map(|bank| (bank, default_bank(bank))).collect(),
            absent: BTreeSet::new(),
            selector: 3,
            dialed_iso: ISO_C7,
            live_simulation: 2,
        }
    }
}

fn default_bank(bank: u16) -> Bank {
    let properties = BTreeMap::from([
        (0xD18E, 7),
        (0xD18F, 4),
        (0xD190, 100),
        (0xD191, 0),
        (0xD192, 11),
        (0xD193, 0),
        (0xD194, 0),
        (0xD195, 2),
        (0xD196, 1),
        (0xD197, 1),
        (0xD198, 1),
        (0xD199, 0x0002),
        (0xD19C, 5300),
        (0xD19D, 0),
        (0xD19E, 0),
        (0xD19F, 0),
        (0xD1A0, 0),
        (0xD1A1, 0x2000),
        (0xD1A2, 0),
        (0xD1A3, 1),
        (0xD1A4, 1),
    ]);
    let mut shifts: BTreeMap<u16, (i16, i16)> = WB_CODES.iter().map(|&(mode, _)| (mode, (0, 0))).collect();
    shifts.insert(0x0004, (2, -3));
    let name = if bank == 7 { "OWNERS RECIPE".to_owned() } else { format!("C{bank} LOOK") };
    Bank { name, properties, shifts, mono_memory: 9, iso: ISO_C7 }
}

/// What the simulated camera saw, and its banks, for tests to inspect.
pub struct Record {
    pub requests: Vec<Request>,
    pub body: Body,
    /// The banks as they were before the first transaction.
    pub initial: Body,
    downloads: usize,
    session_open: bool,
    closed_once: bool,
    reported_open_already: bool,
    sessions_opened: usize,
    accepted_writes: BTreeMap<u16, usize>,
    /// Whether the cable is in.
    plugged: bool,
}

impl Record {
    fn new(faults: Faults) -> Record {
        let mut body = Body::default();
        if let Some(prepare) = faults.prepare {
            prepare(&mut body);
        }
        Record {
            requests: Vec::new(),
            initial: body.clone(),
            body,
            downloads: 0,
            session_open: false,
            closed_once: false,
            reported_open_already: false,
            sessions_opened: 0,
            accepted_writes: BTreeMap::new(),
            plugged: true,
        }
    }

    /// Every property write sent, in order: the property and the bytes.
    pub fn writes(&self) -> Vec<(u16, Vec<u8>)> {
        self.requests
            .iter()
            .filter(|request| request.operation == Operation::SetDevicePropValue)
            .map(|request| (request.params[0] as u16, request.data.clone().unwrap_or_default()))
            .collect()
    }
}

#[derive(Clone)]
pub struct SimulatedConnector {
    pub faults: Faults,
    pub record: Arc<Mutex<Record>>,
}

impl SimulatedConnector {
    pub fn new(faults: Faults) -> SimulatedConnector {
        SimulatedConnector { faults, record: Arc::new(Mutex::new(Record::new(faults))) }
    }
}

impl SimulatedConnector {
    fn record(&self) -> std::sync::MutexGuard<'_, Record> {
        self.record.lock().expect("no test panics while holding the record")
    }

    pub fn unplug(&self) {
        self.record().plugged = false;
    }

    pub fn plug_in(&self) {
        self.record().plugged = true;
    }

    /// Sets the camera's ISO to the guided value `label`, as the operator does with the cable out,
    /// and saves it into `bank` when `saved`.
    pub fn set_iso_by_hand(&self, label: &str, bank: u16, saved: bool) {
        let Some(code) = iso_code(label) else { return };
        let mut record = self.record();
        record.body.dialed_iso = code;
        if saved && let Some(held) = record.body.banks.get_mut(&bank) {
            held.iso = code;
        }
    }
}

impl Connector for SimulatedConnector {
    fn connect(&self) -> Result<Box<dyn Transport>, ConnectError> {
        if !self.record().plugged {
            return Err(ConnectError::NoCamera);
        }
        Ok(Box::new(SimulatedCamera { faults: self.faults, record: Arc::clone(&self.record) }))
    }

    fn camera_present(&self) -> bool {
        self.record().plugged
    }

    fn simulated(&self) -> Option<&SimulatedConnector> {
        Some(self)
    }
}

/// An invented code per guided ISO value. The simulated camera has every value but L 125.
fn iso_code(label: &str) -> Option<u8> {
    let index = crate::hand::ISO_VALUES.iter().position(|&value| value == label)?;
    (label != "L 125").then(|| index as u8 + 1)
}

struct SimulatedCamera {
    faults: Faults,
    record: Arc<Mutex<Record>>,
}

impl Transport for SimulatedCamera {
    fn kind(&self) -> TransportKind {
        TransportKind::Simulated
    }

    fn transact(&mut self, request: &Request) -> Result<Reply, TransportError> {
        let mut record = self.record.lock().expect("no test panics while holding the record");
        if !record.plugged || self.faults.disconnect_at == Some(record.requests.len()) {
            return Err(TransportError::Disconnected);
        }
        record.requests.push(request.clone());
        Ok(answer(&mut record, self.faults, request))
    }
}

fn answer(record: &mut Record, faults: Faults, request: &Request) -> Reply {
    let param = request.params.first().copied();
    match request.operation {
        Operation::GetDeviceInfo => {
            let serial = if faults.no_serial {
                ""
            } else if faults.another_camera_after_close && record.closed_once {
                "OTHER"
            } else {
                SERIAL
            };
            data(device_info_dataset("FUJIFILM", record.body.model, FIRMWARE, serial))
        }
        Operation::OpenSession if record.session_open => code(ResponseCode::SESSION_ALREADY_OPEN),
        Operation::OpenSession if faults.session_left_open && !record.reported_open_already => {
            record.reported_open_already = true;
            record.session_open = true;
            code(ResponseCode::SESSION_ALREADY_OPEN)
        }
        Operation::OpenSession => {
            record.session_open = true;
            record.sessions_opened += 1;
            if let Some(simulation) = faults.live_reset_by_session
                && record.sessions_opened > faults.live_reset_spares_sessions
            {
                record.body.live_simulation = simulation;
            }
            if let Some(bank) = faults.selector_reset_by_session {
                record.body.selector = bank;
            }
            code(ResponseCode::OK)
        }
        Operation::CloseSession => {
            record.session_open = false;
            record.closed_once = true;
            code(ResponseCode::OK)
        }
        _ if !record.session_open => code(ResponseCode(0x2003)),
        Operation::GetObjectInfo | Operation::GetObject if param != Some(0) => code(ResponseCode(0x2009)),
        Operation::GetObjectInfo if faults.refuse_settings_file => code(ResponseCode(0x2002)),
        Operation::GetObjectInfo => data(object_info_dataset()),
        Operation::GetObject => {
            record.downloads += 1;
            let unstored: &[u16] = if faults.toning_kept_out_of_file { &TONING } else { &[] };
            data(settings_file(&record.body, record.downloads, unstored))
        }
        Operation::GetDevicePropValue if param.is_some_and(|param| Some(param as u16) == faults.refuse_reads_of) => {
            code(ResponseCode(0x2002))
        }
        Operation::GetDevicePropValue if param == Some(LIVE_SIMULATION.into()) => {
            if faults.no_live_simulation {
                code(ResponseCode::DEVICE_PROP_NOT_SUPPORTED)
            } else if faults.live_reads_malformed {
                data(vec![record.body.live_simulation as u8])
            } else {
                data(record.body.live_simulation.to_le_bytes().to_vec())
            }
        }
        Operation::GetDevicePropValue => match property(&record.body, param.unwrap_or(0) as u16) {
            Ok(bytes) => data(bytes),
            Err(refusal) => code(refusal),
        },
        Operation::SetDevicePropValue => {
            let Some(property) = param.map(|param| param as u16) else { return code(ResponseCode(0x2006)) };
            let accepted = record.accepted_writes.get(&property).copied().unwrap_or(0);
            if faults.refuse_writes_after.is_some_and(|(code, after)| code == property && accepted >= after) {
                return code(ResponseCode::INVALID_DEVICE_PROP_VALUE);
            }
            let bytes = request.data.as_deref().unwrap_or_default();
            let answer = if property == LIVE_SIMULATION {
                set_live_simulation(&mut record.body, faults, bytes)
            } else if faults.toning_refused.contains(&property)
                || (faults.toning_needs_live.contains(&property)
                    && !MONO_WITH_TONING.contains(&record.body.live_simulation))
            {
                ResponseCode::INVALID_DEVICE_PROP_VALUE
            } else {
                set_property(&mut record.body, property, bytes)
            };
            if answer == ResponseCode::OK {
                *record.accepted_writes.entry(property).or_default() += 1;
                if let Some(stray) =
                    faults.stray_change.filter(|stray| (stray.with_write_of, stray.after) == (property, accepted))
                {
                    let bank = record.body.banks.get_mut(&stray.bank).expect("the fault names a bank");
                    bank.properties.insert(stray.property, stray.value);
                }
                if property == 0xD192 && faults.live_follows_bank {
                    record.body.live_simulation = record.body.banks[&record.body.selector].properties[&0xD192];
                }
            }
            code(answer)
        }
    }
}

fn set_live_simulation(body: &mut Body, faults: Faults, bytes: &[u8]) -> ResponseCode {
    if faults.no_live_simulation {
        return ResponseCode::DEVICE_PROP_NOT_SUPPORTED;
    }
    let Some(value) = <[u8; 2]>::try_from(bytes).ok().map(u16::from_le_bytes) else {
        return ResponseCode::INVALID_DEVICE_PROP_VALUE;
    };
    if simulation_code(value).is_none() {
        return ResponseCode::INVALID_DEVICE_PROP_VALUE;
    }
    if !faults.live_write_ignored {
        body.live_simulation = value;
        if faults.live_changes_bank {
            body.banks.get_mut(&body.selector).expect("the selector names a bank").properties.insert(0xD192, value);
        }
    }
    ResponseCode::OK
}

fn code(code: ResponseCode) -> Reply {
    Reply { code, params: Vec::new(), data: None }
}

fn data(bytes: Vec<u8>) -> Reply {
    Reply { code: ResponseCode::OK, params: Vec::new(), data: Some(bytes) }
}

fn property(body: &Body, property: u16) -> Result<Vec<u8>, ResponseCode> {
    if property == SELECTOR {
        return Ok(body.selector.to_le_bytes().to_vec());
    }
    let bank = &body.banks[&body.selector];
    if body.absent.contains(&property) {
        return Err(ResponseCode::DEVICE_PROP_NOT_SUPPORTED);
    }
    match property {
        NAME if bank.name.is_empty() => Ok(vec![1, 0, 0]),
        NAME => Ok(ptp::encode_string(&bank.name)),
        0xD19A | 0xD19B => {
            let (red, blue) = bank.shifts[&bank.properties[&0xD199]];
            Ok((if property == 0xD19A { red } else { blue }).to_le_bytes().to_vec())
        }
        _ if BANK_PROPERTIES.contains(&property) => Ok(bank.properties[&property].to_le_bytes().to_vec()),
        _ => Err(ResponseCode::DEVICE_PROP_NOT_SUPPORTED),
    }
}

/// The write rules of `settings_mapper_fake.py`'s `_set`, which follow the record's X-T50
/// observations. Dynamic Range 400 is always refused, standing in for a bank whose ISO is too low.
fn set_property(body: &mut Body, property: u16, bytes: &[u8]) -> ResponseCode {
    const REFUSED: ResponseCode = ResponseCode::INVALID_DEVICE_PROP_VALUE;
    if property == NAME {
        let Some(text) = parse_name(bytes) else { return REFUSED };
        body.banks.get_mut(&body.selector).expect("the selector names a bank").name = text.chars().take(25).collect();
        return ResponseCode::OK;
    }
    if (!BANK_PROPERTIES.contains(&property) && property != SELECTOR) || body.absent.contains(&property) {
        return ResponseCode::DEVICE_PROP_NOT_SUPPORTED;
    }
    let Ok(pair) = <[u8; 2]>::try_from(bytes) else { return REFUSED };
    let value = u16::from_le_bytes(pair);
    let signed = value as i16;
    if property == SELECTOR {
        if !body.banks.contains_key(&value) {
            return REFUSED;
        }
        body.selector = value;
        return ResponseCode::OK;
    }
    let bank = body.banks.get_mut(&body.selector).expect("the selector names a bank");
    let held = &bank.properties;
    let simulation = held[&0xD192];
    let refused = match property {
        0xD192 => simulation_code(value).is_none(),
        0xD18E => image_size_bytes(value).is_none(),
        0xD18F => image_quality_code(value).is_none(),
        0xD193 | 0xD194 => !MONO_WITH_TONING.contains(&simulation) || signed % 10 != 0 || signed.abs() > 180,
        0xD19F => MONO_WITH_TONING.contains(&simulation) || simulation == SEPIA,
        0xD19C => held[&0xD199] != KELVIN_MODE || !(2500..=10000).contains(&value),
        0xD19D | 0xD19E => held[&0xD191] != 0,
        0xD190 => ![100, 200, 0xFFFF].contains(&value),
        0xD191 => d_range_priority_code(value).is_none(),
        0xD195 => !(1..=5).contains(&value),
        0xD199 => wb_code(value).is_none() || value == 0x8009 || value == 0x800A, // empty Custom 2 and 3
        0xD19A | 0xD19B => !(-9..=9).contains(&signed),
        0xD1A1 => nr_menu(value).is_none(),
        _ => false,
    };
    if refused {
        return REFUSED;
    }
    match property {
        0xD195 if value == 1 => {
            let off = if [4, 5, 7].contains(&held[&0xD195]) { 7 } else { 6 };
            bank.properties.insert(property, off);
        }
        0xD19A | 0xD19B => {
            let mode = held[&0xD199];
            let shift = bank.shifts.get_mut(&mode).expect("every mode has shifts");
            if property == 0xD19A {
                shift.0 = signed;
            } else {
                shift.1 = signed;
            }
        }
        _ => {
            if property == 0xD192 && (MONO_WITH_TONING.contains(&value) || value == SEPIA) {
                bank.mono_memory = simulation_code(value).expect("checked above");
            }
            bank.properties.insert(property, value);
        }
    }
    ResponseCode::OK
}

fn parse_name(bytes: &[u8]) -> Option<String> {
    let (&count, rest) = bytes.split_first()?;
    if count == 0 {
        return Some(String::new());
    }
    let units: Vec<u16> = rest.as_chunks::<2>().0.iter().map(|pair| u16::from_le_bytes(*pair)).collect();
    let (&terminator, text) = units.get(..usize::from(count))?.split_last()?;
    if terminator != 0 {
        return None;
    }
    String::from_utf16(text).ok()
}

fn object_info_dataset() -> Vec<u8> {
    let mut info = vec![0u8; 52];
    info[0..4].copy_from_slice(&0x10001u32.to_le_bytes());
    info[4..6].copy_from_slice(&0x5000u16.to_le_bytes());
    info[8..12].copy_from_slice(&(FILE_SIZE as u32).to_le_bytes());
    info
}

// The file's encodings, from `settings_mapper_fake.py`.

const WB_CODES: [(u16, u8); 14] = [
    (0x0002, 0),
    (0x8020, 1),
    (0x8021, 2),
    (0x0004, 3),
    (0x8006, 4),
    (0x8001, 5),
    (0x8002, 6),
    (0x8003, 7),
    (0x0006, 8),
    (0x0008, 9),
    (0x8007, 10),
    (0x8008, 11),
    (0x8009, 12), // invented
    (0x800A, 13), // invented
];
const WB_ENTRY_ORDER: [u16; 14] =
    [0x0002, 0x8020, 0x8021, 0x8008, 0x8009, 0x800A, 0x8007, 0x0004, 0x8006, 0x8001, 0x8002, 0x8003, 0x0006, 0x0008];
const NR_MENU: [(u16, i8); 9] = [
    (0x8000, -4),
    (0x7000, -3),
    (0x4000, -2),
    (0x3000, -1),
    (0x2000, 0),
    (0x1000, 1),
    (0x0000, 2),
    (0x6000, 3),
    (0x5000, 4),
];
const SHIFT_RED_RELATIVE: isize = -0x0D;
const GRAIN_RELATIVE: isize = 0x81;
const SIZE_RELATIVE: isize = 0x2F;
const RATIO_RELATIVE: isize = 0x31;

fn simulation_code(simulation: u16) -> Option<u8> {
    const CODES: [u8; 20] = [1, 4, 2, 14, 13, 9, 11, 10, 12, 6, 15, 22, 24, 23, 25, 19, 16, 20, 17, 18];
    CODES.get(usize::from(simulation).checked_sub(1)?).copied()
}

fn image_quality_code(quality: u16) -> Option<u8> {
    [4, 0, 1, 2, 3].get(usize::from(quality).checked_sub(1)?).copied()
}

fn image_size_bytes(size: u16) -> Option<(u8, u8)> {
    Some(match size {
        1 => (2, 1),
        4 => (1, 1),
        7 => (0, 1),
        8 => (0, 2),
        9 => (0, 3),
        _ => return None,
    })
}

fn dynamic_range_code(range: u16) -> Option<u8> {
    Some(match range {
        100 => 1,
        200 => 2,
        400 => 3,
        0xFFFF => 0,
        _ => return None,
    })
}

fn d_range_priority_code(priority: u16) -> Option<u8> {
    Some(match priority {
        0 => 4,
        1 => 3,
        2 => 2,
        0x8000 => 0,
        _ => return None,
    })
}

fn color_code(menu: i32) -> Option<u8> {
    Some(match menu {
        -4 => 11,
        -3 => 10,
        -2 => 9,
        -1 => 8,
        0 => 0,
        1 => 6,
        2 => 5,
        3 => 4,
        4 => 3,
        _ => return None,
    })
}

fn wb_code(mode: u16) -> Option<u8> {
    WB_CODES.iter().find(|&&(wb, _)| wb == mode).map(|&(_, code)| code)
}

fn nr_menu(wire: u16) -> Option<i8> {
    NR_MENU.iter().find(|&&(nr, _)| nr == wire).map(|&(_, menu)| menu)
}

/// Strength, then size.
fn grain_bytes(grain: u16) -> (u8, u8) {
    match grain {
        2 => (1, 0),
        3 => (0, 0),
        4 => (1, 1),
        5 => (0, 1),
        6 => (2, 0),
        _ => (2, 1),
    }
}

/// The stored form of each property the file keeps in one field: offset from the bank's record
/// and bytes.
fn field(property: u16, wire: u16) -> Option<(isize, Vec<u8>)> {
    let signed = i32::from(wire as i16);
    let tenths = signed.div_euclid(10); // the menu value, rounded down as Python's `//` rounds
    let byte = |offset: isize, value: i32| Some((offset, vec![value as u8]));
    match property {
        0xD192 => byte(0x64, simulation_code(wire)?.into()),
        0xD18F => byte(0x32, image_quality_code(wire)?.into()),
        0xD190 => byte(0x74, dynamic_range_code(wire)?.into()),
        0xD191 => byte(0x76, d_range_priority_code(wire)?.into()),
        0xD19D => byte(0x7B, (signed * 2).div_euclid(10) + 4),
        0xD19E => byte(0x7D, (signed * 2).div_euclid(10) + 4),
        0xD19F => byte(0x77, color_code(tenths)?.into()),
        0xD1A0 => byte(0x79, 4 - tenths),
        0xD1A2 => byte(0x2E, tenths + 6),
        0xD1A1 => byte(0x2B, i32::from(nr_menu(wire)?) + 4),
        0xD196 => byte(0x7F, i32::from(wire) - 1),
        0xD197 => byte(0x80, i32::from(wire) - 1),
        0xD198 => byte(0x83, i32::from(wire) - 1),
        0xD199 => byte(-0x0F, wb_code(wire)?.into()),
        0xD19C => Some((-0x74, wire.to_le_bytes().to_vec())),
        0xD193 => byte(0x70, tenths + 18),
        0xD194 => byte(0x72, tenths + 18),
        0xD1A3 => byte(0x140, wire.into()),         // invented
        0xD1A4 => byte(0x142, i32::from(wire) - 1), // invented
        _ => None,
    }
}

fn record_start(bank: u16) -> usize {
    RECORD_C1 + usize::from(bank - 1) * STRIDE
}

/// The settings file `body` would give as its `download`th, without the bank properties in
/// `unstored`.
fn settings_file(body: &Body, download: usize, unstored: &[u16]) -> Vec<u8> {
    let mut file: Vec<u8> = (0..FILE_SIZE).map(|offset| if offset % 7 == 3 { (offset % 4) as u8 } else { 0 }).collect();
    file[..MAGIC.len()].copy_from_slice(MAGIC);
    file[0x10..0x14].copy_from_slice(b"0100");
    file[0x14..0x14 + MODEL.len()].copy_from_slice(MODEL.as_bytes());
    file[0x34..0x34 + SERIAL.len()].copy_from_slice(SERIAL.as_bytes()); // where a body keeps its serial
    for (offset, text) in [(OWNER_OFFSET, OWNER), (PHOTO_PATH_OFFSET, PHOTO_PATH), (SERIAL_COPY_OFFSET, SERIAL)] {
        file[offset..offset + text.len() + 1].copy_from_slice(&[text.as_bytes(), &[0]].concat());
    }
    file[DEVICE_RECORD_OFFSET..DEVICE_RECORD_OFFSET + DEVICE_RECORD.len()].copy_from_slice(&DEVICE_RECORD);
    let utf16: Vec<u8> = OWNER_UTF16.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect();
    file[OWNER_UTF16_OFFSET..OWNER_UTF16_OFFSET + utf16.len()].copy_from_slice(&utf16);
    file[0x98..0x9C].copy_from_slice(&(PAYLOAD_START as u32).to_le_bytes());
    file[0xA0..0xA4].copy_from_slice(&((FILE_SIZE - PAYLOAD_START) as u32).to_le_bytes());
    for (&number, bank) in &body.banks {
        let base = record_start(number);
        let at = |relative: isize| base.checked_add_signed(relative).expect("fields lie inside the file");
        let mut name = [0u8; 26];
        bank.name.bytes().take(25).enumerate().for_each(|(index, byte)| name[index] = byte);
        file[at(NAME_RELATIVE as isize)..][..26].copy_from_slice(&name);
        for (&property, &wire) in bank.properties.iter().filter(|(property, _)| !unstored.contains(property)) {
            if let Some((relative, bytes)) = field(property, wire) {
                file[at(relative)..][..bytes.len()].copy_from_slice(&bytes);
            }
        }
        let (strength, size) = grain_bytes(bank.properties[&0xD195]);
        file[at(GRAIN_RELATIVE)] = strength;
        file[at(GRAIN_RELATIVE + 1)] = size;
        let (size, ratio) = image_size_bytes(bank.properties[&0xD18E]).expect("only valid sizes are stored");
        file[at(SIZE_RELATIVE)] = size;
        file[at(RATIO_RELATIVE)] = ratio;
        for (&mode, &(red, blue)) in &bank.shifts {
            let entry = WB_ENTRY_ORDER.iter().position(|&each| each == mode).expect("every mode has an entry");
            let red_at = at(SHIFT_RED_RELATIVE + 4 * entry as isize);
            file[red_at] = (9 - red) as u8;
            file[red_at + 2] = (9 - blue) as u8;
        }
        file[at(MONO_MEMORY_RELATIVE as isize)] = bank.mono_memory;
        file[at(ISO_RELATIVE)] = bank.iso;
    }
    file[DIALED_ISO_OFFSET] = body.dialed_iso;
    for offset in VOLATILE.iter().flat_map(Clone::clone) {
        file[offset] = (download * 37 + offset * 11) as u8;
    }
    file[CHECKSUM_OFFSET..CHECKSUM_OFFSET + 4].fill(0);
    let volatile: u32 = VOLATILE.iter().flat_map(Clone::clone).map(|offset| u32::from(file[offset])).sum();
    let sum: u32 = file[PAYLOAD_START..].iter().map(|&byte| u32::from(byte)).sum::<u32>() - volatile;
    let checksum = (sum as u16).wrapping_add(CHECKSUM_CONSTANT);
    file[CHECKSUM_OFFSET..CHECKSUM_OFFSET + 2].copy_from_slice(&checksum.to_le_bytes());
    file
}

/// A `GetDeviceInfo` dataset with the given identity and otherwise minimal contents.
pub fn device_info_dataset(manufacturer: &str, model: &str, firmware: &str, serial: &str) -> Vec<u8> {
    let mut data = vec![100, 0, 14, 0, 0, 0, 0, 0]; // standard version 1.00, vendor extension 0x0E
    data.extend(ptp::encode_string("fujifilm.co.jp: 1.0;"));
    data.extend([0, 0]); // functional mode
    let operations: [u16; 7] = [0x1001, 0x1002, 0x1003, 0x1008, 0x1009, 0x1015, 0x1016];
    data.extend((operations.len() as u32).to_le_bytes());
    operations.iter().for_each(|operation| data.extend(operation.to_le_bytes()));
    for _ in 0..4 {
        data.extend(0u32.to_le_bytes()); // events, properties, capture formats, image formats
    }
    for text in [manufacturer, model, firmware, serial] {
        data.extend(ptp::encode_string(text));
    }
    data
}
