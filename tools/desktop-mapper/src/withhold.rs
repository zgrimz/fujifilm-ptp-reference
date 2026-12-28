//! Keeping the camera's identity out of the settings files a run writes.
//!
//! A settings file holds the body's serial number, text its owner entered and binary data, at
//! places that differ between bodies, and a map runs on bodies whose layout nobody has measured. So
//! no rule can tell identity from settings by looking at the bytes. What a run needs from a file is
//! its header and the bytes that change while the run changes settings, which is what `analyze`
//! reads. A run therefore writes the header fields `analyze` reads ([`KEPT_HEADER`]) and withholds
//! every other byte, written as zero, until a download shows it changed: it is then a setting, and
//! is written as it is in that download and every one after. Each file written before then gets
//! that byte as the first download held it, which they all did, so every difference between two
//! files the run writes is the difference between the two downloads.
//!
//! Two kinds of change aren't settings:
//!
//! - A bank name the map writes over. Where its test name lands, the first download held the
//!   owner's name for that bank. Those bytes stay withheld for good. Where a download holds the
//!   owner's name there, they are written as filler with the same byte sum, so that a checksum
//!   that follows the byte sum still fits the change; anything else there (the test name, the
//!   camera's padding) is written as it is.
//! - More than [`MOST_REVEALED_AT_ONCE`] withheld bytes changing together, apart from text the tool
//!   wrote: an edited text or data block rather than a setting. Those bytes stay withheld for good,
//!   written as filler with the byte sum they have in each download, and the download records only
//!   how many changed.
//!
//! The true first download is needed to apply the rule to later downloads. The map keeps it in the
//! tool's private folder, never in the run folder.

use std::ops::Range;

use serde_json::{Map, Value, json};

use crate::settings_file::{Span, spans};

/// What a run writes of each file as it is: the bytes before the serial number at 0x34, and the
/// payload start at 0x98 and payload length at 0xA0 that `analyze` reads (record
/// `docs/12-settings-file.md`, "The file"). Every other byte is withheld until it changes.
pub const KEPT_HEADER: [Range<usize>; 3] = [0..0x34, 0x98..0x9C, 0xA0..0xA4];

/// The most withheld bytes one download may reveal together, gaps of up to [`GAP`] unchanged bytes
/// not counted. A swept setting changes a field of a few bytes and the checksum; a block of text
/// or data changes more.
pub const MOST_REVEALED_AT_ONCE: usize = 8;
/// Changed bytes this far apart or closer count as one change.
pub const GAP: usize = 2;

const WITHHELD: &str = "withheld";
const NAMES: &str = "withheld_names";
const EDITED: &str = "withheld_edited";

/// How a run writes one offset.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Class {
    /// Written as it is.
    Real,
    /// Written as zero.
    Withheld,
    /// Part of the bank-name field with this index.
    Name(usize),
    /// Part of the edited block with this index.
    Edited(usize),
}

/// A bank name's bytes in the first download, and the filler that stands for them.
#[derive(Clone, Debug)]
struct NameField {
    start: usize,
    filler: Vec<u8>,
}

/// What a run withholds, and what it has let through.
#[derive(Clone, Debug)]
pub struct Withholding {
    first: Vec<u8>,
    classes: Vec<Class>,
    names: Vec<NameField>,
    /// Each edited block's offsets, in order.
    edited: Vec<Vec<usize>>,
}

/// One download as a run writes it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WithheldFile(Vec<u8>);

impl WithheldFile {
    pub fn bytes(&self) -> &[u8] {
        &self.0
    }
}

/// Bytes to write at `offset` in every file a run wrote before.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Patch {
    pub offset: usize,
    pub bytes: Vec<u8>,
}

/// What [`Withholding::take`] makes of a download.
#[derive(Clone, Debug)]
pub struct Taken {
    pub file: WithheldFile,
    /// What the files written before this one need, so that they agree with it.
    pub earlier: Vec<Patch>,
    /// Withheld bytes that first changed in this download and stay withheld.
    pub withheld_changes: usize,
}

impl Withholding {
    /// Starts from a run's first download, and returns it as the run writes it.
    pub fn new(first: Vec<u8>) -> (Withholding, WithheldFile) {
        let classes = (0..first.len())
            .map(
                |offset| {
                    if KEPT_HEADER.iter().any(|kept| kept.contains(&offset)) { Class::Real } else { Class::Withheld }
                },
            )
            .collect();
        let withholding = Withholding { first, classes, names: Vec::new(), edited: Vec::new() };
        let file = withholding.render(&withholding.first, &[]);
        (withholding, file)
    }

    /// Takes a later download. `tool_text` is the text the tool has written to the camera, which
    /// is never withheld and never counts as an edit.
    pub fn take(&mut self, download: &[u8], tool_text: &[&[u8]]) -> Taken {
        let written_by_tool = occurrences(download, tool_text);
        let changed: Vec<usize> = (0..self.first.len().min(download.len()))
            .filter(|&offset| self.classes[offset] == Class::Withheld && download[offset] != self.first[offset])
            .collect();
        let mut earlier = Vec::new();
        let mut withheld_changes = 0;
        for cluster in clusters(&changed) {
            earlier.extend(self.find_name(&cluster, &written_by_tool));
            let open: Vec<usize> =
                cluster.into_iter().filter(|&offset| self.classes[offset] == Class::Withheld).collect();
            let edited = open.iter().filter(|offset| !written_by_tool.contains(offset)).count();
            if edited > MOST_REVEALED_AT_ONCE {
                withheld_changes += edited;
                earlier.extend(self.keep_edited(open));
            } else {
                earlier.extend(self.reveal(open));
            }
        }
        Taken { file: self.render(download, &written_by_tool), earlier: merge(earlier), withheld_changes }
    }

    /// Where `cluster` holds text the tool wrote, the bank name the first download held there
    /// becomes a name field. Returns the patch for the files already written.
    fn find_name(&mut self, cluster: &[usize], written_by_tool: &[usize]) -> Option<Patch> {
        let start = *cluster.iter().find(|offset| written_by_tool.contains(offset))?;
        let end = (start..self.first.len())
            .find(|&offset| self.first[offset] == 0 || self.classes[offset] != Class::Withheld)
            .unwrap_or(self.first.len());
        if end == start {
            return None;
        }
        let filler = filler(&self.first[start..end]);
        let index = self.names.len();
        self.classes[start..end].fill(Class::Name(index));
        self.names.push(NameField { start, filler: filler.clone() });
        Some(Patch { offset: start, bytes: filler })
    }

    /// Returns one patch per offset; [`merge`] joins neighbours. A block can skip offsets already
    /// let through, which the patches leave alone.
    fn keep_edited(&mut self, offsets: Vec<usize>) -> Vec<Patch> {
        let index = self.edited.len();
        offsets.iter().for_each(|&offset| self.classes[offset] = Class::Edited(index));
        let before: Vec<u8> = offsets.iter().map(|&offset| self.first[offset]).collect();
        let patches = offsets.iter().zip(filler(&before)).map(|(&offset, byte)| Patch { offset, bytes: vec![byte] });
        let patches = patches.collect();
        self.edited.push(offsets);
        patches
    }

    fn reveal(&mut self, offsets: Vec<usize>) -> Vec<Patch> {
        offsets
            .into_iter()
            .map(|offset| {
                self.classes[offset] = Class::Real;
                Patch { offset, bytes: vec![self.first[offset]] }
            })
            .collect()
    }

    fn render(&self, download: &[u8], written_by_tool: &[usize]) -> WithheldFile {
        let mut out = vec![0u8; download.len()];
        for (offset, (&class, &byte)) in self.classes.iter().zip(download).enumerate() {
            out[offset] = match class {
                Class::Real => byte,
                Class::Withheld | Class::Edited(_) => 0,
                Class::Name(index) => {
                    let name = &self.names[index];
                    if byte == self.first[offset] && !written_by_tool.contains(&offset) {
                        name.filler[offset - name.start]
                    } else {
                        byte
                    }
                }
            };
        }
        for offsets in &self.edited {
            let held: Vec<u8> = offsets.iter().filter_map(|&offset| download.get(offset).copied()).collect();
            if held.len() == offsets.len() {
                offsets.iter().zip(filler(&held)).for_each(|(&offset, byte)| out[offset] = byte);
            }
        }
        WithheldFile(out)
    }

    /// Adds what the run withholds to its meta: every withheld span, and among them the bank
    /// names and edited blocks, as offsets only.
    pub fn record(&self, meta: &mut Map<String, Value>) {
        let withheld = spans((0..self.classes.len()).filter(|&offset| self.classes[offset] != Class::Real));
        let names: Vec<Span> =
            self.names.iter().map(|name| Span { start: name.start, end: name.start + name.filler.len() }).collect();
        let edited: Vec<Vec<Span>> = self.edited.iter().map(|offsets| spans(offsets.iter().copied())).collect();
        meta.insert(WITHHELD.into(), json!(withheld));
        meta.insert(NAMES.into(), json!(names));
        meta.insert(EDITED.into(), json!(edited));
    }

    /// The withholding a run's meta recorded, with the true first download; none when the meta
    /// records none or doesn't fit `first`.
    pub fn recorded(first: Vec<u8>, meta: &Map<String, Value>) -> Option<Withholding> {
        let size = first.len();
        let mut classes = vec![Class::Real; size];
        for span in read_spans(meta.get(WITHHELD)?)? {
            classes.get_mut(span)?.fill(Class::Withheld);
        }
        let mut names = Vec::new();
        for (index, span) in read_spans(meta.get(NAMES)?)?.into_iter().enumerate() {
            classes.get_mut(span.clone())?.fill(Class::Name(index));
            names.push(NameField { start: span.start, filler: filler(&first[span]) });
        }
        let mut edited = Vec::new();
        for (index, block) in meta.get(EDITED)?.as_array()?.iter().enumerate() {
            let offsets: Vec<usize> = read_spans(block)?.into_iter().flatten().collect();
            for &offset in &offsets {
                *classes.get_mut(offset)? = Class::Edited(index);
            }
            edited.push(offsets);
        }
        Some(Withholding { first, classes, names, edited })
    }
}

/// `bytes.len()` bytes with the same sum: each the quotient or one more, the larger first. Equal
/// inputs give equal filler.
fn filler(bytes: &[u8]) -> Vec<u8> {
    let count = bytes.len();
    let sum: usize = bytes.iter().map(|&byte| usize::from(byte)).sum();
    let (quotient, remainder) = (sum / count, sum % count);
    // Each byte is at most 255, so the quotient is too, and is below 255 whenever there's a remainder.
    (0..count).map(|index| (quotient + usize::from(index < remainder)) as u8).collect()
}

/// The offsets of every occurrence of each text in `download`.
fn occurrences(download: &[u8], texts: &[&[u8]]) -> Vec<usize> {
    let mut offsets = Vec::new();
    for text in texts.iter().filter(|text| !text.is_empty()) {
        for start in 0..download.len().saturating_sub(text.len() - 1) {
            if download[start..].starts_with(text) {
                offsets.extend(start..start + text.len());
            }
        }
    }
    offsets.sort_unstable();
    offsets.dedup();
    offsets
}

/// Sorted offsets in groups whose neighbours are at most [`GAP`] unchanged bytes apart.
fn clusters(sorted: &[usize]) -> Vec<Vec<usize>> {
    let mut out: Vec<Vec<usize>> = Vec::new();
    for &offset in sorted {
        match out.last_mut() {
            Some(cluster) if offset - cluster[cluster.len() - 1] <= GAP + 1 => cluster.push(offset),
            _ => out.push(vec![offset]),
        }
    }
    out
}

/// Joins single-byte patches at neighbouring offsets.
fn merge(mut patches: Vec<Patch>) -> Vec<Patch> {
    patches.sort_by_key(|patch| patch.offset);
    let mut out: Vec<Patch> = Vec::new();
    for patch in patches {
        match out.last_mut() {
            Some(last) if last.offset + last.bytes.len() == patch.offset => last.bytes.extend(patch.bytes),
            _ => out.push(patch),
        }
    }
    out
}

fn read_spans(value: &Value) -> Option<Vec<Range<usize>>> {
    let offset = |value: &Value| usize::from_str_radix(value.as_str()?.strip_prefix("0x")?, 16).ok();
    value.as_array()?.iter().map(|span| Some(offset(span.get(0)?)?..offset(span.get(1)?)?)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const SIZE: usize = 0x200;
    const NAME_AT: usize = 0x100;
    const PROBE: &[u8] = b"MAPPER-A";

    /// A file with a header, an owner's name at `NAME_AT`, a serial and a setting at 0x80.
    fn file() -> Vec<u8> {
        let mut file = vec![0u8; SIZE];
        file[..16].copy_from_slice(b"FUJIFILMX-BACKUP");
        file[0x34..0x3C].copy_from_slice(b"SERIAL01");
        file[0x98] = 0xA8;
        file[0x80] = 5;
        file[NAME_AT..NAME_AT + 10].copy_from_slice(b"OWNER NAME");
        file
    }

    fn sum(bytes: &[u8]) -> usize {
        bytes.iter().map(|&byte| usize::from(byte)).sum()
    }

    #[test]
    fn writes_only_the_header_of_the_first_download() {
        let (_, written) = Withholding::new(file());
        let bytes = written.bytes();
        assert_eq!(&bytes[..0x34], &file()[..0x34]);
        assert_eq!(bytes[0x98], 0xA8);
        assert!(bytes[0x34..0x98].iter().chain(&bytes[0xA4..]).all(|&byte| byte == 0));
    }

    #[test]
    fn lets_a_changed_byte_through_and_patches_the_earlier_files() {
        let (mut withholding, _) = Withholding::new(file());
        let mut second = file();
        second[0x80] = 6;
        let taken = withholding.take(&second, &[]);
        assert_eq!(taken.file.bytes()[0x80], 6);
        assert_eq!(taken.earlier, [Patch { offset: 0x80, bytes: vec![5] }]);
        assert_eq!(taken.withheld_changes, 0);
        assert_eq!(withholding.take(&file(), &[]).file.bytes()[0x80], 5);
    }

    #[test]
    fn keeps_an_edited_block_withheld_with_its_byte_sum() {
        let (mut withholding, _) = Withholding::new(file());
        let mut edited = file();
        edited[0x34..0x3C].copy_from_slice(b"OTHERONE");
        edited[0x3E] = 1; // two unchanged bytes away, so part of the same change
        let taken = withholding.take(&edited, &[]);
        assert_eq!(taken.withheld_changes, 9);
        let block = &taken.file.bytes()[0x34..0x3F];
        assert_ne!(&block[..8], b"OTHERONE");
        assert_eq!(sum(block), sum(&edited[0x34..0x3F]));
        assert_eq!(taken.earlier.iter().map(|patch| patch.offset).collect::<Vec<_>>(), [0x34, 0x3E]);
        let patched: Vec<u8> = taken.earlier.iter().flat_map(|patch| patch.bytes.clone()).collect();
        assert_eq!(sum(&patched), sum(&file()[0x34..0x3F]));
        assert!(!taken.earlier[0].bytes.windows(8).any(|window| window == b"SERIAL01"));
        // Later changes in the block stay withheld too.
        let mut again = edited.clone();
        again[0x35] = b'Z';
        assert!(!withholding.take(&again, &[]).file.bytes()[0x34..0x3F].contains(&b'Z'));
    }

    #[test]
    fn writes_the_test_name_and_a_same_sum_filler_for_the_owner_s_name() {
        let (mut withholding, _) = Withholding::new(file());
        let mut probed = file();
        probed[NAME_AT..NAME_AT + 10].fill(0);
        probed[NAME_AT..NAME_AT + PROBE.len()].copy_from_slice(PROBE);
        let taken = withholding.take(&probed, &[PROBE]);
        assert_eq!(&taken.file.bytes()[NAME_AT..NAME_AT + 10], b"MAPPER-A\0\0");
        let patch = &taken.earlier[0];
        assert_eq!((patch.offset, patch.bytes.len()), (NAME_AT, 10));
        assert_eq!(sum(&patch.bytes), sum(b"OWNER NAME"));
        assert_ne!(patch.bytes, b"OWNER NAME");
        assert_eq!(taken.withheld_changes, 0);
        // The owner's name back again: the same filler, never the name.
        let restored = withholding.take(&file(), &[PROBE]);
        assert_eq!(&restored.file.bytes()[NAME_AT..NAME_AT + 10], patch.bytes.as_slice());
        assert!(restored.earlier.is_empty());
    }

    #[test]
    fn never_lets_a_short_owner_s_name_through() {
        let mut short = file();
        short[NAME_AT..NAME_AT + 10].fill(0);
        short[NAME_AT..NAME_AT + 2].copy_from_slice(b"BW");
        let (mut withholding, _) = Withholding::new(short.clone());
        let mut probed = short.clone();
        probed[NAME_AT..NAME_AT + PROBE.len()].copy_from_slice(PROBE);
        let taken = withholding.take(&probed, &[PROBE]);
        assert_eq!(&taken.file.bytes()[NAME_AT..NAME_AT + PROBE.len()], PROBE);
        let patch = &taken.earlier[0];
        assert_eq!(patch.offset, NAME_AT);
        assert_ne!(&patch.bytes[..2], b"BW");
        assert!(!withholding.take(&short, &[PROBE]).file.bytes().windows(2).any(|window| window == b"BW"));
    }

    #[test]
    fn carries_over_through_the_meta() {
        let (mut withholding, _) = Withholding::new(file());
        let mut probed = file();
        probed[NAME_AT..NAME_AT + 10].fill(0);
        probed[NAME_AT..NAME_AT + PROBE.len()].copy_from_slice(PROBE);
        probed[0x80] = 6;
        probed[0x34..0x3C].copy_from_slice(b"OTHERONE");
        probed[0x3E] = 1;
        withholding.take(&probed, &[PROBE]);
        let mut meta = Map::new();
        withholding.record(&mut meta);
        assert_eq!(meta[NAMES], json!([["0x100", "0x10A"]]));
        assert_eq!(meta[EDITED], json!([[["0x34", "0x3C"], ["0x3E", "0x3F"]]]));
        let mut resumed = Withholding::recorded(file(), &meta).unwrap();
        let mut later = probed.clone();
        later[0x81] = 9;
        assert_eq!(resumed.take(&later, &[]).file, withholding.take(&later, &[]).file);
        assert_eq!(meta[WITHHELD][0], json!(["0x34", "0x80"]));
    }

    #[test]
    fn makes_filler_with_the_same_sum() {
        assert_eq!(filler(b"\x01\x02\x04"), [3, 2, 2]);
        assert_eq!(filler(&[255, 255]), [255, 255]);
        assert_eq!(filler(b"ab"), filler(b"ba"));
    }

    #[test]
    fn groups_changes_two_unchanged_bytes_apart() {
        assert_eq!(clusters(&[1, 2, 5, 9]), [vec![1, 2, 5], vec![9]]);
    }
}
