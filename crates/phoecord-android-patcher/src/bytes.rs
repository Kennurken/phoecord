//! Numbers and parts of a file with every place checked.
//!
//! Third-party code (EUPL-1.2): see LICENSES/.

use std::ops::Range;

use anyhow::{Context, ensure};

#[derive(Clone, Copy)]
pub struct Bytes<'a>(pub &'a [u8]);

impl<'a> Bytes<'a> {
    pub fn slice(self, range: Range<usize>) -> anyhow::Result<&'a [u8]> {
        self.0.get(range).context("cut short")
    }

    fn array<const N: usize>(self, at: usize) -> anyhow::Result<[u8; N]> {
        let end = at.checked_add(N).context("cut short")?;
        Ok(self.slice(at..end)?.try_into()?)
    }

    pub fn u8(self, at: usize) -> anyhow::Result<u8> {
        self.0.get(at).copied().context("cut short")
    }

    pub fn u16(self, at: usize) -> anyhow::Result<u16> {
        self.array(at).map(u16::from_le_bytes)
    }

    pub fn u32(self, at: usize) -> anyhow::Result<u32> {
        self.array(at).map(u32::from_le_bytes)
    }

    /// A number that says where something is, or how much of it there is. All of these files are
    /// smaller than 1 GB, so that sums of a few such numbers stay below 4 GB on wasm too.
    pub fn place(self, at: usize) -> anyhow::Result<usize> {
        let place = self.u32(at)? as usize;
        ensure!(place < 1 << 30, "cut short");
        Ok(place)
    }

    /// The chunks one after another from `at` to the end, each with its kind. All of Android's
    /// binary formats are made of them: kind, length of the header, length of all of it.
    pub fn chunks(self, mut at: usize) -> anyhow::Result<Vec<(u16, &'a [u8])>> {
        let mut chunks = Vec::new();
        while at < self.0.len() {
            let size = self.place(at + 4)?;
            ensure!(size >= 8, "a part with a wrong size");
            chunks.push((self.u16(at)?, self.slice(at..at + size)?));
            at += size;
        }
        Ok(chunks)
    }
}

pub fn put(out: &mut [u8], at: usize, value: u32) -> anyhow::Result<()> {
    out.get_mut(at..at + 4)
        .context("cut short")?
        .copy_from_slice(&value.to_le_bytes());
    Ok(())
}

pub fn len32(len: usize) -> anyhow::Result<u32> {
    u32::try_from(len).context("too long")
}
