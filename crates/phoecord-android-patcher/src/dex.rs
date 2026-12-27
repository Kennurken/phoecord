//! `classes*.dex`'s reader of `launch_client` in `PhoenixLaunch` patched in place (5.1.5), to
//! answer `"phoenix"` on its own: `docs/phase-5/ai/android-no-nitro.md` has the reasoning and what was checked live.
//!
//! The one copy `files.rs` (CLI, desktop installer) and `one.rs` (a browser's in-memory merge)
//! both call: nothing here depends on anything beyond `ring`, already a dependency for signing,
//! so this builds for a browser too.

use anyhow::{Result, ensure};

const CONST_STRING: u8 = 0x1a;
const CONST_STRING_JUMBO: u8 = 0x1b;
const RETURN_OBJECT: u8 = 0x11;

/// The one reader `android-no-nitro.md` found, that decides whether Discord Phoenix starts: the
/// method of `PhoenixLaunch` that takes a `Context`, gives a `String` and loads the preference's
/// name, `"launch_client"`. Its own name is the obfuscator's and changes (`a` on 359024, `b` on
/// 361205), so it is not looked at. Patches it in place to always answer `"phoenix"`, without reading
/// `discord_fat_client`'s `launch_client` at all: every other decision (the gate, the restart and
/// push paths) only ever asks this reader, never the raw preference itself.
///
/// The new body — `const-string`, then `return-object`, in the method's own first register, so
/// its declared register count never changes — is padded with `nop` up to the method's own
/// `insns_size`: nothing here changes the file's length, which would shift every offset after it.
///
/// `Ok(false)`, never an error, for anything that only means this particular build does not fit
/// the patch: no such class, no such method, more than one answer (ambiguous; left alone), the
/// method is too small for the two new instructions, it has a `try` block (a handler could lead
/// into the `nop`s and off the end of the method once `const-string`'s real body is gone, which
/// ART's verifier refuses), or there is no `"phoenix"` string to point at. A caller must go on
/// with the APK's own copy of the dex either way: a Discord update that does not fit must never
/// be the reason PhoeCord cannot install at all.
///
/// `Ok(true)` without changing a byte: this dex already holds the patch (idempotent, so this may
/// run twice; a caller that writes `dex` back either way loses nothing, since it is then exactly
/// what it was). The dex header's checksum and SHA-1 signature are rewritten to match, only when
/// a byte in fact changed.
pub(crate) fn force_phoenix(dex: &mut [u8]) -> Result<bool> {
    ensure!(dex.starts_with(b"dex\n"), "not a dex file");
    const CLASS: &str = "com.discord.phoenix_launch.PhoenixLaunch";
    let descriptor_class = format!("L{};", CLASS.replace('.', "/"));
    let Some((code_off, insns)) = Dex(&dex[..]).phoenix_choice(&descriptor_class) else {
        return Ok(false); // not on this build
    };

    let at = code_off + 16;
    let Some(live) = dex.get_mut(at..at + insns.len()) else {
        return Ok(false); // the method's own insns_size points outside the file
    };
    if live == insns {
        return Ok(true); // already patched: the body already answers "phoenix"
    }
    live.copy_from_slice(&insns);
    rehash(dex);
    Ok(true)
}

/// The body that answers the string number `phoenix`, `units` code units long; `None` when it does
/// not fit into them.
fn answer(phoenix: u32, units: usize) -> Option<Vec<u8>> {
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
    if insns.len() / 2 > units {
        return None;
    }
    insns.resize(units.checked_mul(2)?, 0); // nop = 0x0000
    Some(insns)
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
    fn u16(&self, at: usize) -> Option<u16> {
        let bytes = self.0.get(at..)?.first_chunk()?;
        Some(u16::from_le_bytes(*bytes))
    }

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

    /// Every method of the class whose descriptor has the string number `name` that is `wanted`
    /// (`(parameters)result`), by its `code_off`: 0 (no code) is left out. The outer `None`:
    /// a broken file; an empty `Vec` (not `None`): no such class, or the class has no such
    /// method.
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
                if code_off != 0 && self.prototype(number)? == wanted {
                    found.push(code_off);
                }
            }
        }
        Some(found)
    }

    /// The reader's own place in this dex, for [`force_phoenix`]: its `code_off` and the body to
    /// write there. `None` for everything that only means this build does not fit the patch: no
    /// such class, no reader (or more than one: ambiguous, left alone), a `try` block (a handler
    /// could run into the patch's `nop`s and off the end of the method once there is no real body
    /// left, which the verifier refuses), a method too small for the new body, or no `"phoenix"`
    /// string to point the new `const-string` at. A broken file (one of `methods_matching`'s reads
    /// failing outright) answers `None` too: a dex this patch cannot even read is also a dex the
    /// patch does not fit.
    fn phoenix_choice(&self, class: &str) -> Option<(usize, Vec<u8>)> {
        const PROTOTYPE: &str = "(Landroid/content/Context;)Ljava/lang/String;";
        let class_str = self.number_of(class)?;
        let phoenix = self.number_of("phoenix")?;
        let preference = self.number_of("launch_client")?;
        let mut readers = Vec::new();
        for code_off in self.methods_matching(class_str, PROTOTYPE)? {
            let units = self.offset(code_off + 12)?;
            let live = self.0.get(code_off + 16..)?.get(..units.checked_mul(2)?)?;
            let body = answer(phoenix, units);
            // Patched before, it no longer loads the preference's name.
            if loads(live, preference) || body.as_deref() == Some(live) {
                readers.push((code_off, body));
            }
        }
        let (code_off, body) = readers.pop().filter(|_| readers.is_empty())?;
        if self.u16(code_off + 6)? != 0 {
            return None;
        }
        Some((code_off, body?))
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
    const PREFERENCE: u16 = 4;
    /// 8 code units that load the preference's name: `const-string v0, "launch_client"`, `nop`s.
    const READER: [u16; 8] = [CONST_STRING as u16, PREFERENCE, 0, 0, 0, 0, 0, 0];

    /// A minimal, hand-built dex with one real class and `1 + extra_matches` real methods, all
    /// but the extra ones sharing the one real method's `code_item` (its own `class_data_item`
    /// entry carries it, unlike a method `each_method`-style structural scans would find it
    /// through). `tries_size` is the one real method's own; `with_phoenix_string` controls
    /// whether `"phoenix"` itself is in the pool, loaded by nothing either way, as
    /// `android-no-nitro.md` found it already is elsewhere in a real build.
    fn phoenix_launch_dex(
        name: &str,
        code: &[u16],
        tries_size: u16,
        with_phoenix_string: bool,
        extra_matches: usize,
    ) -> Vec<u8> {
        let mut strings = Vec::new();
        let s_class = intern(&mut strings, "Lcom/discord/phoenix_launch/PhoenixLaunch;");
        let s_param = intern(&mut strings, "Landroid/content/Context;");
        let s_ret = intern(&mut strings, "Ljava/lang/String;");
        let s_name = intern(&mut strings, name);
        assert_eq!(intern(&mut strings, "launch_client"), PREFERENCE.into());
        if with_phoenix_string {
            intern(&mut strings, "phoenix");
        }
        let (type_class, type_param, type_ret) = (0u32, 1u32, 2u32);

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
        let code_off = out.len();
        out.extend_from_slice(&2u16.to_le_bytes()); // registers_size
        out.extend_from_slice(&1u16.to_le_bytes()); // ins_size
        out.extend_from_slice(&0u16.to_le_bytes()); // outs_size
        out.extend_from_slice(&tries_size.to_le_bytes());
        out.extend_from_slice(&0u32.to_le_bytes()); // debug_info_off
        out.extend_from_slice(&(code.len() as u32).to_le_bytes()); // insns_size
        for unit in code {
            out.extend_from_slice(&unit.to_le_bytes());
        }

        let class_data_off = out.len();
        uleb_push(&mut out, 0); // static_fields_size
        uleb_push(&mut out, 0); // instance_fields_size
        uleb_push(&mut out, 1 + extra_matches); // direct_methods_size
        uleb_push(&mut out, 0); // virtual_methods_size
        uleb_push(&mut out, 0); // method_idx_diff: the real method, index 0
        uleb_push(&mut out, 0x9); // access_flags, not read by force_phoenix
        uleb_push(&mut out, code_off); // code_off
        for _ in 0..extra_matches {
            uleb_push(&mut out, 1); // method_idx_diff: the next method, same descriptor
            uleb_push(&mut out, 0x9);
            uleb_push(&mut out, code_off); // shares the real method's code_item; never written
        }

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

        // One method_id per method: the real one, then `extra_matches` with the same name and
        // proto, so every one of them answers the same descriptor text.
        let method_ids_off = out.len();
        for _ in 0..=extra_matches {
            out.extend_from_slice(&(type_class as u16).to_le_bytes());
            out.extend_from_slice(&0u16.to_le_bytes()); // proto_idx: the one proto
            out.extend_from_slice(&s_name.to_le_bytes());
        }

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
        put32(&mut out, 0x58, (1 + extra_matches) as u32);
        put32(&mut out, 0x5c, method_ids_off as u32);
        put32(&mut out, 0x60, 1);
        put32(&mut out, 0x64, class_defs_off as u32);
        out
    }

    /// No `try` block, the `"phoenix"` string present, one match.
    fn fits(code: &[u16]) -> Vec<u8> {
        phoenix_launch_dex("a", code, 0, true, 0)
    }

    /// An empty but well-formed dex: no strings, no types, no classes.
    fn empty_dex() -> Vec<u8> {
        let mut out = vec![0u8; 0x70];
        out[..8].copy_from_slice(b"dex\n039\0");
        out
    }

    #[test]
    fn it_finds_and_patches_the_reader() {
        let mut dex = fits(&READER);
        assert!(force_phoenix(&mut dex).unwrap());

        let ro = Dex(&dex[..]);
        let class_str = ro
            .number_of("Lcom/discord/phoenix_launch/PhoenixLaunch;")
            .unwrap();
        let code_off = ro
            .methods_matching(class_str, "(Landroid/content/Context;)Ljava/lang/String;")
            .unwrap()[0];

        // const-string v0, "phoenix" (4 bytes) + return-object v0 (2 bytes) + 5 nop units.
        let insns = &dex[code_off + 16..][..16];
        assert_eq!(insns[0], CONST_STRING);
        assert_eq!(insns[1], 0); // register 0
        assert_eq!(insns[4], RETURN_OBJECT);
        assert_eq!(insns[5], 0);
        assert_eq!(&insns[6..], &[0u8; 10]); // nop padding to 8 code units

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
        let mut dex = phoenix_launch_dex("b", &READER, 0, true, 0);
        assert!(force_phoenix(&mut dex).unwrap());
        assert!(force_phoenix(&mut dex).unwrap(), "patched before");
    }

    #[test]
    fn a_method_that_does_not_read_the_preference_is_left_alone() {
        let mut dex = fits(&[0; 8]);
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

    #[test]
    fn a_method_too_small_for_the_patch_is_not_on_this_build() {
        // Only 2 code units after the name: the patch needs 3.
        let mut dex = fits(&READER[..2]);
        assert!(!force_phoenix(&mut dex).unwrap());
    }

    #[test]
    fn a_try_block_is_not_on_this_build() {
        let mut dex = phoenix_launch_dex("a", &READER, 1, true, 0);
        assert!(!force_phoenix(&mut dex).unwrap());
    }

    #[test]
    fn no_phoenix_string_is_not_on_this_build() {
        let mut dex = phoenix_launch_dex("a", &READER, 0, false, 0);
        assert!(!force_phoenix(&mut dex).unwrap());
    }

    #[test]
    fn two_matching_methods_are_ambiguous_and_not_on_this_build() {
        let mut dex = phoenix_launch_dex("a", &READER, 0, true, 1);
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
