//! PTP operations, response codes and datasets, as the record's chapter 1 (`docs/01-transport.md`)
//! describes them. Nothing here talks to a camera.

use std::fmt;

/// The operations this tool sends. Only `SetDevicePropValue` changes anything on the camera.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Operation {
    GetDeviceInfo,
    OpenSession,
    CloseSession,
    GetObjectInfo,
    GetObject,
    GetDevicePropValue,
    SetDevicePropValue,
}

impl Operation {
    pub fn code(self) -> u16 {
        match self {
            Operation::GetDeviceInfo => 0x1001,
            Operation::OpenSession => 0x1002,
            Operation::CloseSession => 0x1003,
            Operation::GetObjectInfo => 0x1008,
            Operation::GetObject => 0x1009,
            Operation::GetDevicePropValue => 0x1015,
            Operation::SetDevicePropValue => 0x1016,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Operation::GetDeviceInfo => "GetDeviceInfo",
            Operation::OpenSession => "OpenSession",
            Operation::CloseSession => "CloseSession",
            Operation::GetObjectInfo => "GetObjectInfo",
            Operation::GetObject => "GetObject",
            Operation::GetDevicePropValue => "GetDevicePropValue",
            Operation::SetDevicePropValue => "SetDevicePropValue",
        }
    }

    /// Whether the camera answers with a data phase before its response.
    pub fn returns_data(self) -> bool {
        matches!(
            self,
            Operation::GetDeviceInfo | Operation::GetObjectInfo | Operation::GetObject | Operation::GetDevicePropValue
        )
    }
}

impl fmt::Display for Operation {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.name())
    }
}

/// A response code, kept as the camera sent it so that an unknown code is still reported exactly.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct ResponseCode(pub u16);

impl ResponseCode {
    pub const OK: ResponseCode = ResponseCode(0x2001);
    pub const OPERATION_NOT_SUPPORTED: ResponseCode = ResponseCode(0x2005);
    pub const DEVICE_PROP_NOT_SUPPORTED: ResponseCode = ResponseCode(0x200A);
    pub const INVALID_DEVICE_PROP_VALUE: ResponseCode = ResponseCode(0x201C);
    pub const SESSION_ALREADY_OPEN: ResponseCode = ResponseCode(0x201E);

    fn name(self) -> Option<&'static str> {
        Some(match self.0 {
            0x2001 => "OK",
            0x2002 => "General Error",
            0x2003 => "Session Not Open",
            0x2005 => "Operation Not Supported",
            0x2006 => "Parameter Not Supported",
            0x2009 => "Invalid ObjectHandle",
            0x200A => "DeviceProp Not Supported",
            0x200F => "Access Denied",
            0x2015 => "No Valid ObjectInfo",
            0x2019 => "Device Busy",
            0x201C => "Invalid DeviceProp Value",
            0x201D => "Invalid Parameter",
            0x201E => "Session Already Open",
            _ => return None,
        })
    }
}

impl fmt::Display for ResponseCode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.name() {
            Some(name) => write!(f, "0x{:04X} {}", self.0, name),
            None => write!(f, "0x{:04X}", self.0),
        }
    }
}

/// A command to the camera: one operation, up to five parameters, and the data it sends, which
/// only a property write has.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Request {
    pub operation: Operation,
    pub params: Vec<u32>,
    pub data: Option<Vec<u8>>,
}

impl Request {
    pub fn new(operation: Operation, params: &[u32]) -> Request {
        Request { operation, params: params.to_vec(), data: None }
    }

    /// `SetDevicePropValue(code)` with `value` as its data phase.
    pub fn set_property(code: u16, value: &[u8]) -> Request {
        Request { operation: Operation::SetDevicePropValue, params: vec![code.into()], data: Some(value.to_vec()) }
    }
}

/// The camera's answer: its response code, response parameters, and the data phase when the
/// operation has one and the camera sent it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Reply {
    pub code: ResponseCode,
    pub params: Vec<u32>,
    pub data: Option<Vec<u8>>,
}

/// A dataset or container the camera sent that doesn't parse.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MalformedData(pub &'static str);

impl fmt::Display for MalformedData {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.0)
    }
}

/// The body's serial number, from `GetDeviceInfo`. It is compared to tell one camera from another
/// and never printed, logged or written to disk: a run records its keyed hash ([`crate::serial_hash`]).
#[derive(Clone, PartialEq, Eq)]
pub struct SerialNumber(String);

impl SerialNumber {
    #[cfg(test)]
    pub(crate) fn new(text: String) -> SerialNumber {
        SerialNumber(text)
    }

    /// Whether the camera reported no serial number.
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// The serial, for hashing it; nothing else may read it.
    pub(crate) fn text(&self) -> &str {
        &self.0
    }
}

impl fmt::Debug for SerialNumber {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("SerialNumber(<not shown>)")
    }
}

/// What `GetDeviceInfo` says about the body. Two connections are the same camera only when all
/// four fields agree.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DeviceIdentity {
    pub manufacturer: String,
    pub model: String,
    pub firmware: String,
    pub serial: SerialNumber,
}

/// Parses the `GetDeviceInfo` dataset (ISO 15740 §5.5.1) as far as the serial number.
pub fn parse_device_info(data: &[u8]) -> Result<DeviceIdentity, MalformedData> {
    let mut reader = Reader::new(data);
    reader.skip(2 + 4 + 2)?; // standard version, vendor extension ID and version
    reader.string()?; // vendor extension description
    reader.skip(2)?; // functional mode
    for _ in 0..5 {
        reader.u16_array()?; // operations, events, properties, capture formats, image formats
    }
    let manufacturer = reader.string()?;
    let model = reader.string()?;
    let firmware = reader.string()?;
    let serial = SerialNumber(reader.string()?);
    Ok(DeviceIdentity { manufacturer, model, firmware, serial })
}

/// The two `ObjectInfo` fields the settings file download checks.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ObjectInfo {
    pub object_format: u16,
    pub object_size: u32,
}

/// Reads the object format (offset 4) and compressed size (offset 8) of an `ObjectInfo` dataset.
pub fn parse_object_info(data: &[u8]) -> Result<ObjectInfo, MalformedData> {
    let mut reader = Reader::new(data);
    reader.skip(4)?; // storage ID
    let object_format = reader.u16()?;
    reader.skip(2)?; // protection status
    let object_size = reader.u32()?;
    Ok(ObjectInfo { object_format, object_size })
}

/// Decodes a PTP string that fills `data` exactly.
pub fn decode_string(data: &[u8]) -> Result<String, MalformedData> {
    let mut reader = Reader::new(data);
    let text = reader.string()?;
    if reader.offset != data.len() {
        return Err(MalformedData("bytes after the PTP string"));
    }
    Ok(text)
}

/// Encodes a PTP string: a count of UTF-16 code units including the terminator, then the units.
pub fn encode_string(text: &str) -> Vec<u8> {
    if text.is_empty() {
        return vec![0];
    }
    let units: Vec<u16> = text.encode_utf16().chain(std::iter::once(0)).collect();
    let count = u8::try_from(units.len()).expect("PTP strings in this tool are short");
    let mut out = vec![count];
    for unit in units {
        out.extend_from_slice(&unit.to_le_bytes());
    }
    out
}

struct Reader<'a> {
    data: &'a [u8],
    offset: usize,
}

impl<'a> Reader<'a> {
    fn new(data: &'a [u8]) -> Reader<'a> {
        Reader { data, offset: 0 }
    }

    fn take(&mut self, count: usize) -> Result<&'a [u8], MalformedData> {
        let end = self.offset.checked_add(count).filter(|&end| end <= self.data.len());
        let end = end.ok_or(MalformedData("dataset ends early"))?;
        let bytes = &self.data[self.offset..end];
        self.offset = end;
        Ok(bytes)
    }

    fn skip(&mut self, count: usize) -> Result<(), MalformedData> {
        self.take(count).map(|_| ())
    }

    fn u16(&mut self) -> Result<u16, MalformedData> {
        let bytes = self.take(2)?;
        Ok(u16::from_le_bytes([bytes[0], bytes[1]]))
    }

    fn u32(&mut self) -> Result<u32, MalformedData> {
        let bytes = self.take(4)?;
        Ok(u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]))
    }

    fn u16_array(&mut self) -> Result<(), MalformedData> {
        let count = self.u32()? as usize;
        self.skip(count.checked_mul(2).ok_or(MalformedData("array length overflows"))?)
    }

    fn string(&mut self) -> Result<String, MalformedData> {
        let count = self.take(1)?[0] as usize;
        if count == 0 {
            return Ok(String::new());
        }
        let bytes = self.take(2 * count)?;
        let units: Vec<u16> = bytes.as_chunks::<2>().0.iter().map(|pair| u16::from_le_bytes(*pair)).collect();
        let (terminator, text) = units.split_last().expect("count is at least one");
        if *terminator != 0 {
            return Err(MalformedData("PTP string has no terminator"));
        }
        String::from_utf16(text).map_err(|_| MalformedData("PTP string isn't valid UTF-16"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fake::device_info_dataset as device_info;

    #[test]
    fn parses_the_identity_from_device_info() {
        let identity = parse_device_info(&device_info("FUJIFILM", "X-T50", "1.32", "SECRET")).unwrap();
        assert_eq!((identity.manufacturer.as_str(), identity.model.as_str()), ("FUJIFILM", "X-T50"));
        assert_eq!(identity.firmware, "1.32");
        assert_eq!(identity.serial, SerialNumber("SECRET".into()));
    }

    #[test]
    fn never_shows_the_serial_number() {
        let identity = parse_device_info(&device_info("FUJIFILM", "X-T50", "1.32", "SECRET")).unwrap();
        assert!(!format!("{identity:?}").contains("SECRET"));
    }

    #[test]
    fn refuses_a_truncated_device_info() {
        let data = device_info("FUJIFILM", "X-T50", "1.32", "SECRET");
        assert_eq!(parse_device_info(&data[..data.len() - 3]), Err(MalformedData("dataset ends early")));
    }

    #[test]
    fn reads_format_and_size_from_object_info() {
        let mut data = vec![0; 52];
        data[4..6].copy_from_slice(&0x5000u16.to_le_bytes());
        data[8..12].copy_from_slice(&70_524u32.to_le_bytes());
        assert_eq!(parse_object_info(&data), Ok(ObjectInfo { object_format: 0x5000, object_size: 70_524 }));
        assert!(parse_object_info(&data[..11]).is_err());
    }

    #[test]
    fn decodes_a_name_and_the_unnamed_form() {
        assert_eq!(decode_string(&encode_string("C7 LOOK")), Ok("C7 LOOK".to_owned()));
        assert_eq!(decode_string(&[1, 0, 0]), Ok(String::new()));
        assert_eq!(decode_string(&[0]), Ok(String::new()));
        assert!(decode_string(&[1, 0, 0, 0]).is_err());
    }

    #[test]
    fn names_known_response_codes_and_keeps_unknown_ones() {
        assert_eq!(ResponseCode(0x201C).to_string(), "0x201C Invalid DeviceProp Value");
        assert_eq!(ResponseCode(0xA001).to_string(), "0xA001");
    }
}
