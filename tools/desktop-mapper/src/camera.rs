//! One connected camera: its PTP session, its identity, property reads and writes, and the
//! settings file download.

use std::fmt;

use serde::Serialize;

use crate::bank;
use crate::plan;
use crate::ptp::{self, DeviceIdentity, MalformedData, ObjectInfo, Operation, Reply, Request, ResponseCode};
use crate::settings_file::hex;
use crate::transport::{ConnectError, Connector, Transport, TransportError, TransportKind};

/// The settings file is object handle 0 in **USB RAW CONV./BACKUP RESTORE** mode (record ch. 12).
const SETTINGS_FILE_HANDLE: u32 = 0;
const SESSION_ID: u32 = 1;

pub struct Camera {
    link: Link,
    identity: DeviceIdentity,
}

/// The transport, with the transcript of what went over it.
struct Link {
    transport: Box<dyn Transport>,
    transcript: Vec<Transaction>,
    /// Set by the first transaction whose outcome is unknown. Nothing more is sent after it: a
    /// write may have landed, and a late answer could be taken for the next transaction's.
    connection_lost: bool,
    /// The bank the selector last read as, or last took. Unknown from a new session until the
    /// selector is read or written in it: only some bodies are known to keep it across sessions
    /// (record `docs/04-custom-slots.md`).
    selected: Option<u16>,
    /// The bank whose settings the transcript keeps the values of.
    kept_bank: Option<u16>,
}

/// One download of the settings file, with what `GetObjectInfo` announced for it.
pub struct SettingsDownload {
    pub bytes: Vec<u8>,
    pub object_info: ObjectInfo,
}

impl SettingsDownload {
    pub fn size_matches_object_info(&self) -> bool {
        self.bytes.len() as u64 == u64::from(self.object_info.object_size)
    }
}

/// What a property read returned.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Reading {
    Value(Vec<u8>),
    Refused(ResponseCode),
    /// The camera answered OK with no data.
    Empty,
}

/// How the camera answered a property write.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WriteAnswer {
    Accepted,
    Refused(ResponseCode),
}

/// One transaction as `transcript.json` records it. The data the camera sent is kept only for
/// property reads: device information and the settings file carry the serial number. A bank
/// name, read or written, is kept only when it is empty or text the tool writes
/// ([`plan::TOOL_TEXT`]); any other is the owner's, and only its length is kept. A bank setting
/// ([`bank::PROPERTIES`]) is kept only while the selector is on the bank named to
/// [`Camera::keep_settings_of`]; under any other bank it is a setting the run doesn't change, and
/// only its length is kept.
#[derive(Clone, Debug, Serialize)]
pub struct Transaction {
    pub operation: String,
    pub params: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub data_out: Option<String>,
    /// The length of a bank name or setting sent and left out of `data_out`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub data_out_withheld: Option<usize>,
    /// The response code, or the transport's error when no response came.
    pub response: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub data_in: Option<String>,
    /// The length of a bank name or setting received and left out of `data_in`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub data_in_withheld: Option<usize>,
}

/// Data as a transcript keeps it: in hex, or, for an owner's bank name or a setting of a bank the
/// transcript doesn't keep, only its length.
enum Kept {
    Hex(String),
    Withheld(usize),
}

/// Whether the transcript keeps the values of the selected bank's settings.
#[derive(Clone, Copy, PartialEq, Eq)]
enum BankSettings {
    Kept,
    Withheld,
}

impl Kept {
    /// `data` from a transaction on `property`.
    fn new(property: Option<u32>, data: &[u8], settings: BankSettings) -> Kept {
        let is_name = property == Some(u32::from(bank::NAME));
        let tool_written = |text: String| text.is_empty() || plan::TOOL_TEXT.contains(&text.as_bytes());
        let is_setting =
            property.and_then(|code| u16::try_from(code).ok()).is_some_and(|code| bank::PROPERTIES.contains(&code));
        let withheld = match (is_name, is_setting) {
            (true, _) => !ptp::decode_string(data).is_ok_and(tool_written),
            (_, true) => settings == BankSettings::Withheld,
            _ => false,
        };
        match withheld {
            true => Kept::Withheld(data.len()),
            false => Kept::Hex(hex_bytes(data)),
        }
    }

    fn split(kept: Option<Kept>) -> (Option<String>, Option<usize>) {
        match kept {
            Some(Kept::Hex(text)) => (Some(text), None),
            Some(Kept::Withheld(length)) => (None, Some(length)),
            None => (None, None),
        }
    }
}

impl Camera {
    /// Opens the camera the connector finds and starts a session.
    pub fn connect(connector: &dyn Connector) -> Result<Camera, CameraError> {
        let transport = connector.connect().map_err(CameraError::Connect)?;
        let mut link =
            Link { transport, transcript: Vec::new(), connection_lost: false, selected: None, kept_bank: None };
        let identity = start_session(&mut link)?;
        Ok(Camera { link, identity })
    }

    pub fn identity(&self) -> &DeviceIdentity {
        &self.identity
    }

    pub fn transport_kind(&self) -> TransportKind {
        self.link.transport.kind()
    }

    /// Every transaction sent so far, in order.
    pub fn transcript(&self) -> &[Transaction] {
        &self.link.transcript
    }

    /// From here on the transcript keeps the values of `bank`'s settings, read or written while
    /// the selector is on it. Until this is called it keeps no bank's.
    pub fn keep_settings_of(&mut self, bank: u16) {
        self.link.kept_bank = Some(bank);
    }

    /// Closes the PTP session and opens a new one, refusing to go on if the camera that answers
    /// isn't the one that was connected.
    /// Under a transport that doesn't open sessions this does nothing.
    pub fn renew_session(&mut self) -> Result<(), CameraError> {
        if !self.transport_kind().opens_sessions() {
            return Ok(());
        }
        // A refused CloseSession leaves nothing to undo; the new session's checks decide whether to go on.
        self.link.transact(Request::new(Operation::CloseSession, &[]))?;
        let identity = start_session(&mut self.link)?;
        if identity != self.identity {
            return Err(CameraError::DifferentCamera);
        }
        Ok(())
    }

    /// Downloads the settings file: `GetObjectInfo(0)`, then `GetObject(0)`.
    pub fn download_settings_file(&mut self) -> Result<SettingsDownload, CameraError> {
        let info = self.link.transact_ok(Operation::GetObjectInfo, &[SETTINGS_FILE_HANDLE])?;
        let object_info = ptp::parse_object_info(&expect_data(Operation::GetObjectInfo, info)?)
            .map_err(|error| CameraError::Malformed(Operation::GetObjectInfo, error))?;
        let object = self.link.transact_ok(Operation::GetObject, &[SETTINGS_FILE_HANDLE])?;
        let bytes = expect_data(Operation::GetObject, object)?;
        Ok(SettingsDownload { bytes, object_info })
    }

    pub fn read_property(&mut self, code: u16) -> Result<Reading, CameraError> {
        let reply = self.link.transact(Request::new(Operation::GetDevicePropValue, &[code.into()]))?;
        Ok(match (reply.code, reply.data) {
            (ResponseCode::OK, Some(bytes)) if !bytes.is_empty() => Reading::Value(bytes),
            (ResponseCode::OK, _) => Reading::Empty,
            (refusal, _) => Reading::Refused(refusal),
        })
    }

    /// Writes `value` to the property. An error means the camera may hold the value or not, and
    /// nothing more is sent.
    pub fn write_property(&mut self, code: u16, value: &[u8]) -> Result<WriteAnswer, CameraError> {
        let reply = self.link.transact(Request::set_property(code, value))?;
        Ok(match reply.code {
            ResponseCode::OK => WriteAnswer::Accepted,
            refusal => WriteAnswer::Refused(refusal),
        })
    }
}

fn start_session(link: &mut Link) -> Result<DeviceIdentity, CameraError> {
    let reply = link.transact_ok(Operation::GetDeviceInfo, &[])?;
    let identity = ptp::parse_device_info(&expect_data(Operation::GetDeviceInfo, reply)?)
        .map_err(|error| CameraError::Malformed(Operation::GetDeviceInfo, error))?;
    if !link.transport.kind().opens_sessions() {
        return Ok(identity);
    }
    let mut reply = link.transact(Request::new(Operation::OpenSession, &[SESSION_ID]))?;
    if reply.code == ResponseCode::SESSION_ALREADY_OPEN {
        // Left open by an earlier run; closing it restarts transaction IDs on both sides.
        link.transact(Request::new(Operation::CloseSession, &[]))?;
        reply = link.transact(Request::new(Operation::OpenSession, &[SESSION_ID]))?;
    }
    if reply.code != ResponseCode::OK {
        return Err(CameraError::Refused(Operation::OpenSession, reply.code));
    }
    Ok(identity)
}

impl Link {
    fn transact(&mut self, request: Request) -> Result<Reply, CameraError> {
        let operation = request.operation;
        if self.connection_lost {
            return Err(CameraError::ConnectionLost);
        }
        let result = self.transport.transact(&request);
        let property = request.params.first().copied();
        let settings = match self.kept_bank.is_some() && self.selected == self.kept_bank {
            true => BankSettings::Kept,
            false => BankSettings::Withheld,
        };
        self.follow_selector(&request, &result);
        let (response, data_in) = match &result {
            Ok(reply) => (
                reply.code.to_string(),
                reply
                    .data
                    .as_deref()
                    .filter(|_| operation == Operation::GetDevicePropValue)
                    .map(|data| Kept::new(property, data, settings)),
            ),
            Err(error) => (format!("no answer: {error}"), None),
        };
        let sent = request.data.as_deref().map(|data| Kept::new(property, data, settings));
        let (data_out, data_out_withheld) = Kept::split(sent);
        let (data_in, data_in_withheld) = Kept::split(data_in);
        self.transcript.push(Transaction {
            operation: operation.name().to_owned(),
            params: request.params.iter().map(|&param| hex(param.into())).collect(),
            data_out,
            data_out_withheld,
            response,
            data_in,
            data_in_withheld,
        });
        result.map_err(|error| {
            self.connection_lost = true;
            CameraError::Transport(operation, error)
        })
    }

    /// Keeps `selected` as the camera's answers give it.
    fn follow_selector(&mut self, request: &Request, result: &Result<Reply, TransportError>) {
        let on_selector = request.params.first() == Some(&u32::from(bank::SELECTOR));
        let answered_ok = result.as_ref().is_ok_and(|reply| reply.code == ResponseCode::OK);
        match request.operation {
            Operation::OpenSession => self.selected = None,
            Operation::SetDevicePropValue if on_selector && answered_ok => {
                self.selected = request.data.as_deref().and_then(bank::as_u16);
            }
            // A write with no answer may have landed or not.
            Operation::SetDevicePropValue if on_selector && result.is_err() => self.selected = None,
            Operation::GetDevicePropValue if on_selector && answered_ok => {
                self.selected = result.as_ref().ok().and_then(|reply| reply.data.as_deref()).and_then(bank::as_u16);
            }
            _ => {}
        }
    }

    fn transact_ok(&mut self, operation: Operation, params: &[u32]) -> Result<Reply, CameraError> {
        let reply = self.transact(Request::new(operation, params))?;
        if reply.code != ResponseCode::OK {
            return Err(CameraError::Refused(operation, reply.code));
        }
        Ok(reply)
    }
}

fn hex_bytes(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

fn expect_data(operation: Operation, reply: Reply) -> Result<Vec<u8>, CameraError> {
    reply.data.ok_or(CameraError::Malformed(operation, MalformedData("no data phase")))
}

#[derive(Debug)]
pub enum CameraError {
    Connect(ConnectError),
    /// The operation's outcome is unknown.
    Transport(Operation, TransportError),
    /// An earlier transaction's outcome is unknown, so this one wasn't sent.
    ConnectionLost,
    Refused(Operation, ResponseCode),
    Malformed(Operation, MalformedData),
    /// A new session answered with another model, firmware or serial number.
    DifferentCamera,
}

impl CameraError {
    /// What the person at the camera can do about it, when there's something to do.
    pub fn advice(&self) -> Option<&'static str> {
        match self {
            CameraError::Connect(ConnectError::NoCamera) => Some(
                "Check that the camera is on, connected with a USB cable that carries data, and set to \
                 USB RAW CONV./BACKUP RESTORE.",
            ),
            CameraError::Connect(ConnectError::InterfaceBusy) => Some(INTERFACE_BUSY_ADVICE),
            CameraError::Refused(Operation::GetObjectInfo, _) => {
                Some("Check that the camera's USB connection setting is USB RAW CONV./BACKUP RESTORE.")
            }
            CameraError::Transport(..) | CameraError::ConnectionLost => {
                Some("Check that auto power off is OFF and the cable is firmly in, then try again.")
            }
            CameraError::DifferentCamera => Some("Connect only the camera you started with, then try again."),
            _ => None,
        }
    }

    /// Whether the camera can still be sent anything: not after a transaction with no answer, nor
    /// once another camera has answered.
    pub fn camera_still_reachable(&self) -> bool {
        !matches!(self, CameraError::Transport(..) | CameraError::ConnectionLost | CameraError::DifferentCamera)
    }
}

#[cfg(target_os = "macos")]
const INTERFACE_BUSY_ADVICE: &str =
    "Quit Photos, Image Capture and X RAW Studio, unplug the camera, plug it back in, and try again.";
#[cfg(not(target_os = "macos"))]
const INTERFACE_BUSY_ADVICE: &str = "Close X RAW Studio and any photo app, unplug the camera, plug it back in, \
     and try again.";

impl fmt::Display for CameraError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            CameraError::Connect(error) => error.fmt(f),
            CameraError::Transport(operation, error) => write!(f, "During {operation}, {error}."),
            CameraError::ConnectionLost => f.write_str("The connection to the camera was lost."),
            CameraError::Refused(operation, code) => write!(f, "The camera refused {operation} ({code})."),
            CameraError::Malformed(operation, error) => {
                write!(f, "The camera's answer to {operation} didn't make sense ({error}).")
            }
            CameraError::DifferentCamera => {
                f.write_str("A different camera answered after the session was renewed, so the run stopped.")
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fake::{Faults, SERIAL, SimulatedConnector};

    #[test]
    fn sends_nothing_after_a_transaction_without_an_answer() {
        // GetDeviceInfo and OpenSession are transactions 0 and 1; the write is 2.
        let connector = SimulatedConnector::new(Faults { disconnect_at: Some(2), ..Faults::default() });
        let mut camera = Camera::connect(&connector).unwrap();
        let error = camera.write_property(0xD18C, &[7, 0]).unwrap_err();
        assert!(matches!(error, CameraError::Transport(Operation::SetDevicePropValue, TransportError::Disconnected)));
        assert!(matches!(camera.read_property(0xD18C), Err(CameraError::ConnectionLost)));
        assert!(!CameraError::ConnectionLost.camera_still_reachable());
        assert_eq!(connector.record.lock().unwrap().requests.len(), 2);
    }

    #[test]
    fn reads_and_writes_a_property() {
        let connector = SimulatedConnector::new(Faults::default());
        let mut camera = Camera::connect(&connector).unwrap();
        assert_eq!(camera.write_property(0xD18C, &[7, 0]).unwrap(), WriteAnswer::Accepted);
        assert_eq!(camera.read_property(0xD18C).unwrap(), Reading::Value(vec![7, 0]));
        assert_eq!(
            camera.write_property(0xD18C, &[9, 0]).unwrap(),
            WriteAnswer::Refused(ResponseCode::INVALID_DEVICE_PROP_VALUE)
        );
        assert_eq!(camera.read_property(0xD000).unwrap(), Reading::Refused(ResponseCode::DEVICE_PROP_NOT_SUPPORTED));
    }

    #[test]
    fn keeps_device_info_and_the_settings_file_out_of_the_transcript() {
        let connector = SimulatedConnector::new(Faults::default());
        let mut camera = Camera::connect(&connector).unwrap();
        camera.download_settings_file().unwrap();
        camera.write_property(0xD18C, &[7, 0]).unwrap();
        camera.read_property(0xD18C).unwrap();
        let transcript = serde_json::to_string(camera.transcript()).unwrap();
        assert!(!transcript.contains(&hex_bytes(SERIAL.as_bytes())));
        let data_in: Vec<_> = camera.transcript().iter().filter_map(|entry| entry.data_in.as_deref()).collect();
        assert_eq!(data_in, ["0700"]);
        let write = &camera.transcript()[camera.transcript().len() - 2];
        assert_eq!(
            (write.operation.as_str(), write.params.as_slice()),
            ("SetDevicePropValue", ["0xD18C".to_owned()].as_slice())
        );
        assert_eq!((write.data_out.as_deref(), write.response.as_str()), (Some("0700"), "0x2001 OK"));
    }

    #[test]
    fn keeps_only_the_tool_s_own_bank_names_in_the_transcript() {
        let connector = SimulatedConnector::new(Faults::default());
        let mut camera = Camera::connect(&connector).unwrap();
        camera.write_property(0xD18C, &[7, 0]).unwrap();
        camera.read_property(bank::NAME).unwrap();
        let probe = ptp::encode_string(plan::NAME_PROBES[0]);
        camera.write_property(bank::NAME, &probe).unwrap();
        camera.read_property(bank::NAME).unwrap();
        let owner = ptp::encode_string("OWNERS RECIPE");
        camera.write_property(bank::NAME, &owner).unwrap();
        let transcript = serde_json::to_string(camera.transcript()).unwrap();
        assert!(!transcript.contains(&hex_bytes(b"OWNERS RECIPE")), "{transcript}");
        let entries = &camera.transcript()[camera.transcript().len() - 4..];
        assert_eq!((entries[0].data_in.as_deref(), entries[0].data_in_withheld), (None, Some(owner.len())));
        assert_eq!(entries[1].data_out, Some(hex_bytes(&probe)));
        assert_eq!(entries[2].data_in, Some(hex_bytes(&probe)));
        assert_eq!((entries[3].data_out.as_deref(), entries[3].data_out_withheld), (None, Some(owner.len())));
    }

    /// The values the transcript's last entry kept: of the data received, and of the data sent.
    fn last_kept(camera: &Camera) -> [Option<&str>; 2] {
        let entry = camera.transcript().last().unwrap();
        [entry.data_in.as_deref(), entry.data_out.as_deref()]
    }

    #[test]
    fn keeps_a_bank_s_settings_in_the_transcript_only_under_the_bank_it_was_told_to_keep() {
        const FILM_SIMULATION: u16 = 0xD192;
        let connector = SimulatedConnector::new(Faults::default());
        let mut camera = Camera::connect(&connector).unwrap();
        camera.write_property(bank::SELECTOR, &[7, 0]).unwrap();
        let Reading::Value(held) = camera.read_property(FILM_SIMULATION).unwrap() else { panic!("no value") };
        assert_eq!(last_kept(&camera), [None, None]);
        assert_eq!(camera.transcript().last().unwrap().data_in_withheld, Some(held.len()));

        camera.keep_settings_of(7);
        camera.read_property(FILM_SIMULATION).unwrap();
        assert_eq!(last_kept(&camera), [Some(hex_bytes(&held).as_str()), None]);
        camera.write_property(FILM_SIMULATION, &held).unwrap();
        assert_eq!(last_kept(&camera), [None, Some(hex_bytes(&held).as_str())]);

        camera.write_property(bank::SELECTOR, &[6, 0]).unwrap();
        camera.read_property(FILM_SIMULATION).unwrap();
        assert_eq!(last_kept(&camera), [None, None]);
        camera.write_property(FILM_SIMULATION, &held).unwrap();
        assert_eq!(last_kept(&camera), [None, None]);
        assert_eq!(camera.transcript().last().unwrap().data_out_withheld, Some(held.len()));

        // A new session leaves the selector unknown until it is read.
        camera.write_property(bank::SELECTOR, &[7, 0]).unwrap();
        camera.renew_session().unwrap();
        camera.read_property(FILM_SIMULATION).unwrap();
        assert_eq!(last_kept(&camera), [None, None]);
        camera.read_property(bank::SELECTOR).unwrap();
        camera.read_property(FILM_SIMULATION).unwrap();
        assert_eq!(last_kept(&camera), [Some(hex_bytes(&held).as_str()), None]);
    }
}
