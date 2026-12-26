//! The resource tables of `base.apk` and its splits (density, language) made one, so that one APK
//! holds every resource.
//!
//! Third-party code (EUPL-1.2): see LICENSES/.
//!
//! All of them share the same numbers for types and entries. A split's values go behind base's of
//! the same type; its strings and names go behind base's, and what points at them is moved.

use std::borrow::Cow;
use std::collections::HashMap;

use anyhow::{Context, bail, ensure};

use crate::bytes::{Bytes, len32, put};
use crate::pool::{Pool, STRINGS};

const TABLE: u16 = 0x0002;
const PACKAGE: u16 = 0x0200;
const TYPE: u16 = 0x0201;
const TYPE_SPEC: u16 = 0x0202;

// Of a type: only some entries are there, or their places are in halves.
const SPARSE: u8 = 1;
const OFFSET16: u8 = 2;
// Of an entry.
const COMPLEX: u16 = 1;
const COMPACT: u16 = 8;
/// An entry's number has 16 bits.
const MAX_ENTRIES: usize = 1 << 16;
/// A value that is a string.
const TEXT: u8 = 3;

// In the header of a package: where its name, the names of types and those of entries are.
const NAME: usize = 12;
const NAME_UNITS: usize = 128;
const TYPES_AT: usize = 268;
const KEYS_AT: usize = 276;

struct Table<'a> {
    strings: Pool<'a>,
    id: u32,
    header: &'a [u8],
    types: &'a [u8],
    type_names: Vec<String>,
    keys: Pool<'a>,
    /// Types and what describes them, in order.
    chunks: Vec<(u16, Cow<'a, [u8]>)>,
}

impl<'a> Table<'a> {
    fn parse(data: &'a [u8]) -> anyhow::Result<Self> {
        let bytes = Bytes(data);
        ensure!(bytes.u16(0)? == TABLE, "not a table of resources");
        let (mut strings, mut packages) = (None, Vec::new());
        for (kind, chunk) in bytes.chunks(usize::from(bytes.u16(2)?))? {
            match kind {
                STRINGS => strings = Some(Pool::parse(chunk)?),
                PACKAGE => packages.push(chunk),
                other => bail!("a part of an unknown kind ({other:#06x})"),
            }
        }
        let [package] = packages[..] else {
            bail!("{} packages in one table", packages.len());
        };

        let bytes = Bytes(package);
        let header = bytes.slice(0..usize::from(bytes.u16(2)?))?;
        ensure!(header.len() >= KEYS_AT + 4, "a header that is too short");
        let (types_at, keys_at) = (bytes.place(TYPES_AT)?, bytes.place(KEYS_AT)?);
        let part = |at: usize| bytes.slice(at..at + bytes.place(at + 4)?);
        let (types, keys) = (part(types_at)?, part(keys_at)?);
        // Written anew in this order, so it has to be this one here too.
        ensure!(
            types_at == header.len() && keys_at == types_at + types.len(),
            "its parts are in another order"
        );
        let names = Pool::parse(types)?;
        Ok(Self {
            strings: strings.context("it has no strings")?,
            id: bytes.u32(8)?,
            header,
            types,
            type_names: (0..names.len())
                .map(|index| names.string(index))
                .collect::<anyhow::Result<_>>()?,
            keys: Pool::parse(keys)?,
            chunks: bytes
                .chunks(keys_at + keys.len())?
                .into_iter()
                .map(|(kind, chunk)| (kind, Cow::Borrowed(chunk)))
                .collect(),
        })
    }

    fn type_name(&self, id: u8) -> Option<&str> {
        let index = usize::from(id).checked_sub(1)?;
        self.type_names.get(index).map(String::as_str)
    }

    /// The chunks of these kinds that belong to the type `id`.
    fn of_type(&self, id: u8, kinds: &[u16]) -> impl DoubleEndedIterator<Item = usize> {
        (0..self.chunks.len()).filter(move |at| {
            let (kind, chunk) = &self.chunks[*at];
            kinds.contains(kind) && chunk.get(8) == Some(&id)
        })
    }

    fn add(&mut self, split: Self, key_index: &mut HashMap<String, usize>) -> anyhow::Result<()> {
        ensure!(split.id == self.id, "it belongs to another package");
        let moved = len32(self.strings.len())?;
        for index in 0..split.strings.len() {
            self.strings.push_from(&split.strings, index)?;
        }
        let mut keys = Vec::with_capacity(split.keys.len());
        for index in 0..split.keys.len() {
            let name = split.keys.string(index)?;
            let at = match key_index.get(&name) {
                Some(at) => *at,
                None => {
                    self.keys.push_from(&split.keys, index)?;
                    key_index.insert(name, self.keys.len() - 1);
                    self.keys.len() - 1
                }
            };
            keys.push(at);
        }

        for (kind, chunk) in &split.chunks {
            let id = Bytes(chunk).u8(8)?;
            ensure!(
                matches!(*kind, TYPE | TYPE_SPEC),
                "a part of an unknown kind ({kind:#06x})"
            );
            ensure!(
                split.type_name(id).is_some() && split.type_name(id) == self.type_name(id),
                "type {id} has another name in base"
            );
            if *kind == TYPE_SPEC {
                self.add_spec(chunk, id)?;
            } else {
                self.add_type(moved_type(chunk, &keys, moved)?, id)?;
            }
        }
        Ok(())
    }

    /// The description of a type says, for every entry, by what its values differ. A split's says
    /// more: that they differ by density, for one.
    fn add_spec(&mut self, chunk: &[u8], id: u8) -> anyhow::Result<()> {
        let theirs = Bytes(chunk);
        let count = theirs.place(12)?;
        let Some(at) = self.of_type(id, &[TYPE_SPEC]).next() else {
            // The types that follow are counted by `add_type`.
            let mut chunk = chunk.to_vec();
            chunk.get_mut(10..12).context("cut short")?.fill(0);
            self.chunks.push((TYPE_SPEC, Cow::Owned(chunk)));
            return Ok(());
        };
        // A split can bring entries base has no value for at all: then base's list is the shorter.
        if count > Bytes(&self.chunks[at].1).place(12)? {
            ensure!(
                count <= MAX_ENTRIES && chunk.len() >= 16 + 4 * count,
                "a wrong number of entries"
            );
            self.lengthen(at, id, count)?;
        }
        let spec = self.chunks[at].1.to_mut();
        for index in 0..count {
            let place = 16 + 4 * index;
            let both = Bytes(spec).u32(place)? | theirs.u32(place)?;
            put(spec, place, both)?;
        }
        Ok(())
    }

    /// Gives a type `count` entries, the new ones empty: in its description at `spec`, and in
    /// everything there is of it already.
    fn lengthen(&mut self, spec: usize, id: u8, count: usize) -> anyhow::Result<()> {
        let about = self.chunks[spec].1.to_mut();
        about.resize(16 + 4 * count, 0);
        let size = len32(about.len())?;
        put(about, 4, size)?;
        put(about, 12, len32(count)?)?;
        let types: Vec<usize> = self.of_type(id, &[TYPE]).collect();
        for at in types {
            if let Some(longer) = lengthened(&self.chunks[at].1, count)? {
                self.chunks[at].1 = Cow::Owned(longer);
            }
        }
        Ok(())
    }

    fn add_type(&mut self, chunk: Vec<u8>, id: u8) -> anyhow::Result<()> {
        let missing = "a type without a description";
        let spec = self.of_type(id, &[TYPE_SPEC]).next().context(missing)?;
        let last = self.of_type(id, &[TYPE, TYPE_SPEC]).next_back();
        let last = last.context(missing)?;
        // How many types there are of it. Older tools leave a zero here, which Android lets pass.
        let about = self.chunks[spec].1.to_mut();
        let count = Bytes(about).u16(10)?;
        about[10..12].copy_from_slice(&count.wrapping_add(1).to_le_bytes());
        self.chunks.insert(last + 1, (TYPE, Cow::Owned(chunk)));
        Ok(())
    }

    fn build(&self, name: Option<&str>) -> anyhow::Result<Vec<u8>> {
        let keys = self.keys.build()?;
        let strings = self.strings.build()?;
        let mut header = self.header.to_vec();
        if let Some(name) = name {
            let mut units: Vec<u16> = name.encode_utf16().collect();
            ensure!(units.len() < NAME_UNITS, "the package's name is too long");
            units.resize(NAME_UNITS, 0);
            let units: Vec<u8> = units.into_iter().flat_map(u16::to_le_bytes).collect();
            header[NAME..NAME + units.len()].copy_from_slice(&units);
        }
        let chunks: usize = self.chunks.iter().map(|(_, chunk)| chunk.len()).sum();
        let keys_at = header.len() + self.types.len();
        let package = keys_at + keys.len() + chunks;
        put(&mut header, 4, len32(package)?)?;
        put(&mut header, KEYS_AT, len32(keys_at)?)?;

        let total = 12 + strings.len() + package;
        let mut out = Vec::with_capacity(total);
        out.extend(TABLE.to_le_bytes());
        out.extend(12u16.to_le_bytes());
        out.extend(len32(total)?.to_le_bytes());
        out.extend(1u32.to_le_bytes());
        out.extend(strings);
        out.extend(header);
        out.extend(self.types);
        out.extend(keys);
        for (_, chunk) in &self.chunks {
            out.extend(&chunk[..]);
        }
        Ok(out)
    }
}

/// One table of base's and the splits', for the package `name` if it gets another one: resources
/// can be looked up by it (`getIdentifier`).
pub fn merge(base: &[u8], splits: &[Vec<u8>], name: Option<&str>) -> anyhow::Result<Vec<u8>> {
    let mut table = Table::parse(base).context("base")?;
    let mut key_index = HashMap::new();
    for index in 0..table.keys.len() {
        key_index.insert(table.keys.string(index)?, index);
    }
    for split in splits {
        table.add(Table::parse(split)?, &mut key_index)?;
    }
    table.build(name)
}

/// A type with empty entries behind its own, so that it has `count`; none if it needs no more.
fn lengthened(chunk: &[u8], count: usize) -> anyhow::Result<Option<Vec<u8>>> {
    let bytes = Bytes(chunk);
    let header = usize::from(bytes.u16(2)?);
    let flags = bytes.u8(9)?;
    let (own, entries) = (bytes.place(12)?, bytes.place(16)?);
    // A sparse one names the entries it has, and counts only those.
    if flags & SPARSE != 0 || own >= count {
        return Ok(None);
    }
    let width = if flags & OFFSET16 != 0 { 2 } else { 4 };
    let mut out = bytes.slice(0..header + width * own)?.to_vec();
    out.resize((header + width * count).next_multiple_of(4), 0xFF);
    let at = out.len();
    out.extend(bytes.slice(entries..chunk.len())?);
    let size = len32(out.len())?;
    put(&mut out, 4, size)?;
    put(&mut out, 12, len32(count)?)?;
    put(&mut out, 16, len32(at)?)?;
    Ok(Some(out))
}

/// A split's type with its names and strings where they are in the one table.
fn moved_type(chunk: &[u8], keys: &[usize], strings: u32) -> anyhow::Result<Vec<u8>> {
    let bytes = Bytes(chunk);
    let header = usize::from(bytes.u16(2)?);
    let flags = bytes.u8(9)?;
    let (count, entries) = (bytes.place(12)?, bytes.place(16)?);
    ensure!(count <= chunk.len() / 2, "a wrong number of entries");

    let mut places = Vec::with_capacity(count);
    for index in 0..count {
        if flags & SPARSE != 0 {
            places.push(usize::from(bytes.u16(header + 4 * index + 2)?) * 4);
        } else if flags & OFFSET16 != 0 {
            let place = bytes.u16(header + 2 * index)?;
            if place != u16::MAX {
                places.push(usize::from(place) * 4);
            }
        } else if bytes.u32(header + 4 * index)? != u32::MAX {
            places.push(bytes.place(header + 4 * index)?);
        }
    }
    // Two entries that are the same may share one place, which is to be moved once.
    places.sort_unstable();
    places.dedup();

    let mut out = chunk.to_vec();
    let key = |index: usize| -> anyhow::Result<usize> {
        keys.get(index).copied().context("an entry without a name")
    };
    let text = |out: &mut Vec<u8>, at: usize| -> anyhow::Result<()> {
        let moved = bytes.u32(at)?.checked_add(strings);
        put(out, at, moved.context("too many strings")?)
    };
    for place in places {
        let entry = entries + place;
        let about = bytes.u16(entry + 2)?;
        if about & COMPACT != 0 {
            let name = u16::try_from(key(usize::from(bytes.u16(entry)?))?)
                .context("too many names for a short entry")?;
            out[entry..entry + 2].copy_from_slice(&name.to_le_bytes());
            if (about >> 8) as u8 == TEXT {
                text(&mut out, entry + 4)?;
            }
            continue;
        }
        let name = key(bytes.place(entry + 4)?)?;
        put(&mut out, entry + 4, len32(name)?)?;
        let values = entry + usize::from(bytes.u16(entry)?);
        // One value, or a list of them, each with a name in front.
        let (first, step, count) = if about & COMPLEX == 0 {
            (values, 8, 1)
        } else {
            (values + 4, 12, bytes.place(entry + 12)?)
        };
        ensure!(count <= chunk.len() / 8, "a wrong number of values");
        for index in 0..count {
            let value = first + step * index;
            if bytes.u8(value + 3)? == TEXT {
                text(&mut out, value + 4)?;
            }
        }
    }
    Ok(out)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::pool::tests::pool;

    fn words(words: &[u32]) -> Vec<u8> {
        words.iter().flat_map(|word| word.to_le_bytes()).collect()
    }

    fn halves(halves: &[u16]) -> Vec<u8> {
        halves.iter().flat_map(|half| half.to_le_bytes()).collect()
    }

    /// An entry with one string.
    fn entry(key: u32, string: u32) -> Vec<u8> {
        [
            halves(&[8, 0]),
            words(&[key]),
            halves(&[8, 0x0300]),
            words(&[string]),
        ]
        .concat()
    }

    /// The same in the short form.
    fn compact(key: u16, string: u32) -> Vec<u8> {
        [halves(&[key, 0x0300 | COMPACT]), words(&[string])].concat()
    }

    /// An entry with two values: a string and a number.
    fn complex(key: u32, string: u32) -> Vec<u8> {
        [
            halves(&[16, COMPLEX]),
            words(&[key, 0, 2, 0x0101_0001]),
            halves(&[8, 0x0300]),
            words(&[string, 0x0101_0002]),
            halves(&[8, 0x1000]),
            words(&[7]),
        ]
        .concat()
    }

    /// The values of type 1 for one density.
    fn typed(density: u16, flags: u8, count: u32, places: &[u8], entries: &[u8]) -> Vec<u8> {
        let mut config = vec![0; 64];
        config[..4].copy_from_slice(&64u32.to_le_bytes());
        config[14..16].copy_from_slice(&density.to_le_bytes());
        let start = 84 + places.len() as u32;
        [
            &halves(&[TYPE, 84])[..],
            &words(&[start + entries.len() as u32]),
            &[1, flags, 0, 0],
            &words(&[count, start]),
            &config,
            places,
            entries,
        ]
        .concat()
    }

    fn spec(types: u16, flags: &[u32]) -> Vec<u8> {
        [
            &halves(&[TYPE_SPEC, 16])[..],
            &words(&[16 + 4 * flags.len() as u32]),
            &[1, 0],
            &types.to_le_bytes(),
            &words(&[flags.len() as u32]),
            &words(flags),
        ]
        .concat()
    }

    fn table(id: u32, strings: &[&str], keys: &[&str], chunks: &[Vec<u8>]) -> Vec<u8> {
        // As aapt2 writes them: the names of types in UTF-16, the rest in UTF-8.
        let (types, keys) = (pool(&["drawable"], false), pool(keys, true));
        let mut header = vec![0; 288];
        header[..4].copy_from_slice(&halves(&[PACKAGE, 288]));
        let package = [&types[..], &keys, &chunks.concat()].concat();
        put(&mut header, 4, 288 + package.len() as u32).unwrap();
        put(&mut header, 8, id).unwrap();
        put(&mut header, TYPES_AT, 288).unwrap();
        put(&mut header, KEYS_AT, 288 + types.len() as u32).unwrap();
        let strings = pool(strings, true);
        let total = 12 + strings.len() + 288 + package.len();
        [
            halves(&[TABLE, 12]),
            words(&[total as u32, 1]),
            strings,
            header,
            package,
        ]
        .concat()
    }

    /// `base.apk`'s table with one picture, and a density split's with it and two more, one of which
    /// base has not even an empty place for.
    pub(crate) fn sample() -> (Vec<u8>, Vec<u8>) {
        let none = u32::MAX;
        let base = table(
            0x7F,
            &["res/a.png", "x"],
            &["a", "b"],
            &[
                spec(1, &[0, 0]),
                typed(160, 0, 2, &words(&[0, none]), &entry(0, 0)),
            ],
        );
        let split = table(
            0x7F,
            &["res/b-xxhdpi.png", "res/a-xxhdpi.png", "res/c-xxhdpi.png"],
            &["b", "a", "c"],
            &[
                spec(1, &[0x100, 0x100, 0x100]),
                typed(
                    480,
                    0,
                    3,
                    &words(&[0, 16, 32]),
                    &[entry(1, 1), entry(0, 0), entry(2, 2)].concat(),
                ),
            ],
        );
        (base, split)
    }

    /// What entry `index` holds, for every density that has it: its name and its string, as Android
    /// would look them up.
    pub(crate) fn lookup(data: &[u8], index: usize) -> Vec<(u16, String, String)> {
        let table = Table::parse(data).unwrap();
        let mut found = Vec::new();
        for (kind, chunk) in &table.chunks {
            if *kind != TYPE {
                continue;
            }
            let bytes = Bytes(chunk);
            let header = usize::from(bytes.u16(2).unwrap());
            let count = bytes.place(12).unwrap();
            let place = match bytes.u8(9).unwrap() {
                SPARSE => (0..count)
                    .map(|i| header + 4 * i)
                    .find(|at| usize::from(bytes.u16(*at).unwrap()) == index)
                    .map(|at| usize::from(bytes.u16(at + 2).unwrap()) * 4),
                OFFSET16 => Some(bytes.u16(header + 2 * index).unwrap())
                    .filter(|place| *place != u16::MAX)
                    .map(|place| usize::from(place) * 4),
                _ => Some(bytes.u32(header + 4 * index).unwrap())
                    .filter(|place| *place != u32::MAX)
                    .map(|place| place as usize),
            };
            let Some(place) = place else { continue };
            let entry = bytes.place(16).unwrap() + place;
            let about = bytes.u16(entry + 2).unwrap();
            let (key, string) = if about & COMPACT != 0 {
                (usize::from(bytes.u16(entry).unwrap()), entry + 4)
            } else if about & COMPLEX != 0 {
                (bytes.place(entry + 4).unwrap(), entry + 16 + 8)
            } else {
                (bytes.place(entry + 4).unwrap(), entry + 12)
            };
            found.push((
                bytes.u16(34).unwrap(),
                table.keys.string(key).unwrap(),
                table.strings.string(bytes.place(string).unwrap()).unwrap(),
            ));
        }
        found
    }

    fn at(density: u16, key: &str, text: &str) -> (u16, String, String) {
        (density, key.into(), text.into())
    }

    #[test]
    fn a_splits_resources_are_found_beside_bases() {
        let (base, split) = sample();
        let merged = merge(&base, &[split], None).unwrap();
        assert_eq!(
            lookup(&merged, 0),
            [at(160, "a", "res/a.png"), at(480, "a", "res/a-xxhdpi.png")]
        );
        assert_eq!(lookup(&merged, 1), [at(480, "b", "res/b-xxhdpi.png")]);
        assert_eq!(lookup(&merged, 2), [at(480, "c", "res/c-xxhdpi.png")]);
        let table = Table::parse(&merged).unwrap();
        let spec = Bytes(&table.chunks[0].1);
        assert_eq!(spec.u16(10).unwrap(), 2, "types of it");
        assert_eq!(spec.u32(16).unwrap(), 0x100, "they differ by density");
        assert_eq!(spec.u32(12).unwrap(), 3, "entries of it");
        for (_, chunk) in &table.chunks[1..] {
            assert_eq!(Bytes(chunk).u32(12).unwrap(), 3, "in every type of it");
        }
        // A name base did not have.
        assert_eq!(table.keys.len(), 3);
        assert_eq!(merge(&merged, &[], None).unwrap(), merged);
    }

    #[test]
    fn every_way_to_write_a_type_is_moved() {
        let (base, _) = sample();
        let split = table(
            0x7F,
            &["one", "two"],
            &["b"],
            &[
                spec(3, &[0, 0]),
                typed(320, SPARSE, 1, &halves(&[1, 0]), &entry(0, 0)),
                typed(480, OFFSET16, 2, &halves(&[u16::MAX, 0]), &compact(0, 1)),
                typed(640, 0, 2, &words(&[u32::MAX, 0]), &complex(0, 1)),
                // Both entries in one place.
                typed(240, 0, 2, &words(&[0, 0]), &entry(0, 1)),
            ],
        );
        let merged = merge(&base, &[split], None).unwrap();
        assert_eq!(
            lookup(&merged, 1),
            [
                at(320, "b", "one"),
                at(480, "b", "two"),
                at(640, "b", "two"),
                at(240, "b", "two")
            ]
        );
    }

    #[test]
    fn a_split_with_more_entries_makes_every_kind_of_type_longer() {
        let base = table(
            0x7F,
            &["one", "two"],
            &["a"],
            &[
                spec(4, &[1]),
                typed(160, 0, 1, &words(&[0]), &entry(0, 0)),
                typed(240, OFFSET16, 1, &halves(&[0, 0]), &compact(0, 1)),
                typed(320, SPARSE, 1, &halves(&[0, 0]), &entry(0, 0)),
            ],
        );
        let places = words(&[u32::MAX, u32::MAX, 0]);
        let split = table(
            0x7F,
            &["three"],
            &["c"],
            &[spec(1, &[0, 0, 2]), typed(480, 0, 3, &places, &entry(0, 0))],
        );
        let merged = merge(&base, &[split], None).unwrap();
        let first = [
            at(160, "a", "one"),
            at(240, "a", "two"),
            at(320, "a", "one"),
        ];
        assert_eq!(lookup(&merged, 0), first);
        assert_eq!(lookup(&merged, 1), []);
        assert_eq!(lookup(&merged, 2), [at(480, "c", "three")]);
        let table = Table::parse(&merged).unwrap();
        let spec = Bytes(&table.chunks[0].1);
        let flags = [16, 20, 24].map(|at| spec.u32(at).unwrap());
        assert_eq!((spec.u32(4).unwrap(), flags), (28, [1, 0, 2]));
    }

    #[test]
    fn the_package_gets_its_new_name() {
        let (base, _) = sample();
        let merged = merge(&base, &[], Some("dev.example")).unwrap();
        let name: Vec<u8> = halves(&"dev.example\0".encode_utf16().collect::<Vec<_>>());
        assert_eq!(Table::parse(&merged).unwrap().header[NAME..][..24], name);
        assert!(merge(&base, &[], Some(&"x".repeat(128))).is_err());
    }

    #[test]
    fn a_split_of_something_else_is_refused() {
        let (base, split) = sample();
        let other = table(0x7E, &[], &[], &[]);
        assert!(merge(&base, &[other], None).is_err());
        // More entries than it has room for.
        let mut more = spec(1, &[0, 0, 0]);
        put(&mut more, 12, 60_000).unwrap();
        let more = table(0x7F, &[], &[], &[more]);
        assert!(merge(&base, &[more], None).is_err());
        assert!(merge(b"no table", &[split], None).is_err());
    }

    #[test]
    fn damaged_tables_do_not_panic() {
        let (base, split) = sample();
        for whole in [&base, &split] {
            for at in 0..whole.len() {
                for bad in [0, 1, 0x7F, 0xFF] {
                    let mut bytes = whole.clone();
                    bytes[at] = bad;
                    let _ = merge(&base, &[bytes], None);
                }
                let _ = merge(&base, &[whole[..at].to_vec()], None);
            }
        }
    }
}
