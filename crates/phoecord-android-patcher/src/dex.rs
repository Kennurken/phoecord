//! `classes*.dex`'s reader of `launch_client` in `PhoenixLaunch` patched in place (5.1.5), to
//! default to `"phoenix"` instead of `"legacy"`: `docs/phase-5/ai/android-no-nitro.md` has the
//! reasoning and what was checked live.
//!
//! The one copy `files.rs` (CLI, desktop installer) and `one.rs` (a browser's in-memory merge)
//! both call: nothing here depends on anything beyond `ring`, already a dependency for signing,
//! so this builds for a browser too.

use anyhow::{Result, ensure};

const CONST_STRING: u8 = 0x1a;
const CONST_STRING_JUMBO: u8 = 0x1b;
const SGET_OBJECT: u8 = 0x62;
const SPUT_OBJECT: u8 = 0x69;

/// What [`Dex::phoenix_choice`] found of the one reader `android-no-nitro.md` found, that decides
/// whether Discord Phoenix starts: the method of `PhoenixLaunch` that takes a `Context`, gives a
/// `String` and loads the preference's name, `"launch_client"`. Its own name is the obfuscator's
/// and changes (`a` on 359024, `b` on 361205), so it is not looked at.
///
/// The reader's own logic stays: it reads `discord_fat_client`'s `launch_client`, looks the text
/// up among an enum's constants, and on anything it does not recognise (most often: the
/// preference was never written) falls back to one static field of that enum, loaded by one
/// `sget-object`. [`Patched`](Self::Needs) is that one instruction's field, changed from the enum
/// constant holding `"legacy"` to the one holding `"phoenix"` — so an explicit choice, `"legacy"`
/// written by Phoenix's own "Switch Back" or by the old client, is read back and honoured exactly
/// as before; only the un-chosen default changes.
enum PhoenixReader {
    /// Already changed: the field this run would write is already there.
    Patched,
    /// The byte offset of the field index to change, and the field it is changed to.
    Needs { at: usize, phoenix_field: u16 },
}

/// Patches `PhoenixLaunch`'s reader of `launch_client` in place, so a signed-in account with no
/// explicit choice of its own starts Phoenix instead of React Native.
///
/// `Ok(false)`, never an error, for anything that only means this particular build does not fit
/// the patch: no such class, no such reader (or more than one: ambiguous, left alone), no one
/// `sget-object` of an enum's own static field in it, that enum does not have exactly two such
/// fields, or its `<clinit>` does not set them in an order this patch can read. A caller must go
/// on with the APK's own copy of the dex either way: a Discord update that does not fit must
/// never be the reason PhoeCord cannot install at all.
///
/// Two bytes of one instruction change, nothing else: the method's length, its register count,
/// its `try` blocks and the rest of its logic are untouched, so unlike an earlier version of this
/// patch (which overwrote the whole method) a `try` block in it is no obstacle.
///
/// `Ok(true)` without changing a byte: this dex already holds the patch. The dex header's
/// checksum and SHA-1 signature are rewritten to match, only when a byte in fact changed.
pub(crate) fn force_phoenix(dex: &mut [u8]) -> Result<bool> {
    ensure!(dex.starts_with(b"dex\n"), "not a dex file");
    const CLASS: &str = "com.discord.phoenix_launch.PhoenixLaunch";
    let descriptor_class = format!("L{};", CLASS.replace('.', "/"));
    match Dex(&dex[..]).phoenix_choice(&descriptor_class) {
        None => Ok(false), // not on this build
        Some(PhoenixReader::Patched) => Ok(true),
        Some(PhoenixReader::Needs { at, phoenix_field }) => {
            let Some(slot) = dex.get_mut(at..at + 2) else {
                return Ok(false); // the field offset this run found points outside the file
            };
            slot.copy_from_slice(&phoenix_field.to_le_bytes());
            rehash(dex);
            Ok(true)
        }
    }
}

/// Whether a method's instructions load the string number `string`.
fn loads(insns: &[u8], string: u32) -> bool {
    let (units, _) = insns.as_chunks::<2>();
    let unit = |at: usize| {
        units
            .get(at)
            .map(|unit| u32::from(u16::from_le_bytes(*unit)))
    };
    units.iter().enumerate().any(|(at, &[opcode, _])| {
        let number = match opcode {
            CONST_STRING => unit(at + 1),
            CONST_STRING_JUMBO => unit(at + 1)
                .zip(unit(at + 2))
                .map(|(low, high)| high << 16 | low),
            _ => None,
        };
        number == Some(string)
    })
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

/// A read of a dex file by its own structure, only as much of it as [`force_phoenix`] needs: no
/// table of names, no view of every method's instructions.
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

    /// Only for text without the characters dex writes differently from UTF-8, which every text
    /// `force_phoenix` looks for has none of.
    fn string(&self, index: u32) -> Option<&'a str> {
        let start = self.string_ids()?.nth(usize::try_from(index).ok()?)?;
        let mut data = self.0.get(start..)?;
        let length = uleb(&mut data)?;
        let end = memchr(0, data)?;
        let text = std::str::from_utf8(&data[..end]).ok()?;
        (text.is_ascii() && text.len() == length as usize).then_some(text)
    }

    /// The number of the string `text`.
    fn number_of(&self, text: &str) -> Option<u32> {
        // Every text force_phoenix looks for is short enough for a length of one byte.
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

    /// The type number of the type whose descriptor has the string number `name`.
    fn class_type_of(&self, name: u32) -> Option<usize> {
        let (types, _) = self.section(0x40, 4)?.as_chunks::<4>();
        types.iter().position(|t| u32::from_le_bytes(*t) == name)
    }

    /// `(parameters)result` of a method by its number.
    fn prototype(&self, number: usize) -> Option<String> {
        let (methods, _) = self.section(0x58, 8)?.as_chunks::<8>();
        let [_, _, p0, p1, ..] = *methods.get(number)?;
        let (protos, _) = self.section(0x48, 12)?.as_chunks::<12>();
        let proto = protos.get(usize::from(u16::from_le_bytes([p0, p1])))?;
        let word = |at: usize| Some(u32::from_le_bytes(*proto[at..].first_chunk()?) as usize);

        let mut text = "(".to_owned();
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

    /// The name's string number of a method by its number.
    fn method_name(&self, number: usize) -> Option<u32> {
        let (methods, _) = self.section(0x58, 8)?.as_chunks::<8>();
        let m = methods.get(number)?;
        Some(u32::from_le_bytes(*m[4..].first_chunk()?))
    }

    /// `(class_idx, type_idx)` of a field by its number.
    fn field(&self, number: usize) -> Option<(u16, u16)> {
        let (fields, _) = self.section(0x50, 8)?.as_chunks::<8>();
        let f = fields.get(number)?;
        Some((
            u16::from_le_bytes(*f[0..].first_chunk()?),
            u16::from_le_bytes(*f[2..].first_chunk()?),
        ))
    }

    /// How many fields the whole dex declares, to search every one of them by number.
    fn field_count(&self) -> usize {
        self.u32(0x50).map_or(0, |n| n as usize)
    }

    /// The class's own `class_data_item`, for `class_type`'s own type number: 0 (not `None`) if
    /// the class has none at all.
    fn class_data(&self, class_type: usize) -> Option<usize> {
        let (classes, _) = self.section(0x60, 32)?.as_chunks::<32>();
        let word = |def: &[u8; 32], at: usize| -> Option<usize> {
            Some(u32::from_le_bytes(*def[at..].first_chunk()?) as usize)
        };
        let def = classes
            .iter()
            .find(|def| word(def, 0) == Some(class_type))?;
        word(def, 24)
    }

    /// Every method of `class_type`, by its number and `code_off` (0: no code, left in so a
    /// caller can tell "no such method" from "no class" apart). The outer `None`: a broken file;
    /// an empty `Vec` (not `None`): no such class, or the class has no `class_data_item`.
    fn class_methods(&self, class_type: usize) -> Option<Vec<(usize, usize)>> {
        let data_off = self.class_data(class_type)?;
        if data_off == 0 {
            return Some(Vec::new());
        }
        let mut data = self.0.get(data_off..)?;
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
                uleb(&mut data)?; // access_flags, not needed here
                let code_off = uleb(&mut data)? as usize;
                found.push((number, code_off));
            }
        }
        Some(found)
    }

    /// Every method of the class whose descriptor has the string number `name` that is `wanted`
    /// (`(parameters)result`), by its `code_off`: 0 (no code) is left out. The outer `None`:
    /// a broken file; an empty `Vec` (not `None`): no such class, or the class has no such
    /// method.
    fn methods_matching(&self, name: u32, wanted: &str) -> Option<Vec<usize>> {
        let Some(class) = self.class_type_of(name) else {
            return Some(Vec::new());
        };
        let Some(methods) = self.class_methods(class) else {
            return Some(Vec::new());
        };
        let mut found = Vec::new();
        for (number, code_off) in methods {
            if code_off != 0 && self.prototype(number)? == wanted {
                found.push(code_off);
            }
        }
        Some(found)
    }

    /// The one method of `class_type` whose name is the string number `name`, by its `code_off`.
    /// `None` for no such method, and for more than one (ambiguous, left alone).
    fn only_named_method(&self, class_type: usize, name: u32) -> Option<usize> {
        let methods = self.class_methods(class_type)?;
        let mut found = None;
        for (number, code_off) in methods {
            if code_off == 0 || self.method_name(number)? != name {
                continue;
            }
            if found.is_some() {
                return None;
            }
            found = Some(code_off);
        }
        found
    }

    /// The method's own `(insns_size, insns)`, by its `code_off`.
    fn insns(&self, code_off: usize) -> Option<&'a [u8]> {
        let units = self.offset(code_off + 12)?;
        self.0.get(code_off + 16..)?.get(..units.checked_mul(2)?)
    }

    /// The one `sget-object` in `insns` of a field whose type is its own declaring class — an
    /// enum constant's own static field, the shape `PhoenixLaunch.b`'s reader falls back to.
    /// `(byte offset of the field index within insns, that class's type number, the field's own
    /// number)`. `None` for none, or for more than one (ambiguous, left alone).
    fn self_type_field(&self, insns: &[u8]) -> Option<(usize, u16, u16)> {
        let (units, _) = insns.as_chunks::<2>();
        let mut found = None;
        for (at, unit) in units.iter().enumerate() {
            if unit[0] != SGET_OBJECT {
                continue;
            }
            let Some(&field) = units.get(at + 1) else {
                continue;
            };
            let field_number = u16::from_le_bytes(field);
            let Some((class_idx, type_idx)) = self.field(field_number.into()) else {
                continue;
            };
            if class_idx != type_idx {
                continue;
            }
            if found.is_some() {
                return None; // more than one self-type field load in this method
            }
            found = Some((at * 2 + 2, class_idx, field_number));
        }
        found
    }

    /// Of the two field numbers `a` and `b`, which `sput-object` in `clinit`'s own instructions
    /// first, and which second — the enum's own constructor runs in declaration order, so the
    /// first is always the constant declared first in the source. `None` unless both are set by
    /// exactly one `sput-object` each.
    fn sput_order(&self, clinit: usize, a: u16, b: u16) -> Option<(u16, u16)> {
        let insns = self.insns(clinit)?;
        let (units, _) = insns.as_chunks::<2>();
        let mut order = Vec::new();
        for (at, unit) in units.iter().enumerate() {
            if unit[0] != SPUT_OBJECT {
                continue;
            }
            let Some(&field) = units.get(at + 1) else {
                continue;
            };
            let field_number = u16::from_le_bytes(field);
            if field_number == a || field_number == b {
                order.push(field_number);
            }
        }
        order.dedup();
        match order[..] {
            [first, second] if first != second => Some((first, second)),
            _ => None,
        }
    }

    /// `PhoenixLaunch`'s reader of `launch_client`'s own place in this dex, for
    /// [`force_phoenix`]: see [`PhoenixReader`]. `None` for everything that only means this build
    /// does not fit the patch (see [`force_phoenix`]'s own doc). A broken file (one of the reads
    /// above failing outright) answers `None` too: a dex this patch cannot even read is also a
    /// dex the patch does not fit.
    fn phoenix_choice(&self, class: &str) -> Option<PhoenixReader> {
        const PROTOTYPE: &str = "(Landroid/content/Context;)Ljava/lang/String;";
        let class_str = self.number_of(class)?;
        let preference = self.number_of("launch_client")?;
        let mut readers = Vec::new();
        for code_off in self.methods_matching(class_str, PROTOTYPE)? {
            if self
                .insns(code_off)
                .is_some_and(|insns| loads(insns, preference))
            {
                readers.push(code_off);
            }
        }
        let &[code_off] = readers.as_slice() else {
            return None;
        };
        let insns = self.insns(code_off)?;
        let (at, enum_class, live_field) = self.self_type_field(insns)?;

        let mut siblings = Vec::new();
        for number in 0..self.field_count() {
            if self.field(number) == Some((enum_class, enum_class)) {
                siblings.push(u16::try_from(number).ok()?);
            }
        }
        let &[a, b] = siblings.as_slice() else {
            return None; // not exactly two: not this enum's own two constants
        };

        let clinit_name = self.number_of("<clinit>")?;
        let clinit = self.only_named_method(enum_class.into(), clinit_name)?;
        let (phoenix_field, legacy_field) = self.sput_order(clinit, a, b)?;

        if live_field == phoenix_field {
            return Some(PhoenixReader::Patched);
        }
        if live_field != legacy_field {
            return None; // the fallback is neither of the two constants: unexpected shape
        }
        Some(PhoenixReader::Needs {
            at: code_off + 16 + at,
            phoenix_field,
        })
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

/// The first `needle` in `data`, without pulling in `memchr` for one byte.
fn memchr(needle: u8, data: &[u8]) -> Option<usize> {
    data.iter().position(|&b| b == needle)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn uleb_push(out: &mut Vec<u8>, mut v: usize) {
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

    /// The number of `"launch_client"` in [`phoenix_launch_dex`]'s strings.
    const PREFERENCE: u16 = 6;
    /// The two enum fields `phoenix_launch_dex` declares: `PHOENIX` (built first in `<clinit>`,
    /// the patch's target) and `LEGACY` (built second, what the unpatched reader falls back to).
    const PHOENIX_FIELD: u16 = 0;
    const LEGACY_FIELD: u16 = 1;
    /// `const-string v0, "launch_client"` (proves the method "loads the preference"), then
    /// `sget-object v0, LEGACY_FIELD` (the unpatched fallback `force_phoenix` changes), then
    /// `return-object v0`.
    const READER: [u16; 5] = [
        CONST_STRING as u16,
        PREFERENCE,
        SGET_OBJECT as u16,
        LEGACY_FIELD,
        0x11, // return-object v0
    ];
    /// `sput-object v0, PHOENIX_FIELD`, then `sput-object v0, LEGACY_FIELD`, then `return-void`:
    /// `<clinit>` building the two constants in declaration order.
    const CLINIT: [u16; 5] = [
        SPUT_OBJECT as u16,
        PHOENIX_FIELD,
        SPUT_OBJECT as u16,
        LEGACY_FIELD,
        0x0e, // return-void
    ];

    /// A minimal, hand-built dex: `PhoenixLaunch` with `1 + extra_matches` real readers (all but
    /// the extras sharing the one real reader's `code_item`, unlike a method `each_method`-style
    /// structural scan would find it through), and a separate enum class with two self-type
    /// static fields and a `<clinit>` that builds them in order. `reader_code` is the reader
    /// method's own instructions (`READER`, or a build that does not fit the patch);
    /// `clinit_code` is the enum's `<clinit>` (`CLINIT`, or one that does not fit).
    fn phoenix_launch_dex(
        name: &str,
        reader_code: &[u16],
        clinit_code: &[u16],
        with_clinit: bool,
        extra_matches: usize,
    ) -> Vec<u8> {
        let mut strings = Vec::new();
        let s_class = intern(&mut strings, "Lcom/discord/phoenix_launch/PhoenixLaunch;");
        let s_param = intern(&mut strings, "Landroid/content/Context;");
        let s_ret = intern(&mut strings, "Ljava/lang/String;");
        let s_enum = intern(&mut strings, "Lli/l;");
        let s_void = intern(&mut strings, "V");
        let s_name = intern(&mut strings, name);
        assert_eq!(intern(&mut strings, "launch_client"), PREFERENCE.into());
        let s_clinit = intern(&mut strings, "<clinit>");
        let (type_class, type_param, type_ret, type_enum, type_void) =
            (0u32, 1u32, 2u32, 3u32, 4u32);

        let mut out = vec![0u8; 0x70];
        out[..8].copy_from_slice(b"dex\n039\0");

        let mut string_offsets = Vec::new();
        for s in &strings {
            string_offsets.push(out.len());
            uleb_push(&mut out, s.len());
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
        let reader_code_off = out.len();
        out.extend_from_slice(&2u16.to_le_bytes()); // registers_size
        out.extend_from_slice(&1u16.to_le_bytes()); // ins_size
        out.extend_from_slice(&0u16.to_le_bytes()); // outs_size
        out.extend_from_slice(&0u16.to_le_bytes()); // tries_size: no longer read by force_phoenix
        out.extend_from_slice(&0u32.to_le_bytes()); // debug_info_off
        out.extend_from_slice(&(reader_code.len() as u32).to_le_bytes()); // insns_size
        for unit in reader_code {
            out.extend_from_slice(&unit.to_le_bytes());
        }

        let clinit_code_off = out.len();
        out.extend_from_slice(&1u16.to_le_bytes()); // registers_size
        out.extend_from_slice(&0u16.to_le_bytes()); // ins_size
        out.extend_from_slice(&0u16.to_le_bytes()); // outs_size
        out.extend_from_slice(&0u16.to_le_bytes()); // tries_size
        out.extend_from_slice(&0u32.to_le_bytes()); // debug_info_off
        out.extend_from_slice(&(clinit_code.len() as u32).to_le_bytes()); // insns_size
        for unit in clinit_code {
            out.extend_from_slice(&unit.to_le_bytes());
        }

        let phoenix_class_data_off = out.len();
        uleb_push(&mut out, 0); // static_fields_size
        uleb_push(&mut out, 0); // instance_fields_size
        uleb_push(&mut out, 1 + extra_matches); // direct_methods_size
        uleb_push(&mut out, 0); // virtual_methods_size
        uleb_push(&mut out, 0); // method_idx_diff: the real reader, index 0
        uleb_push(&mut out, 0x9); // access_flags, not read by force_phoenix
        uleb_push(&mut out, reader_code_off); // code_off
        for _ in 0..extra_matches {
            uleb_push(&mut out, 1); // method_idx_diff: the next method, same descriptor
            uleb_push(&mut out, 0x9);
            uleb_push(&mut out, reader_code_off); // shares the real reader's code_item
        }

        // The enum's own class_data_item: no fields listed (force_phoenix finds them in the
        // global field_ids table, not here), one direct method, <clinit>.
        let enum_class_data_off = if with_clinit {
            let off = out.len();
            uleb_push(&mut out, 0); // static_fields_size
            uleb_push(&mut out, 0); // instance_fields_size
            uleb_push(&mut out, 1); // direct_methods_size
            uleb_push(&mut out, 0); // virtual_methods_size
            uleb_push(&mut out, 1 + extra_matches); // method_idx_diff: after the reader method(s)
            uleb_push(&mut out, 0x9);
            uleb_push(&mut out, clinit_code_off);
            off
        } else {
            0
        };

        while !out.len().is_multiple_of(4) {
            out.push(0);
        }
        let string_ids_off = out.len();
        for off in &string_offsets {
            out.extend_from_slice(&(*off as u32).to_le_bytes());
        }

        let type_ids_off = out.len();
        for t in [s_class, s_param, s_ret, s_enum, s_void] {
            out.extend_from_slice(&t.to_le_bytes());
        }

        let proto_ids_off = out.len();
        out.extend_from_slice(&0u32.to_le_bytes()); // shorty_idx, not read
        out.extend_from_slice(&type_ret.to_le_bytes());
        out.extend_from_slice(&(type_list_off as u32).to_le_bytes());
        out.extend_from_slice(&0u32.to_le_bytes()); // shorty_idx, not read
        out.extend_from_slice(&type_void.to_le_bytes());
        out.extend_from_slice(&0u32.to_le_bytes()); // parameters_off: none, ()V

        // Two fields of the enum class, of the enum's own type: PHOENIX_FIELD, LEGACY_FIELD.
        let field_ids_off = out.len();
        for _ in 0..2 {
            out.extend_from_slice(&(type_enum as u16).to_le_bytes()); // class_idx
            out.extend_from_slice(&(type_enum as u16).to_le_bytes()); // type_idx
            out.extend_from_slice(&s_enum.to_le_bytes()); // name_idx: not read, reused
        }

        // One method_id per reader method, same name and proto, then <clinit>.
        let method_ids_off = out.len();
        for _ in 0..=extra_matches {
            out.extend_from_slice(&(type_class as u16).to_le_bytes());
            out.extend_from_slice(&0u16.to_le_bytes()); // proto_idx: the reader's
            out.extend_from_slice(&s_name.to_le_bytes());
        }
        out.extend_from_slice(&(type_enum as u16).to_le_bytes());
        out.extend_from_slice(&1u16.to_le_bytes()); // proto_idx: ()V
        out.extend_from_slice(&s_clinit.to_le_bytes());

        let class_defs_off = out.len();
        out.extend_from_slice(&type_class.to_le_bytes());
        out.extend_from_slice(&0u32.to_le_bytes()); // access_flags
        out.extend_from_slice(&0xffff_ffffu32.to_le_bytes()); // superclass_idx: NO_INDEX
        out.extend_from_slice(&0u32.to_le_bytes()); // interfaces_off
        out.extend_from_slice(&0xffff_ffffu32.to_le_bytes()); // source_file_idx: NO_INDEX
        out.extend_from_slice(&0u32.to_le_bytes()); // annotations_off
        out.extend_from_slice(&(phoenix_class_data_off as u32).to_le_bytes());
        out.extend_from_slice(&0u32.to_le_bytes()); // static_values_off
        out.extend_from_slice(&type_enum.to_le_bytes());
        out.extend_from_slice(&0u32.to_le_bytes()); // access_flags
        out.extend_from_slice(&0xffff_ffffu32.to_le_bytes()); // superclass_idx: NO_INDEX
        out.extend_from_slice(&0u32.to_le_bytes()); // interfaces_off
        out.extend_from_slice(&0xffff_ffffu32.to_le_bytes()); // source_file_idx: NO_INDEX
        out.extend_from_slice(&0u32.to_le_bytes()); // annotations_off
        out.extend_from_slice(&(enum_class_data_off as u32).to_le_bytes());
        out.extend_from_slice(&0u32.to_le_bytes()); // static_values_off

        put32(&mut out, 0x38, strings.len() as u32);
        put32(&mut out, 0x3c, string_ids_off as u32);
        put32(&mut out, 0x40, 5);
        put32(&mut out, 0x44, type_ids_off as u32);
        put32(&mut out, 0x48, 2);
        put32(&mut out, 0x4c, proto_ids_off as u32);
        put32(&mut out, 0x50, 2);
        put32(&mut out, 0x54, field_ids_off as u32);
        put32(&mut out, 0x58, (2 + extra_matches) as u32);
        put32(&mut out, 0x5c, method_ids_off as u32);
        put32(&mut out, 0x60, 2);
        put32(&mut out, 0x64, class_defs_off as u32);
        out
    }

    /// `READER`, `CLINIT`, the `"phoenix"`/`"legacy"` constants present, one match.
    fn fits(reader_code: &[u16]) -> Vec<u8> {
        phoenix_launch_dex("a", reader_code, &CLINIT, true, 0)
    }

    /// An empty but well-formed dex: no strings, no types, no classes.
    fn empty_dex() -> Vec<u8> {
        let mut out = vec![0u8; 0x70];
        out[..8].copy_from_slice(b"dex\n039\0");
        out
    }

    /// The field the reader's `sget-object` targets, read back from the patched dex.
    fn live_field(dex: &[u8]) -> u16 {
        let ro = Dex(dex);
        let class_str = ro
            .number_of("Lcom/discord/phoenix_launch/PhoenixLaunch;")
            .unwrap();
        let code_off = ro
            .methods_matching(class_str, "(Landroid/content/Context;)Ljava/lang/String;")
            .unwrap()[0];
        let insns = ro.insns(code_off).unwrap();
        let (_, _, field) = ro.self_type_field(insns).unwrap();
        field
    }

    #[test]
    fn it_finds_and_patches_the_reader() {
        let mut dex = fits(&READER);
        assert_eq!(live_field(&dex), LEGACY_FIELD);
        assert!(force_phoenix(&mut dex).unwrap());
        assert_eq!(live_field(&dex), PHOENIX_FIELD);

        // Nothing but the field index changed: the rest of the instruction, and the method's
        // own length, stayed exactly as built.
        let insns = Dex(&dex).insns(
            Dex(&dex)
                .methods_matching(
                    Dex(&dex)
                        .number_of("Lcom/discord/phoenix_launch/PhoenixLaunch;")
                        .unwrap(),
                    "(Landroid/content/Context;)Ljava/lang/String;",
                )
                .unwrap()[0],
        );
        assert_eq!(insns.unwrap().len(), READER.len() * 2);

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
        let mut dex = fits(&READER);
        assert!(force_phoenix(&mut dex).unwrap());
        let patched = dex.clone();
        // Still Ok(true): the result already has the patch, so a caller still writes it (or
        // its own identical bytes back) and still counts this build as forced.
        assert!(force_phoenix(&mut dex).unwrap());
        assert_eq!(
            dex, patched,
            "a second run changes nothing, header included"
        );
    }

    /// 361205 calls it `b`.
    #[test]
    fn the_readers_name_does_not_matter() {
        let mut dex = phoenix_launch_dex("b", &READER, &CLINIT, true, 0);
        assert!(force_phoenix(&mut dex).unwrap());
        assert!(force_phoenix(&mut dex).unwrap(), "patched before");
    }

    #[test]
    fn a_method_that_does_not_read_the_preference_is_left_alone() {
        let mut dex = fits(&READER[2..]); // no const-string "launch_client"
        let before = dex.clone();
        assert!(!force_phoenix(&mut dex).unwrap());
        assert_eq!(dex, before);
    }

    #[test]
    fn a_long_string_number_is_a_load_too() {
        let jumbo = [CONST_STRING_JUMBO, 0, 0x34, 0x12, 0x01, 0];
        assert!(loads(&jumbo, 0x1_1234));
        assert!(!loads(&jumbo, 0x1234));
        assert!(loads(&[CONST_STRING, 0, 7, 0], 7), "at the end of a method");
    }

    /// Unlike an earlier version of this patch, which overwrote the whole method and so could
    /// not share room with a handler, changing two bytes of one instruction needs no such room:
    /// a `try` block around it is no obstacle. (`tries_size` itself is no longer read.)
    #[test]
    fn a_try_block_is_no_obstacle() {
        let mut dex = fits(&READER);
        // tries_size, right after the reader's code_item header.
        let class_str = Dex(&dex)
            .number_of("Lcom/discord/phoenix_launch/PhoenixLaunch;")
            .unwrap();
        let code_off = Dex(&dex)
            .methods_matching(class_str, "(Landroid/content/Context;)Ljava/lang/String;")
            .unwrap()[0];
        dex[code_off + 6..code_off + 8].copy_from_slice(&1u16.to_le_bytes());
        assert!(force_phoenix(&mut dex).unwrap());
    }

    #[test]
    fn no_self_type_field_is_not_on_this_build() {
        let mut dex = fits(&[CONST_STRING as u16, PREFERENCE, 0x11, 0]); // no sget-object at all
        assert!(!force_phoenix(&mut dex).unwrap());
    }

    #[test]
    fn two_self_type_loads_are_ambiguous_and_not_on_this_build() {
        let code = [
            CONST_STRING as u16,
            PREFERENCE,
            SGET_OBJECT as u16,
            PHOENIX_FIELD,
            SGET_OBJECT as u16,
            LEGACY_FIELD,
            0x11,
        ];
        let mut dex = fits(&code);
        assert!(!force_phoenix(&mut dex).unwrap());
    }

    #[test]
    fn no_clinit_is_not_on_this_build() {
        let mut dex = phoenix_launch_dex("a", &READER, &CLINIT, false, 0);
        assert!(!force_phoenix(&mut dex).unwrap());
    }

    #[test]
    fn clinit_setting_the_fields_in_no_clear_order_is_not_on_this_build() {
        // Both sput-object in one instruction's place: not two distinct steps.
        let code = [SPUT_OBJECT as u16, PHOENIX_FIELD, 0x0e, 0];
        let mut dex = phoenix_launch_dex("a", &READER, &code, true, 0);
        assert!(!force_phoenix(&mut dex).unwrap());
    }

    #[test]
    fn two_matching_readers_are_ambiguous_and_not_on_this_build() {
        let mut dex = phoenix_launch_dex("a", &READER, &CLINIT, true, 1);
        assert!(!force_phoenix(&mut dex).unwrap());
    }

    #[test]
    fn no_such_class_is_not_on_this_build() {
        let mut dex = empty_dex();
        assert!(!force_phoenix(&mut dex).unwrap());
    }

    #[test]
    fn not_a_dex_file_is_an_error() {
        let mut not_dex = b"PK\x03\x04 not a dex at all".to_vec();
        assert!(force_phoenix(&mut not_dex).is_err());
    }
}
