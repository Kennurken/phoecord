//! The table of strings in Android's binary files, kept as its encoded entries, so that some can be
//! added without writing the others anew.
//!
//! Third-party code (EUPL-1.2): see LICENSES/.

use std::borrow::Cow;

use anyhow::{Context, ensure};

use crate::bytes::{Bytes, len32};

pub const STRINGS: u16 = 0x0001;
const HEADER: usize = 28;
const SORTED: u32 = 1;
const UTF8: u32 = 1 << 8;

pub struct Pool<'a> {
    flags: u32,
    entries: Vec<Cow<'a, [u8]>>,
    styles: u32,
    style_offsets: &'a [u8],
    style_data: &'a [u8],
}

impl<'a> Pool<'a> {
    pub fn parse(chunk: &'a [u8]) -> anyhow::Result<Self> {
        let bytes = Bytes(chunk);
        let (count, styles) = (bytes.place(8)?, bytes.place(12)?);
        let flags = bytes.u32(16)?;
        let start = bytes.place(20)?;
        // A place for every string has to fit, so a wrong count takes no memory.
        ensure!(
            count <= chunk.len() / 4 && styles <= chunk.len() / 4,
            "a wrong number of strings"
        );
        let mut entries = Vec::with_capacity(count);
        for index in 0..count {
            let at = start + bytes.place(HEADER + 4 * index)?;
            let rest = chunk.get(at..).context("cut short")?;
            let (skip, length) = head(rest, flags & UTF8 != 0)?;
            let end = if flags & UTF8 != 0 { 1 } else { 2 };
            entries.push(Cow::Borrowed(Bytes(rest).slice(0..skip + length + end)?));
        }
        let offsets = HEADER + 4 * count;
        Ok(Self {
            flags,
            entries,
            styles: len32(styles)?,
            style_offsets: bytes.slice(offsets..offsets + 4 * styles)?,
            style_data: if styles == 0 {
                &[]
            } else {
                chunk.get(bytes.place(24)?..).context("cut short")?
            },
        })
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn string(&self, index: usize) -> anyhow::Result<String> {
        let entry = self
            .entries
            .get(index)
            .context("a text that is not there")?;
        let utf8 = self.flags & UTF8 != 0;
        let (skip, length) = head(entry, utf8)?;
        let text = Bytes(entry).slice(skip..skip + length)?;
        if utf8 {
            return Ok(String::from_utf8_lossy(text).into_owned());
        }
        let units: Vec<u16> = text
            .as_chunks()
            .0
            .iter()
            .map(|unit| u16::from_le_bytes(*unit))
            .collect();
        Ok(String::from_utf16_lossy(&units))
    }

    /// Adds a string and tells its number.
    pub fn push(&mut self, text: &str) -> anyhow::Result<u32> {
        let entry = encode(text, self.flags & UTF8 != 0)?;
        self.entries.push(entry.into());
        len32(self.entries.len() - 1)
    }

    /// Adds a string of another table as it is.
    pub fn push_from(&mut self, other: &Pool<'a>, index: usize) -> anyhow::Result<()> {
        ensure!(
            (self.flags ^ other.flags) & UTF8 == 0,
            "its texts are written in another way than base's"
        );
        let entry = other
            .entries
            .get(index)
            .context("a text that is not there")?;
        self.entries.push(entry.clone());
        Ok(())
    }

    pub fn build(&self) -> anyhow::Result<Vec<u8>> {
        let texts: usize = self.entries.iter().map(|entry| entry.len()).sum();
        let texts = texts.next_multiple_of(4);
        let start = HEADER + 4 * self.entries.len() + self.style_offsets.len();
        let style_start = if self.styles == 0 { 0 } else { start + texts };
        let size = start + texts + self.style_data.len();
        let mut out = Vec::with_capacity(size);
        out.extend(STRINGS.to_le_bytes());
        out.extend((HEADER as u16).to_le_bytes());
        for word in [
            len32(size)?,
            len32(self.entries.len())?,
            self.styles,
            self.flags & !SORTED,
            len32(start)?,
            len32(style_start)?,
        ] {
            out.extend(word.to_le_bytes());
        }
        let mut offset = 0;
        for entry in &self.entries {
            out.extend(len32(offset)?.to_le_bytes());
            offset += entry.len();
        }
        out.extend(self.style_offsets);
        for entry in &self.entries {
            out.extend(&entry[..]);
        }
        out.resize(start + texts, 0);
        out.extend(self.style_data);
        Ok(out)
    }
}

/// Where an entry's text starts and how many bytes it has.
fn head(entry: &[u8], utf8: bool) -> anyhow::Result<(usize, usize)> {
    let bytes = Bytes(entry);
    if utf8 {
        // First its length in characters, then in bytes.
        let mut at = if bytes.u8(0)? & 0x80 == 0 { 1 } else { 2 };
        let mut length = usize::from(bytes.u8(at)?);
        at += 1;
        if length & 0x80 != 0 {
            length = (length & 0x7F) << 8 | usize::from(bytes.u8(at)?);
            at += 1;
        }
        return Ok((at, length));
    }
    let first = usize::from(bytes.u16(0)?);
    if first & 0x8000 == 0 {
        return Ok((2, 2 * first));
    }
    let units = (first & 0x7FFF) << 16 | usize::from(bytes.u16(2)?);
    ensure!(units < 1 << 29, "cut short");
    Ok((4, 2 * units))
}

fn encode(text: &str, utf8: bool) -> anyhow::Result<Vec<u8>> {
    let units = text.encode_utf16().count();
    // Nothing that is added is long: names of packages and permissions.
    ensure!(units < 0x8000, "a text that is too long");
    if utf8 {
        let length = |length: usize| match length {
            0..0x80 => vec![length as u8],
            _ => vec![0x80 | (length >> 8) as u8, length as u8],
        };
        ensure!(text.len() < 0x8000, "a text that is too long");
        return Ok([
            &length(units)[..],
            &length(text.len()),
            text.as_bytes(),
            &[0],
        ]
        .concat());
    }
    Ok([units as u16]
        .into_iter()
        .chain(text.encode_utf16())
        .chain([0])
        .flat_map(u16::to_le_bytes)
        .collect())
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// A table with these strings.
    pub(crate) fn pool(texts: &[&str], utf8: bool) -> Vec<u8> {
        let mut pool = Pool {
            flags: if utf8 { UTF8 } else { 0 } | SORTED,
            entries: Vec::new(),
            styles: 0,
            style_offsets: &[],
            style_data: &[],
        };
        for text in texts {
            pool.push(text).unwrap();
        }
        pool.build().unwrap()
    }

    #[test]
    fn strings_can_be_added_in_both_encodings() {
        let long = "ж".repeat(200);
        for utf8 in [false, true] {
            let old = pool(&["one", "", &long], utf8);
            let mut parsed = Pool::parse(&old).unwrap();
            assert_eq!(parsed.push("new").unwrap(), 3);
            let new = parsed.build().unwrap();
            let read = Pool::parse(&new).unwrap();
            let texts: Vec<_> = (0..read.len()).map(|i| read.string(i).unwrap()).collect();
            assert_eq!(texts, ["one", "", &long, "new"]);
            assert_eq!(new.len() % 4, 0);
        }
        let (one, two) = (pool(&["x"], false), pool(&["y"], true));
        let mut one = Pool::parse(&one).unwrap();
        assert!(one.push_from(&Pool::parse(&two).unwrap(), 0).is_err());
    }

    #[test]
    fn a_damaged_table_does_not_panic() {
        for utf8 in [false, true] {
            let whole = pool(&["one", "two"], utf8);
            for at in 0..whole.len() {
                let _ = Pool::parse(&whole[..at]);
                for bad in [0, 1, 0x7F, 0x80, 0xFF] {
                    let mut bytes = whole.clone();
                    bytes[at] = bad;
                    if let Ok(pool) = Pool::parse(&bytes) {
                        for index in 0..pool.len() {
                            let _ = pool.string(index);
                        }
                    }
                }
            }
        }
    }
}
