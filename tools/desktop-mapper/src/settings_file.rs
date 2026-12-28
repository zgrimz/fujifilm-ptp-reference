//! Reading the settings backup file: the header fields that are safe to report and the bytes that
//! differ between two downloads. The layout is the record's chapter 12 (`docs/12-settings-file.md`);
//! each function matches its namesake in `tools/settings_mapper.py`, so that both tools describe a
//! file the same way.

use serde::Serialize;

pub const MAGIC: &[u8; 16] = b"FUJIFILMX-BACKUP";
/// The header runs to the payload length's u32 at 0xA0.
const HEADER_END: usize = 0xA4;

/// Where a settings file holds the body's serial number (record `docs/12-settings-file.md`).
pub const SERIAL_FIELD: std::ops::Range<usize> = 0x34..0x54;

/// The header fields the survey reports. The serial number at 0x34 is never read.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Header {
    pub size: usize,
    pub magic_ok: bool,
    /// Present only when the file is long enough to hold the whole header.
    pub fields: Option<HeaderFields>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HeaderFields {
    pub version: String,
    pub model_field: String,
    pub payload_start: u32,
    pub payload_length: u32,
}

impl HeaderFields {
    pub fn consistent_with(&self, size: usize) -> bool {
        u64::from(self.payload_start) + u64::from(self.payload_length) == size as u64
    }
}

pub fn parse_header(file: &[u8]) -> Header {
    let fields = (file.len() >= HEADER_END).then(|| HeaderFields {
        version: String::from_utf8_lossy(&file[0x10..0x14]).into_owned(),
        model_field: printable_ascii(nul_terminated(&file[0x14..0x34])),
        payload_start: u32_at(file, 0x98),
        payload_length: u32_at(file, 0xA0),
    });
    Header { size: file.len(), magic_ok: file.starts_with(MAGIC), fields }
}

fn nul_terminated(bytes: &[u8]) -> &[u8] {
    bytes.split(|&byte| byte == 0).next().unwrap_or(bytes)
}

fn printable_ascii(bytes: &[u8]) -> String {
    bytes.iter().filter(|&&byte| (0x20..0x7F).contains(&byte)).map(|&byte| byte as char).collect()
}

fn u32_at(file: &[u8], offset: usize) -> u32 {
    u32::from_le_bytes(file[offset..offset + 4].try_into().expect("caller checked the length"))
}

/// Offsets where two downloads differ, counting every byte one has beyond the other's end.
pub fn changed_offsets(a: &[u8], b: &[u8]) -> Vec<usize> {
    let common = a.len().min(b.len());
    let mut offsets: Vec<usize> = (0..common).filter(|&offset| a[offset] != b[offset]).collect();
    offsets.extend(common..a.len().max(b.len()));
    offsets
}

/// A half-open span of offsets, `[start, end)`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Span {
    pub start: usize,
    pub end: usize,
}

impl Serialize for Span {
    /// As `["0xSTART", "0xEND"]`, the form `settings_mapper.py` writes.
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        [hex(self.start as u64), hex(self.end as u64)].serialize(serializer)
    }
}

/// Merges sorted offsets into runs of consecutive bytes.
pub fn spans(sorted_offsets: impl IntoIterator<Item = usize>) -> Vec<Span> {
    let mut out: Vec<Span> = Vec::new();
    for offset in sorted_offsets {
        match out.last_mut() {
            Some(span) if span.end == offset => span.end = offset + 1,
            _ => out.push(Span { start: offset, end: offset + 1 }),
        }
    }
    out
}

/// `0x` and uppercase hexadecimal without padding, as `settings_mapper.py` writes offsets and codes.
pub fn hex(value: u64) -> String {
    format!("0x{value:X}")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file(size: usize) -> Vec<u8> {
        let mut file = vec![0u8; size];
        file[..16].copy_from_slice(MAGIC);
        file[0x10..0x14].copy_from_slice(b"0100");
        file[0x14..0x19].copy_from_slice(b"X-T50");
        file[0x98..0x9C].copy_from_slice(&0xA8u32.to_le_bytes());
        file[0xA0..0xA4].copy_from_slice(&((size - 0xA8) as u32).to_le_bytes());
        file
    }

    #[test]
    fn reads_the_header_fields() {
        let header = parse_header(&file(0x200));
        assert!(header.magic_ok);
        let fields = header.fields.unwrap();
        assert_eq!((fields.version.as_str(), fields.model_field.as_str()), ("0100", "X-T50"));
        assert_eq!((fields.payload_start, fields.payload_length), (0xA8, 0x158));
        assert!(fields.consistent_with(0x200));
    }

    #[test]
    fn reports_only_size_and_magic_for_a_short_file() {
        let header = parse_header(&file(0x200)[..0xA3]);
        assert_eq!(header, Header { size: 0xA3, magic_ok: true, fields: None });
    }

    #[test]
    fn keeps_only_printable_ascii_in_the_model_field() {
        let mut bytes = file(0x200);
        bytes[0x15] = 0x07;
        assert_eq!(parse_header(&bytes).fields.unwrap().model_field, "XT50");
    }

    #[test]
    fn counts_extra_bytes_as_changed() {
        assert_eq!(changed_offsets(&[1, 2, 3], &[1, 9, 3, 4, 5]), vec![1, 3, 4]);
    }

    #[test]
    fn merges_consecutive_offsets_into_half_open_spans() {
        let merged = spans([3, 4, 5, 9]);
        assert_eq!(merged, vec![Span { start: 3, end: 6 }, Span { start: 9, end: 10 }]);
        assert_eq!(serde_json::to_string(&merged).unwrap(), r#"[["0x3","0x6"],["0x9","0xA"]]"#);
    }
}
