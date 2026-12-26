//! One signed APK written from front to back, in parts: a range of an input as it is, or new bytes.
//! Nothing is kept but the list of entries, so its size does not matter; a page puts the parts
//! together as a `Blob`, which the browser keeps on the disk.
//!
//! Stored entries start where Android wants them: libraries on 16 KB pages, the rest on 4 bytes.

use std::io::{Read, Seek, SeekFrom};
use std::ops::Range;

use anyhow::{Context, ensure};
use ring::digest::SHA256;

use crate::apk;
use crate::key::Pair;
use crate::sign::{self, CHUNK, Contents, END_MAGIC};

/// A piece of the APK, in the order of the file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Part {
    /// These bytes of the input with this number.
    Copy {
        input: usize,
        range: Range<u64>,
    },
    Bytes(Vec<u8>),
}

const LOCAL_MAGIC: &[u8] = b"PK\x03\x04";
const CENTRAL_MAGIC: &[u8] = b"PK\x01\x02";
/// 1981-01-01, so that the same input gives the same APK.
const DATE: u32 = 0x0021_0000;
/// The extra field Android's tools fill the gap before an aligned entry with.
const ALIGNMENT_FIELD: u16 = 0xD935;
const UTF8: u16 = 1 << 11;

/// What the headers say of an entry.
#[derive(Debug, Clone, Copy)]
pub struct About<'a> {
    pub name: &'a str,
    pub deflated: bool,
    pub crc: u32,
    /// In the file, and unpacked.
    pub packed: u64,
    pub size: u64,
}

pub struct Writer<'a, F> {
    pair: &'a Pair,
    emit: F,
    contents: Contents,
    /// What is written and not digested yet, less than a chunk.
    pending: Vec<u8>,
    at: u64,
    central: Vec<u8>,
    count: u16,
}

impl<'a, F: FnMut(Part) -> anyhow::Result<()>> Writer<'a, F> {
    pub fn new(pair: &'a Pair, emit: F) -> Self {
        Self {
            pair,
            emit,
            contents: Contents::new(&SHA256),
            pending: Vec::with_capacity(CHUNK),
            at: 0,
            central: Vec::new(),
            count: 0,
        }
    }

    fn digest(&mut self, mut bytes: &[u8]) -> anyhow::Result<()> {
        self.at += bytes.len() as u64;
        while !bytes.is_empty() {
            let (now, rest) = bytes.split_at(bytes.len().min(CHUNK - self.pending.len()));
            self.pending.extend(now);
            bytes = rest;
            if self.pending.len() == CHUNK {
                self.contents.add_chunk(&self.pending)?;
                self.pending.clear();
            }
        }
        Ok(())
    }

    pub fn bytes(&mut self, bytes: Vec<u8>) -> anyhow::Result<()> {
        self.digest(&bytes)?;
        (self.emit)(Part::Bytes(bytes))
    }

    /// Copies a range of `from`, the input with the number `input`.
    pub fn copy<R: Read + Seek>(
        &mut self,
        input: usize,
        from: &mut R,
        range: Range<u64>,
    ) -> anyhow::Result<()> {
        each_piece(from, range.clone(), |piece| self.digest(piece))?;
        (self.emit)(Part::Copy { input, range })
    }

    /// The headers of the next entry; its bytes have to follow.
    pub fn entry(&mut self, about: &About<'_>) -> anyhow::Result<()> {
        let too_large = "too large for an APK";
        let name = about.name.as_bytes();
        let name_len = u16::try_from(name.len()).context("a name that is too long")?;
        let start = u32::try_from(self.at).context(too_large)?;
        let packed = u32::try_from(about.packed).context(too_large)?;
        let size = u32::try_from(about.size).context(too_large)?;
        let (method, version) = if about.deflated {
            (8u16, 20u16)
        } else {
            (0, 10)
        };
        let flags = if about.name.is_ascii() { 0 } else { UTF8 };

        let extra = if about.deflated {
            Vec::new()
        } else {
            gap(
                self.at + 30 + u64::from(name_len),
                apk::alignment(about.name),
            )
        };
        // What both headers have in common.
        let common = [
            &version.to_le_bytes()[..],
            &flags.to_le_bytes(),
            &method.to_le_bytes(),
            &DATE.to_le_bytes(),
            &about.crc.to_le_bytes(),
            &packed.to_le_bytes(),
            &size.to_le_bytes(),
            &name_len.to_le_bytes(),
        ]
        .concat();
        let extra_len = extra.len() as u16;
        self.bytes([LOCAL_MAGIC, &common, &extra_len.to_le_bytes(), name, &extra].concat())?;

        self.central.extend(CENTRAL_MAGIC);
        self.central.extend(20u16.to_le_bytes());
        self.central.extend(common);
        // No extra field, comment, disk or attributes.
        self.central.extend([0; 12]);
        self.central.extend(start.to_le_bytes());
        self.central.extend(name);
        self.count = self.count.checked_add(1).context("too many entries")?;
        Ok(())
    }

    /// A stored entry with new bytes.
    pub fn stored(&mut self, name: &str, bytes: Vec<u8>) -> anyhow::Result<()> {
        let size = bytes.len() as u64;
        self.entry(&About {
            name,
            deflated: false,
            crc: crc32fast::hash(&bytes),
            packed: size,
            size,
        })?;
        self.bytes(bytes)
    }

    /// The signature and the list of entries. The signature covers all of the file.
    pub fn finish(mut self) -> anyhow::Result<()> {
        if !self.pending.is_empty() {
            self.contents.add_chunk(&self.pending)?;
        }
        let too_large = "too large for an APK";
        let mut end = END_MAGIC.to_vec();
        end.extend([0; 4]);
        end.extend(self.count.to_le_bytes());
        end.extend(self.count.to_le_bytes());
        let central_len = u32::try_from(self.central.len()).context(too_large)?;
        end.extend(central_len.to_le_bytes());
        end.extend(u32::try_from(self.at).context(too_large)?.to_le_bytes());
        end.extend([0, 0]);

        // The end is digested as if there were no signature before the list.
        self.contents.add(&mut &self.central[..])?;
        self.contents.add(&mut &end[..])?;
        let block = sign::signing_block(self.contents.finish()?.as_ref(), self.pair)?;
        let moved = u32::try_from(self.at + block.len() as u64).context(too_large)?;
        end[16..20].copy_from_slice(&moved.to_le_bytes());
        for part in [block, self.central, end] {
            (self.emit)(Part::Bytes(part))?;
        }
        Ok(())
    }
}

/// Reads a range 1 MB at a time.
pub fn each_piece<R: Read + Seek>(
    from: &mut R,
    range: Range<u64>,
    mut piece: impl FnMut(&[u8]) -> anyhow::Result<()>,
) -> anyhow::Result<()> {
    from.seek(SeekFrom::Start(range.start))?;
    let mut left = range.end.saturating_sub(range.start);
    let mut bytes = Vec::new();
    while left > 0 {
        bytes.clear();
        let read = from.take(left.min(CHUNK as u64)).read_to_end(&mut bytes)?;
        ensure!(read > 0, "cut short");
        piece(&bytes)?;
        left -= read as u64;
    }
    Ok(())
}

/// The extra field that moves what follows `at` to a multiple of `alignment`.
fn gap(at: u64, alignment: u16) -> Vec<u8> {
    let step = u64::from(alignment);
    if at.is_multiple_of(step) {
        return Vec::new();
    }
    // Kind, length and the alignment itself come before the filling.
    let len = (at + 6).next_multiple_of(step) - at;
    let mut extra = ALIGNMENT_FIELD.to_le_bytes().to_vec();
    extra.extend((len as u16 - 4).to_le_bytes());
    extra.extend(alignment.to_le_bytes());
    extra.resize(len as usize, 0);
    extra
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_gap_ends_on_the_step() {
        for alignment in [4u16, 16 * 1024] {
            for at in (0..70_000).step_by(7) {
                let gap = gap(at, alignment);
                assert!((at + gap.len() as u64).is_multiple_of(u64::from(alignment)));
                if !gap.is_empty() {
                    let len = usize::from(u16::from_le_bytes([gap[2], gap[3]]));
                    assert_eq!(len + 4, gap.len());
                }
            }
        }
    }
}
