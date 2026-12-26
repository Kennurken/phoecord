//! Finds the app's table of names in a `classes*.dex`.
//!
//! One method holds the table as string constants of 8000 characters, puts them into an array
//! with `filled-new-array`, joins them and splits at the line breaks. The order in that array is
//! the order of the table; the order of the constants in the code is not.

use anyhow::{Context, Result, bail, ensure};
use memchr::memmem;
use std::collections::HashMap;

/// A line of the table no other string of the app has.
const ANCHOR: &[u8] = b"\nNetworking.request\n";

const CONST_STRING: u8 = 0x1a;
const CONST_STRING_JUMBO: u8 = 0x1b;
const FILLED_NEW_ARRAY: u8 = 0x24;
const FILLED_NEW_ARRAY_RANGE: u8 = 0x25;
const RETURN_OBJECT: u8 = 0x11;

/// The joined table; `None` when this dex has no string of it.
pub fn names_table(dex: &[u8]) -> Result<Option<String>> {
    ensure!(dex.starts_with(b"dex\n"), "not a dex file");
    let mut anchors = memmem::find_iter(dex, ANCHOR);
    let Some(at) = anchors.next() else {
        return Ok(None);
    };
    ensure!(
        anchors.next().is_none(),
        "more than one string looks like the table of names"
    );
    let dex = Dex(dex);
    let anchor = dex
        .string_at(at)
        .context("the table's string has no number")?;

    let mut tables = Vec::new();
    dex.each_method(|code| {
        if loads(code, anchor) {
            tables.extend(joined_arrays(code, anchor));
        }
    })
    .context("the dex file's classes cannot be read")?;
    let [parts] = tables.as_slice() else {
        bail!(
            "{} arrays join the table of names, expected 1",
            tables.len()
        );
    };
    let mut table = String::new();
    for &part in parts {
        table.push_str(
            dex.string(part)
                .context("a part of the table of names cannot be read")?,
        );
    }
    Ok(Some(table))
}

/// The first two names of the table of view properties and events.
const FIRST_VIEW_NAMES: [&str; 2] = ["absolute", "accessibilityActions"];

/// The names of view properties and events, the number of each being its place. One method loads
/// them one by one, in their order; the longest that starts like the table is it. `None` when
/// this dex has none.
pub fn view_names(dex: &[u8]) -> Result<Option<Vec<String>>> {
    ensure!(dex.starts_with(b"dex\n"), "not a dex file");
    let dex = Dex(dex);
    let (Some(first), Some(second)) = (
        dex.number_of(FIRST_VIEW_NAMES[0]),
        dex.number_of(FIRST_VIEW_NAMES[1]),
    ) else {
        return Ok(None);
    };
    let mut longest = Vec::new();
    dex.each_method(|code| {
        if loads(code, first) && loads(code, second) {
            let strings = loaded(code);
            let start = strings.windows(2).position(|two| two == [first, second]);
            let table = start.map_or(&[][..], |at| &strings[at..]);
            if table.len() > longest.len() {
                longest = table.to_vec();
            }
        }
    })
    .context("the dex file's classes cannot be read")?;
    if longest.is_empty() {
        return Ok(None);
    }
    let names = longest.iter().map(|&at| dex.string(at).map(str::to_string));
    let names: Option<Vec<String>> = names.collect();
    names
        .context("a name of the table of views cannot be read")
        .map(Some)
}

/// The methods which the class `name` (with dots) declares, each as its name with its JNI signature
/// behind it: `invoke([B)[B`. `None` when this dex does not define the class.
pub fn methods(dex: &[u8], name: &str) -> Result<Option<Vec<String>>> {
    ensure!(dex.starts_with(b"dex\n"), "not a dex file");
    let dex = Dex(dex);
    let Some(name) = dex.number_of(&format!("L{};", name.replace('.', "/"))) else {
        return Ok(None);
    };
    dex.methods_of(name)
        .context("the dex file's classes cannot be read")
}

/// `PhoenixLaunch.a(Context)`: the one reader `docs/phase-5/ai/android-no-nitro.md` found, that
/// decides whether Discord Phoenix starts. Patches it in place to always answer `"phoenix"`,
/// without reading `discord_fat_client`'s `launch_client` at all: every other decision (the gate,
/// the restart and push paths) only ever asks this reader, never the raw preference itself.
///
/// The new body — `const-string`, then `return-object`, in the method's own first register, so
/// its declared register count never changes — is padded with `nop` up to the method's own
/// `insns_size`: nothing here changes the file's length, which would shift every offset after it.
/// `Ok(false)`: no such class, no such method, more than one answer (ambiguous; left alone), or
/// it already holds the patch (idempotent, so a loader may call this twice). The dex header's
/// checksum and SHA-1 signature are rewritten to match.
pub fn force_phoenix(dex: &mut [u8]) -> Result<bool> {
    ensure!(dex.starts_with(b"dex\n"), "not a dex file");
    const CLASS: &str = "com.discord.phoenix_launch.PhoenixLaunch";
    const DESCRIPTOR: &str = "a(Landroid/content/Context;)Ljava/lang/String;";

    let (code_off, insns_size, phoenix) = {
        let ro = Dex(&dex[..]);
        let descriptor_class = format!("L{};", CLASS.replace('.', "/"));
        let Some(class_str) = ro.number_of(&descriptor_class) else {
            return Ok(false);
        };
        let found = ro
            .methods_matching(class_str, DESCRIPTOR)
            .context("the dex file's classes cannot be read")?;
        let code_off = match found.as_slice() {
            [] => return Ok(false),
            [one] => *one,
            many => bail!(
                "{} methods match {CLASS}.{DESCRIPTOR}, expected 1",
                many.len()
            ),
        };
        let insns_size = ro
            .offset(code_off + 12)
            .context("a method's insns_size cannot be read")?;
        let Some(phoenix) = ro.number_of("phoenix") else {
            bail!("this dex has no \"phoenix\" string constant");
        };
        (code_off, insns_size, phoenix)
    };

    const REG: u8 = 0;
    let mut insns = Vec::with_capacity(6);
    if phoenix <= u32::from(u16::MAX) {
        insns.extend_from_slice(&[CONST_STRING, REG]);
        insns.extend_from_slice(&(phoenix as u16).to_le_bytes());
    } else {
        insns.extend_from_slice(&[CONST_STRING_JUMBO, REG]);
        insns.extend_from_slice(&phoenix.to_le_bytes());
    }
    insns.extend_from_slice(&[RETURN_OBJECT, REG]);
    let new_units = insns.len() / 2;
    ensure!(
        new_units <= insns_size,
        "{CLASS}.{DESCRIPTOR} is only {insns_size} code units, the patch needs {new_units}"
    );
    insns.resize(insns_size * 2, 0); // nop = 0x0000

    let at = code_off + 16;
    ensure!(
        dex.get(at..at + insns.len()).is_some(),
        "a method's instructions are outside the file"
    );
    if dex[at..at + insns.len()] == insns[..] {
        return Ok(false); // already patched
    }
    dex[at..at + insns.len()].copy_from_slice(&insns);
    rehash(dex);
    Ok(true)
}

/// Rewrites the dex header's checksum and SHA-1 signature to match the rest of the file, after a
/// byte in it changed in place without changing the file's length.
fn rehash(dex: &mut [u8]) {
    let signature = ring::digest::digest(&ring::digest::SHA1_FOR_LEGACY_USE_ONLY, &dex[32..]);
    dex[12..32].copy_from_slice(signature.as_ref());
    let checksum = adler32(&dex[12..]);
    dex[8..12].copy_from_slice(&checksum.to_le_bytes());
}

/// The checksum the dex format itself uses (the same algorithm as `zlib`'s), of everything after
/// it in the file.
fn adler32(data: &[u8]) -> u32 {
    const MOD: u32 = 65521;
    let (mut a, mut b) = (1u32, 0u32);
    for &byte in data {
        a = (a + u32::from(byte)) % MOD;
        b = (b + a) % MOD;
    }
    (b << 16) | a
}

struct Dex<'a>(&'a [u8]);

impl<'a> Dex<'a> {
    fn u32(&self, at: usize) -> Option<u32> {
        let bytes = self.0.get(at..)?.first_chunk()?;
        Some(u32::from_le_bytes(*bytes))
    }

    fn offset(&self, at: usize) -> Option<usize> {
        usize::try_from(self.u32(at)?).ok()
    }

    /// The section whose size and offset are at `header`, as items of `item` bytes.
    fn section(&self, header: usize, item: usize) -> Option<&'a [u8]> {
        let size = self.offset(header)?.checked_mul(item)?;
        self.0.get(self.offset(header + 4)?..)?.get(..size)
    }

    fn string_ids(&self) -> Option<impl Iterator<Item = usize> + 'a> {
        let (ids, _) = self.section(0x38, 4)?.as_chunks::<4>();
        Some(ids.iter().map(|id| u32::from_le_bytes(*id) as usize))
    }

    /// The number of the string whose data has the byte `at`.
    fn string_at(&self, at: usize) -> Option<u32> {
        let (index, _) = self
            .string_ids()?
            .enumerate()
            .filter(|&(_, start)| start <= at)
            .max_by_key(|&(_, start)| start)?;
        u32::try_from(index).ok()
    }

    /// Only for text without the characters dex writes differently from UTF-8, which the table
    /// has none of.
    fn string(&self, index: u32) -> Option<&'a str> {
        let start = self.string_ids()?.nth(usize::try_from(index).ok()?)?;
        let mut data = self.0.get(start..)?;
        let length = uleb(&mut data)?;
        let end = memchr::memchr(0, data)?;
        let text = std::str::from_utf8(&data[..end]).ok()?;
        (text.is_ascii() && text.len() == length as usize).then_some(text)
    }

    /// The number of the string `text`.
    fn number_of(&self, text: &str) -> Option<u32> {
        // Every text we look for is short enough for a length of one byte.
        let whole = [&[text.len() as u8], text.as_bytes(), &[0]].concat();
        let at = self.string_ids()?.position(|start| {
            let data = self.0.get(start..);
            data.is_some_and(|data| data.starts_with(&whole))
        })?;
        u32::try_from(at).ok()
    }

    fn type_name(&self, number: usize) -> Option<&'a str> {
        let (types, _) = self.section(0x40, 4)?.as_chunks::<4>();
        self.string(u32::from_le_bytes(*types.get(number)?))
    }

    /// `name(parameters)result` of a method by its number.
    fn method(&self, number: usize) -> Option<String> {
        let (methods, _) = self.section(0x58, 8)?.as_chunks::<8>();
        let [_, _, p0, p1, name @ ..] = *methods.get(number)?;
        let (protos, _) = self.section(0x48, 12)?.as_chunks::<12>();
        let proto = protos.get(usize::from(u16::from_le_bytes([p0, p1])))?;
        let word = |at: usize| Some(u32::from_le_bytes(*proto[at..].first_chunk()?) as usize);

        let mut text = format!("{}(", self.string(u32::from_le_bytes(name))?);
        let list = word(8)?;
        if list != 0 {
            let size = self.offset(list)?.checked_mul(2)?;
            let (types, _) = self.0.get(list + 4..)?.get(..size)?.as_chunks::<2>();
            for one in types {
                text += self.type_name(u16::from_le_bytes(*one).into())?;
            }
        }
        text += ")";
        text += self.type_name(word(4)?)?;
        Some(text)
    }

    /// The methods of the class whose name is the string `name`. The outer `None`: a broken file.
    fn methods_of(&self, name: u32) -> Option<Option<Vec<String>>> {
        let (types, _) = self.section(0x40, 4)?.as_chunks::<4>();
        let Some(class) = types.iter().position(|t| u32::from_le_bytes(*t) == name) else {
            return Some(None);
        };
        let (classes, _) = self.section(0x60, 32)?.as_chunks::<32>();
        let word = |def: &[u8; 32], at: usize| {
            let bytes = def[at..].first_chunk()?;
            Some(u32::from_le_bytes(*bytes) as usize)
        };
        let Some(def) = classes.iter().find(|def| word(def, 0) == Some(class)) else {
            return Some(None);
        };
        let data = word(def, 24)?;
        if data == 0 {
            return Some(Some(Vec::new()));
        }
        let mut data = self.0.get(data..)?;
        let fields = u64::from(uleb(&mut data)?) + u64::from(uleb(&mut data)?);
        let (direct, virtual_) = (uleb(&mut data)?, uleb(&mut data)?);
        for _ in 0..fields {
            uleb(&mut data)?;
            uleb(&mut data)?;
        }
        let mut found = Vec::new();
        for count in [direct, virtual_] {
            let mut number = 0usize;
            for _ in 0..count {
                number = number.checked_add(uleb(&mut data)? as usize)?;
                uleb(&mut data)?;
                uleb(&mut data)?;
                found.push(self.method(number)?);
            }
        }
        Some(Some(found))
    }

    /// Every method of the class whose descriptor has the string number `name` that is
    /// `wanted` (`name(parameters)result`), by its `code_off`: 0 (no code) is left out. The
    /// outer `None`: a broken file; an empty `Vec` (not `None`): no such class, or the class has
    /// no such method.
    fn methods_matching(&self, name: u32, wanted: &str) -> Option<Vec<usize>> {
        let (types, _) = self.section(0x40, 4)?.as_chunks::<4>();
        let Some(class) = types.iter().position(|t| u32::from_le_bytes(*t) == name) else {
            return Some(Vec::new());
        };
        let (classes, _) = self.section(0x60, 32)?.as_chunks::<32>();
        let word = |def: &[u8; 32], at: usize| {
            let bytes = def[at..].first_chunk()?;
            Some(u32::from_le_bytes(*bytes) as usize)
        };
        let Some(def) = classes.iter().find(|def| word(def, 0) == Some(class)) else {
            return Some(Vec::new());
        };
        let data = word(def, 24)?;
        if data == 0 {
            return Some(Vec::new());
        }
        let mut data = self.0.get(data..)?;
        let fields = u64::from(uleb(&mut data)?) + u64::from(uleb(&mut data)?);
        let (direct, virtual_) = (uleb(&mut data)?, uleb(&mut data)?);
        for _ in 0..fields {
            uleb(&mut data)?;
            uleb(&mut data)?;
        }
        let mut found = Vec::new();
        for count in [direct, virtual_] {
            let mut number = 0usize;
            for _ in 0..count {
                number = number.checked_add(uleb(&mut data)? as usize)?;
                uleb(&mut data)?; // access_flags, not needed to pick the method
                let code_off = uleb(&mut data)? as usize;
                if code_off != 0 && self.method(number)?.as_str() == wanted {
                    found.push(code_off);
                }
            }
        }
        Some(found)
    }

    /// Gives `f` the instructions of every method that has some.
    fn each_method(&self, mut f: impl FnMut(&'a [u8])) -> Option<()> {
        let (classes, _) = self.section(0x60, 32)?.as_chunks::<32>();
        for class in classes {
            let data = u32::from_le_bytes(*class[24..].first_chunk()?) as usize;
            if data == 0 {
                continue;
            }
            let mut data = self.0.get(data..)?;
            let fields = u64::from(uleb(&mut data)?) + u64::from(uleb(&mut data)?);
            let methods = u64::from(uleb(&mut data)?) + u64::from(uleb(&mut data)?);
            for _ in 0..fields {
                uleb(&mut data)?;
                uleb(&mut data)?;
            }
            for _ in 0..methods {
                uleb(&mut data)?;
                uleb(&mut data)?;
                let code = uleb(&mut data)? as usize;
                if code != 0 {
                    let size = self.offset(code + 12)?.checked_mul(2)?;
                    f(self.0.get(code + 16..)?.get(..size)?);
                }
            }
        }
        Some(())
    }
}

fn uleb(data: &mut &[u8]) -> Option<u32> {
    let mut value = 0;
    for shift in (0..35).step_by(7) {
        let (&byte, rest) = data.split_first()?;
        *data = rest;
        value |= u32::from(byte & 0x7f) << shift;
        if byte & 0x80 == 0 {
            return Some(value);
        }
    }
    None
}

/// Whether the code may load the string: a quick look before the instructions are read one by one.
fn loads(code: &[u8], string: u32) -> bool {
    let bytes = string.to_le_bytes();
    let short = string <= u32::from(u16::MAX);
    code.as_chunks::<2>().0.windows(2).any(|units| {
        units[1] == bytes[..2]
            && (short && units[0][0] == CONST_STRING || units[0][0] == CONST_STRING_JUMBO)
    })
}

/// The strings this code loads, in the order of its instructions.
fn loaded(code: &[u8]) -> Vec<u32> {
    let (units, _) = code.as_chunks::<2>();
    let unit = |at: usize| units.get(at).map(|u| u32::from(u16::from_le_bytes(*u)));
    let mut found = Vec::new();
    let mut at = 0;
    while let Some(&[op, a]) = units.get(at) {
        let Some(width) = width(op, a) else { break };
        match op {
            CONST_STRING => found.extend(unit(at + 1)),
            CONST_STRING_JUMBO => {
                let both = unit(at + 1).zip(unit(at + 2));
                found.extend(both.map(|(low, high)| low | high << 16));
            }
            _ => {}
        }
        at += width;
    }
    found
}

/// The strings of every array this code fills with nothing but string constants, `anchor` among
/// them.
fn joined_arrays(code: &[u8], anchor: u32) -> Vec<Vec<u32>> {
    let (units, _) = code.as_chunks::<2>();
    let unit = |at: usize| units.get(at).map(|u| u16::from_le_bytes(*u));
    let mut held: HashMap<u16, u32> = HashMap::new();
    let mut found = Vec::new();
    let mut at = 0;
    while let Some(&[op, a]) = units.get(at) {
        let Some(width) = width(op, a) else { break };
        let (Some(b), Some(c)) = (
            unit(at + 1).or((width < 2).then_some(0)),
            unit(at + 2).or((width < 3).then_some(0)),
        ) else {
            break;
        };
        at += width;
        let registers: Vec<u16> = match op {
            CONST_STRING => {
                held.insert(a.into(), b.into());
                continue;
            }
            CONST_STRING_JUMBO => {
                held.insert(a.into(), u32::from(b) | u32::from(c) << 16);
                continue;
            }
            FILLED_NEW_ARRAY => [c & 15, c >> 4 & 15, c >> 8 & 15, c >> 12, u16::from(a & 15)]
                .into_iter()
                .take(usize::from(a >> 4))
                .collect(),
            FILLED_NEW_ARRAY_RANGE => (0..u16::from(a)).map(|i| c.wrapping_add(i)).collect(),
            // Calls write no register.
            0x6e..=0x72 | 0x74..=0x78 | 0xfa..=0xfd => continue,
            // The rest may have written where its first operand points, a pair of registers at
            // most. Forgetting too much only makes the table "not found".
            _ => {
                let wide = if matches!(op, 0x03 | 0x06 | 0x09) {
                    b
                } else {
                    a.into()
                };
                for first in [wide, u16::from(a), u16::from(a & 15)] {
                    held.remove(&first);
                    held.remove(&first.wrapping_add(1));
                }
                continue;
            }
        };
        let strings: Option<Vec<u32>> = registers.iter().map(|r| held.get(r).copied()).collect();
        found.extend(strings.filter(|s| s.contains(&anchor)));
    }
    found
}

/// An instruction's length in 16-bit units, by the dex format's table of opcodes; `None` for an
/// unused one and for the data behind a method's code.
fn width(op: u8, a: u8) -> Option<usize> {
    Some(match op {
        0x00 if a != 0 => return None,
        0x00 | 0x01 | 0x04 | 0x07 | 0x0a..=0x12 | 0x1d | 0x1e | 0x21 | 0x27 | 0x28 => 1,
        0x7b..=0x8f | 0xb0..=0xcf => 1,
        0x02 | 0x05 | 0x08 | 0x13 | 0x15 | 0x16 | 0x19 | 0x1a | 0x1c | 0x1f | 0x20 => 2,
        0x22 | 0x23 | 0x29 | 0x2d..=0x3d | 0x44..=0x6d => 2,
        0x90..=0xaf | 0xd0..=0xe2 | 0xfe | 0xff => 2,
        0x03 | 0x06 | 0x09 | 0x14 | 0x17 | 0x1b | 0x24..=0x26 | 0x2a..=0x2c => 3,
        0x6e..=0x72 | 0x74..=0x78 | 0xfc | 0xfd => 3,
        0xfa | 0xfb => 4,
        0x18 => 5,
        0x3e..=0x43 | 0x73 | 0x79 | 0x7a | 0xe3..=0xf9 => return None,
    })
}

#[cfg(test)]
pub mod tests {
    use super::*;

    pub fn build(strings: &[&str], codes: &[&[u16]]) -> Vec<u8> {
        crate::fixtures::dex(strings, codes, &[])
    }

    fn uleb(out: &mut Vec<u8>, mut v: usize) {
        loop {
            let byte = (v & 0x7f) as u8;
            v >>= 7;
            if v == 0 {
                out.push(byte);
                break;
            }
            out.push(byte | 0x80);
        }
    }

    fn intern(strings: &mut Vec<String>, s: &str) -> u32 {
        strings
            .iter()
            .position(|x| x == s)
            .unwrap_or_else(|| {
                strings.push(s.to_string());
                strings.len() - 1
            })
            .try_into()
            .unwrap()
    }

    fn put32(out: &mut [u8], at: usize, v: u32) {
        out[at..at + 4].copy_from_slice(&v.to_le_bytes());
    }

    /// A minimal, hand-built dex with one real class and one real method whose own
    /// `class_data_item` entry carries its `code_item`: unlike `crate::fixtures::dex`, whose code
    /// sits on a class of its own for `each_method`'s structural scans, `force_phoenix` needs the
    /// offset on the real method's own entry. One extra string, `"phoenix"`, is in the pool but
    /// loaded by nothing, as `android-no-nitro.md` found it already is elsewhere in a real build.
    fn phoenix_launch_dex(code: &[u16]) -> Vec<u8> {
        let mut strings = Vec::new();
        let s_class = intern(&mut strings, "Lcom/discord/phoenix_launch/PhoenixLaunch;");
        let s_param = intern(&mut strings, "Landroid/content/Context;");
        let s_ret = intern(&mut strings, "Ljava/lang/String;");
        let s_name = intern(&mut strings, "a");
        intern(&mut strings, "phoenix");
        let (type_class, type_param, type_ret) = (0u32, 1u32, 2u32);

        let mut out = vec![0u8; 0x70];
        out[..8].copy_from_slice(b"dex\n039\0");

        let mut string_offsets = Vec::new();
        for s in &strings {
            string_offsets.push(out.len());
            uleb(&mut out, s.len());
            out.extend_from_slice(s.as_bytes());
            out.push(0);
        }

        while !out.len().is_multiple_of(4) {
            out.push(0);
        }
        let type_list_off = out.len();
        out.extend_from_slice(&1u32.to_le_bytes());
        out.extend_from_slice(&(type_param as u16).to_le_bytes());
        out.extend_from_slice(&[0, 0]); // pad the type_list to a 4-byte multiple

        while !out.len().is_multiple_of(4) {
            out.push(0);
        }
        let code_off = out.len();
        out.extend_from_slice(&2u16.to_le_bytes()); // registers_size
        out.extend_from_slice(&1u16.to_le_bytes()); // ins_size
        out.extend_from_slice(&0u16.to_le_bytes()); // outs_size
        out.extend_from_slice(&0u16.to_le_bytes()); // tries_size
        out.extend_from_slice(&0u32.to_le_bytes()); // debug_info_off
        out.extend_from_slice(&(code.len() as u32).to_le_bytes()); // insns_size
        for unit in code {
            out.extend_from_slice(&unit.to_le_bytes());
        }

        let class_data_off = out.len();
        uleb(&mut out, 0); // static_fields_size
        uleb(&mut out, 0); // instance_fields_size
        uleb(&mut out, 1); // direct_methods_size
        uleb(&mut out, 0); // virtual_methods_size
        uleb(&mut out, 0); // method_idx_diff: our only method, index 0
        uleb(&mut out, 0x9); // access_flags, not read by force_phoenix
        uleb(&mut out, code_off); // code_off

        while !out.len().is_multiple_of(4) {
            out.push(0);
        }
        let string_ids_off = out.len();
        for off in &string_offsets {
            out.extend_from_slice(&(*off as u32).to_le_bytes());
        }

        let type_ids_off = out.len();
        for t in [s_class, s_param, s_ret] {
            out.extend_from_slice(&t.to_le_bytes());
        }

        let proto_ids_off = out.len();
        out.extend_from_slice(&0u32.to_le_bytes()); // shorty_idx, not read
        out.extend_from_slice(&type_ret.to_le_bytes());
        out.extend_from_slice(&(type_list_off as u32).to_le_bytes());

        let method_ids_off = out.len();
        out.extend_from_slice(&(type_class as u16).to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes()); // proto_idx: our only proto
        out.extend_from_slice(&s_name.to_le_bytes());

        let class_defs_off = out.len();
        out.extend_from_slice(&type_class.to_le_bytes());
        out.extend_from_slice(&0u32.to_le_bytes()); // access_flags
        out.extend_from_slice(&0xffff_ffffu32.to_le_bytes()); // superclass_idx: NO_INDEX
        out.extend_from_slice(&0u32.to_le_bytes()); // interfaces_off
        out.extend_from_slice(&0xffff_ffffu32.to_le_bytes()); // source_file_idx: NO_INDEX
        out.extend_from_slice(&0u32.to_le_bytes()); // annotations_off
        out.extend_from_slice(&(class_data_off as u32).to_le_bytes());
        out.extend_from_slice(&0u32.to_le_bytes()); // static_values_off

        put32(&mut out, 0x38, strings.len() as u32);
        put32(&mut out, 0x3c, string_ids_off as u32);
        put32(&mut out, 0x40, 3);
        put32(&mut out, 0x44, type_ids_off as u32);
        put32(&mut out, 0x48, 1);
        put32(&mut out, 0x4c, proto_ids_off as u32);
        put32(&mut out, 0x58, 1);
        put32(&mut out, 0x5c, method_ids_off as u32);
        put32(&mut out, 0x60, 1);
        put32(&mut out, 0x64, class_defs_off as u32);
        out
    }

    /// The fixture itself reads back through the existing, trusted [`methods`], independent of
    /// anything [`force_phoenix`] does.
    #[test]
    fn the_fixture_reads_back_as_the_one_method() {
        let dex = phoenix_launch_dex(&[0; 8]);
        assert_eq!(
            methods(&dex, "com.discord.phoenix_launch.PhoenixLaunch").unwrap(),
            Some(vec![
                "a(Landroid/content/Context;)Ljava/lang/String;".to_string()
            ])
        );
    }

    #[test]
    fn it_finds_and_patches_the_reader() {
        let mut dex = phoenix_launch_dex(&[0; 8]); // 8 code units of filler (nop)
        assert!(force_phoenix(&mut dex).unwrap());

        // const-string v0, "phoenix" (4 bytes) + return-object v0 (2 bytes) + 5 nop units.
        let insns = &dex[phoenix_choice_code_off(&dex) + 16..][..16];
        assert_eq!(insns[0], CONST_STRING);
        assert_eq!(insns[1], 0); // register 0
        assert_eq!(insns[4], RETURN_OBJECT);
        assert_eq!(insns[5], 0);
        assert_eq!(&insns[6..], &[0u8; 10]); // nop padding to 8 code units

        // A patched method still reads back through the unrelated, trusted name-table/view
        // readers without them seeing anything wrong: only the one method's bytes moved.
        assert_eq!(
            methods(&dex, "com.discord.phoenix_launch.PhoenixLaunch").unwrap(),
            Some(vec![
                "a(Landroid/content/Context;)Ljava/lang/String;".to_string()
            ])
        );

        // The header's checksum and signature were rewritten to match.
        let signature = ring::digest::digest(&ring::digest::SHA1_FOR_LEGACY_USE_ONLY, &dex[32..]);
        assert_eq!(&dex[12..32], signature.as_ref());
        assert_eq!(
            u32::from_le_bytes(dex[8..12].try_into().unwrap()),
            adler32(&dex[12..])
        );
    }

    #[test]
    fn it_is_idempotent() {
        let mut dex = phoenix_launch_dex(&[0; 8]);
        assert!(force_phoenix(&mut dex).unwrap());
        let patched = dex.clone();
        assert!(!force_phoenix(&mut dex).unwrap());
        assert_eq!(
            dex, patched,
            "a second run changes nothing, header included"
        );
    }

    #[test]
    fn a_method_too_small_for_the_patch_is_refused() {
        // Only 2 code units: const-string alone (2 units) fits, but not + return-object too.
        let mut dex = phoenix_launch_dex(&[0; 2]);
        assert!(force_phoenix(&mut dex).is_err());
    }

    #[test]
    fn no_such_class_is_not_an_error() {
        let dex = build(&[], &[]);
        let mut dex = dex;
        assert!(!force_phoenix(&mut dex).unwrap());
    }

    /// Only for [`it_finds_and_patches_the_reader`]'s own check of the written bytes: the one
    /// method's `code_off`, read the same way [`force_phoenix`] itself finds it.
    fn phoenix_choice_code_off(dex: &[u8]) -> usize {
        let ro = Dex(dex);
        let class_str = ro
            .number_of("Lcom/discord/phoenix_launch/PhoenixLaunch;")
            .unwrap();
        ro.methods_matching(class_str, "a(Landroid/content/Context;)Ljava/lang/String;")
            .unwrap()[0]
    }

    /// The parts in the pool in another order than the array's, as in the app.
    pub const STRINGS: [&str; 4] = [
        "other",
        "id\nurl",
        "-\nA\nNetworking.request\n",
        "\n@http\n",
    ];
    /// `const-string` v1, v2, v3, then `filled-new-array {v2, v3, v1}`.
    pub const CODE: [u16; 13] = [
        0x0022, 0, 0x011a, 1, 0x021a, 2, 0x031a, 3, 0x3024, 0, 0x0132, 0x000c, 0x000e,
    ];

    #[test]
    fn the_table_is_joined_in_the_order_of_the_array() {
        let table = names_table(&build(&STRINGS, &[&[0x000e], &CODE])).unwrap();
        assert_eq!(
            table.as_deref(),
            Some("-\nA\nNetworking.request\n\n@http\nid\nurl")
        );
    }

    #[test]
    fn a_range_of_registers_and_long_string_numbers_work_too() {
        let code = [0x051b, 2, 0, 0x061a, 3, 0x071b, 1, 0, 0x0325, 0, 5, 0x000e];
        let table = names_table(&build(&STRINGS, &[&code])).unwrap();
        assert_eq!(
            table.as_deref(),
            Some("-\nA\nNetworking.request\n\n@http\nid\nurl")
        );
    }

    #[test]
    fn the_names_of_views_come_in_the_order_they_are_loaded() {
        let strings = ["absolute", "accessibilityActions", "align", "é", "width"];
        // `new-array`, then `const-string`, `const/4` and `aput-object` for each name.
        let table = |names: &[u16]| {
            let mut code = vec![0x0123, 7];
            for name in names {
                code.extend([0x021a, *name, 0x0312, 0x024d, 0x0301]);
            }
            code.push(0x000e);
            code
        };
        let names = |codes: &[&[u16]]| view_names(&build(&strings, codes));
        // A shorter method that names the same two, and one that has them the other way round.
        let (short, long) = (table(&[0, 1]), table(&[2, 0, 1, 4, 2]));
        let found = names(&[&short, &long, &table(&[1, 0, 4, 2, 4, 2])]).unwrap();
        assert_eq!(
            found.unwrap(),
            ["absolute", "accessibilityActions", "width", "align"]
        );
        assert_eq!(names(&[&table(&[0, 2, 1])]).unwrap(), None);
        assert!(names(&[&table(&[0, 1, 3])]).is_err(), "not ASCII");
        assert_eq!(view_names(&build(&["other"], &[&short])).unwrap(), None);
        assert!(view_names(b"PK").is_err());
    }

    #[test]
    fn a_class_tells_its_methods() {
        let classes: [crate::fixtures::Class<'_>; 3] = [
            ("a.Other", &[("invoke", "()V")]),
            (
                "a.b.Host",
                &[
                    ("invoke", "([B)[B"),
                    ("apply", "([BI)V"),
                    ("ask", "(JLjava/lang/String;[[I)Ljava/util/List;"),
                ],
            ),
            ("a.Empty", &[]),
        ];
        let dex = crate::fixtures::dex(&STRINGS, &[&CODE], &classes);
        assert!(names_table(&dex).unwrap().is_some());
        let of = |name| methods(&dex, name).unwrap();
        assert_eq!(
            of("a.b.Host").unwrap(),
            [
                "invoke([B)[B",
                "apply([BI)V",
                "ask(JLjava/lang/String;[[I)Ljava/util/List;"
            ]
        );
        assert_eq!(of("a.Other").unwrap(), ["invoke()V"]);
        assert_eq!(of("a.Empty").unwrap(), [""; 0]);
        assert_eq!(of("a.b"), None);
        // A type that is only named here, and defined elsewhere.
        assert_eq!(of("java.lang.String"), None);

        for at in 0..dex.len() {
            let _ = methods(&dex[..at], "a.b.Host");
            for value in [0, 0x7f, 0xff] {
                let mut broken = dex.clone();
                broken[at] = value;
                let _ = methods(&broken, "a.b.Host");
            }
        }
    }

    #[test]
    fn a_dex_without_the_table_has_none() {
        assert_eq!(names_table(&build(&["other"], &[&CODE])).unwrap(), None);
        assert!(names_table(b"PK\x03\x04").is_err());
        assert!(names_table(b"").is_err());
    }

    #[test]
    fn what_is_not_exactly_one_table_is_refused() {
        let error = |strings: &[&str], codes: &[&[u16]]| {
            names_table(&build(strings, codes)).unwrap_err().to_string()
        };
        assert!(error(&STRINGS, &[&CODE, &CODE]).starts_with("2 arrays"));
        assert!(error(&STRINGS, &[&[0x000e]]).starts_with("0 arrays"));
        // v3 is overwritten (`const/4 v3, 0`) before the array takes it.
        let mut overwritten = CODE.to_vec();
        overwritten.insert(8, 0x0312);
        assert!(error(&STRINGS, &[&overwritten]).starts_with("0 arrays"));
        let mut twice = STRINGS;
        twice[0] = twice[2];
        assert!(error(&twice, &[&CODE]).contains("more than one string"));
    }

    #[test]
    fn a_broken_file_is_an_error_not_a_panic() {
        let whole = build(&STRINGS, &[&CODE]);
        for cut in 0..whole.len() {
            let _ = names_table(&whole[..cut]);
        }
        for at in 0..whole.len() {
            for value in [0, 0x7f, 0xff] {
                let mut broken = whole.clone();
                broken[at] = value;
                let _ = names_table(&broken);
            }
        }
    }
}
