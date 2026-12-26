//! `base.apk` and its splits as one APK with our loader, for where splits can't be installed: a
//! phone's browser downloads one file, and the phone installs that.
//!
//! Inputs are anything that can be read and sought, and the result comes in parts (`zip_out.rs`),
//! so neither has to be in memory: only the manifest, the tables of resources and the lists of
//! entries are.
//!
//! Every input has to be Discord's own, unchanged ([`Checked`]). There is no way to get anything
//! else in here.

use std::collections::HashMap;
use std::io::{Read, Seek};
use std::ops::Range;
use std::{fmt, iter};

use anyhow::{Context, bail, ensure};
use object::read::ReadCache;
use zip::{CompressionMethod, ZipArchive};

use crate::edit::{self, Rename};
use crate::key::Pair;
use crate::original::{self, Original, Unfit};
use crate::zip_out::{About, Writer, each_piece};
use crate::{
    ADDED_ENTRY, DISCORD_CERTIFICATE, INJECTED, REPLACED, TARGET_ENTRY, apk, arsc, needed,
};

pub use crate::zip_out::Part;

/// The package name of a Discord beside the normal one. In our own domain: the name of a package
/// is claimed by who owns it (Android's developer verification), and `com.discord` is Discord's.
/// Written only here. After a release another name is another app to Android, with a new sign-in.
pub const BESIDE_PACKAGE: &str = "dev.phoecord.discord";
/// Its name on the phone.
pub const BESIDE_LABEL: &str = "PhoeCord";

const RESOURCES: &str = "resources.arsc";
/// Discord's is some MB.
const MAX_RESOURCES: u64 = 256 << 20;
/// `classes*.dex` (5.1.5): no `classes.dex` of a real build has been over 11 MB.
const MAX_DEX: u64 = 128 << 20;
/// In a bundle. One with every split of Discord's has some 60, and a quarter of a GB.
pub(crate) const MAX_APKS: usize = 256;
const MAX_UNPACKED: u64 = 2 << 30;
const ARM64: &str = "config.arm64_v8a";
const OTHER_PROCESSORS: [&str; 6] = [
    "config.armeabi",
    "config.armeabi_v7a",
    "config.x86",
    "config.x86_64",
    "config.mips",
    "config.mips64",
];
const DENSITIES: [&str; 7] = [
    "config.ldpi",
    "config.mdpi",
    "config.tvdpi",
    "config.hdpi",
    "config.xhdpi",
    "config.xxhdpi",
    "config.xxxhdpi",
];

/// Where the one APK goes on the phone.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Way {
    /// Under a name of its own: the normal Discord stays.
    Beside,
    /// As `com.discord`: the normal one has to be uninstalled first.
    Instead,
}

/// Why a file is not taken.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Refused {
    Unfit(Unfit),
    /// A good signature, but not Discord's.
    Stranger,
}

impl fmt::Display for Refused {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Unfit(unfit) => unfit.fmt(f),
            Self::Stranger => f.write_str("not signed by Discord"),
        }
    }
}

impl std::error::Error for Refused {}

/// One of Discord's own APKs, with every byte checked.
#[derive(Debug)]
pub struct Checked<R> {
    file: R,
    about: Original,
}

impl<R: Read + Seek> Checked<R> {
    /// Reads all of the file and checks it against Discord's certificate.
    pub fn new(file: R) -> Result<Self, Refused> {
        Self::signed_by(file, DISCORD_CERTIFICATE)
    }

    /// For made-up APKs: the certificate they are signed with instead of Discord's, as SHA-256 in
    /// hex.
    #[cfg(any(test, feature = "fixtures"))]
    pub fn made_up(file: R, certificate: &str) -> Result<Self, Refused> {
        Self::signed_by(file, certificate)
    }

    fn signed_by(mut file: R, discord: &str) -> Result<Self, Refused> {
        let about = original::read(&mut file, discord).map_err(Refused::Unfit)?;
        let name: String = about
            .certificate
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect();
        if name != discord || about.doubt.is_some() {
            return Err(Refused::Stranger);
        }
        Ok(Self { file, about })
    }

    pub fn about(&self) -> &Original {
        &self.about
    }
}

/// What is wrong with several APKs of Discord's together.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Lack {
    Base,
    /// The split with the library for 64-bit ARM.
    Library,
    /// A split with the pictures for some density.
    Density,
    /// They are not of one version.
    Versions,
    /// A split this patcher does not know.
    Unknown(String),
}

impl fmt::Display for Lack {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Base => f.write_str("base.apk is missing"),
            Self::Library => write!(f, "{ARM64} is missing"),
            Self::Density => {
                f.write_str("the split for the screen is missing, such as config.xxhdpi")
            }
            Self::Versions => f.write_str("the files are of different versions of Discord"),
            Self::Unknown(split) => write!(f, "a split PhoeCord does not know: {split}"),
        }
    }
}

impl std::error::Error for Lack {}

/// Which of the APKs are what, by their numbers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Sorted {
    base: usize,
    library: usize,
    /// Density and language.
    others: Vec<usize>,
}

/// Tells several APKs apart by what they say about themselves, and whether they are enough. One
/// that is there twice counts once; those for other processors are left out.
pub fn sort<'a>(abouts: impl IntoIterator<Item = &'a Original>) -> Result<Sorted, Lack> {
    let (mut base, mut library, mut density) = (None, None, false);
    let mut seen: HashMap<Option<&str>, usize> = HashMap::new();
    let mut others = Vec::new();
    let mut version = None;
    for (index, about) in abouts.into_iter().enumerate() {
        if *version.get_or_insert(about.version_code) != about.version_code {
            return Err(Lack::Versions);
        }
        let split = about.split.as_deref();
        if seen.insert(split, index).is_some() {
            continue;
        }
        match split {
            None => base = Some(index),
            Some(ARM64) if about.has_library => library = Some(index),
            Some(ARM64) => return Err(Lack::Library),
            Some(split) if OTHER_PROCESSORS.contains(&split) => {}
            Some(split) if split.starts_with("config.") => {
                density |= DENSITIES.contains(&split);
                others.push(index);
            }
            Some(split) => return Err(Lack::Unknown(split.to_owned())),
        }
    }
    let sorted = Sorted {
        base: base.ok_or(Lack::Base)?,
        library: library.ok_or(Lack::Library)?,
        others,
    };
    if !density {
        return Err(Lack::Density);
    }
    Ok(sorted)
}

/// An entry of an input, with its bytes as a range of it.
struct Entry {
    name: String,
    method: CompressionMethod,
    crc: u32,
    size: u64,
    range: Range<u64>,
}

fn entries<R: Read + Seek>(file: &mut R) -> anyhow::Result<Vec<Entry>> {
    let mut archive: ZipArchive<_> = apk::open(file)?;
    let mut entries = Vec::with_capacity(archive.len());
    for index in 0..archive.len() {
        let entry = archive.by_index_raw(index)?;
        let name = entry.name()?.into_owned();
        if entry.is_dir() || apk::is_signature_file(&name) {
            continue;
        }
        let start = entry.data_start().context("an entry without a place")?;
        entries.push(Entry {
            name,
            method: entry.compression(),
            crc: entry.crc32(),
            size: entry.size(),
            range: start..start + entry.compressed_size(),
        });
    }
    Ok(entries)
}

/// The unpacked bytes of an entry, if it is there.
fn read<R: Read + Seek>(file: &mut R, name: &str, most: u64) -> anyhow::Result<Option<Vec<u8>>> {
    let mut archive = apk::open(file)?;
    let Some(index) = archive.index_for_name(name) else {
        return Ok(None);
    };
    let entry = archive.by_index(index)?;
    ensure!(entry.size() <= most, "{name} is too large");
    let mut bytes = Vec::with_capacity(entry.size() as usize);
    entry
        .take(most)
        .read_to_end(&mut bytes)
        .with_context(|| format!("reading {name}"))?;
    Ok(Some(bytes))
}

/// `classes.dex`, `classes2.dex`, `classes3.dex`, … (5.1.5): every one of a multidex build's dex
/// files, by Android's own naming.
fn is_classes_dex(name: &str) -> bool {
    name.strip_prefix("classes")
        .and_then(|rest| rest.strip_suffix(".dex"))
        .is_some_and(|rest| rest.is_empty() || rest.bytes().all(|b| b.is_ascii_digit()))
}

/// Writes the one APK: `emit` gets its parts from first to last, where [`Part::Copy`] counts the
/// inputs in the order of `apks`.
pub fn merge<R: Read + Seek>(
    apks: &mut [Checked<R>],
    loader: &[u8],
    way: Way,
    pair: &Pair,
    emit: impl FnMut(Part) -> anyhow::Result<()>,
) -> anyhow::Result<()> {
    apk::check_loader(loader)?;
    let sorted = sort(apks.iter().map(Checked::about))?;
    let rename = match way {
        Way::Instead => None,
        Way::Beside => Some(Rename {
            package: BESIDE_PACKAGE,
            label: BESIDE_LABEL,
        }),
    };
    let base = &mut apks[sorted.base].file;
    let manifest = read(base, apk::MANIFEST, apk::MAX_MANIFEST)?.context("no manifest")?;
    let manifest =
        edit::one_apk(&manifest, rename).with_context(|| format!("changing {}", apk::MANIFEST))?;
    let resources = resources(apks, &sorted, rename.map(|rename| rename.package))
        .with_context(|| format!("putting {RESOURCES} together"))?;

    let mut writer = Writer::new(pair, emit);
    // First things first, as in any APK: Android looks for the manifest at each start.
    writer.stored(apk::MANIFEST, manifest)?;
    writer.stored(RESOURCES, resources)?;
    let mut names = HashMap::new();
    let order = iter::once(sorted.base)
        .chain([sorted.library])
        .chain(sorted.others.iter().copied());
    for input in order {
        let file = &mut apks[input].file;
        for entry in entries(file)? {
            if matches!(&*entry.name, apk::MANIFEST | RESOURCES) {
                continue;
            }
            // Splits do not share files, but if they did, only the same one could be left out.
            if let Some(crc) = names.insert(entry.name.clone(), entry.crc) {
                ensure!(crc == entry.crc, "{} is there twice", entry.name);
                continue;
            }
            if entry.name == TARGET_ENTRY {
                library(&mut writer, input, file, &entry)?;
                writer.stored(ADDED_ENTRY, loader.to_vec())?;
                continue;
            }
            // Phoenix without Nitro (5.1.5): not every build has the one method this patches,
            // the same as a locator in `phoecord-sigs` may miss on one; left alone either way,
            // the generic path below takes it through unchanged.
            if is_classes_dex(&entry.name) {
                let mut dex = read(file, &entry.name, MAX_DEX)?.context("just listed")?;
                if dex.starts_with(b"dex\n") && crate::dex::force_phoenix(&mut dex)? {
                    writer.stored(&entry.name, dex)?;
                    continue;
                }
            }
            let deflated = match entry.method {
                CompressionMethod::Stored => false,
                CompressionMethod::Deflated => true,
                other => bail!("{} is packed in a way no APK has: {other}", entry.name),
            };
            writer.entry(&About {
                name: &entry.name,
                deflated,
                crc: entry.crc,
                packed: entry.range.end - entry.range.start,
                size: entry.size,
            })?;
            writer.copy(input, file, entry.range)?;
        }
    }
    ensure!(
        names.contains_key(TARGET_ENTRY),
        "{TARGET_ENTRY} is missing"
    );
    writer.finish()
}

/// `libapp.so` with our loader's name in place of `liblog.so`: 9 bytes among 100 MB, which stay
/// where they are.
fn library<R: Read + Seek, F: FnMut(Part) -> anyhow::Result<()>>(
    writer: &mut Writer<'_, F>,
    input: usize,
    file: &mut R,
    entry: &Entry,
) -> anyhow::Result<()> {
    ensure!(
        entry.method == CompressionMethod::Stored,
        "{TARGET_ENTRY} is compressed, which Discord's is not"
    );
    let at = {
        let cache = ReadCache::new(&mut *file);
        let range = cache.range(entry.range.start, entry.size);
        needed::locate(range, REPLACED)
            .with_context(|| format!("{TARGET_ENTRY} is not one this patcher knows"))?
    };
    let at = entry.range.start + at;
    let after = at + INJECTED.len() as u64;
    ensure!(after <= entry.range.end, "{TARGET_ENTRY} is cut short");

    let mut crc = crc32fast::Hasher::new();
    let mut add = |piece: &[u8]| {
        crc.update(piece);
        Ok(())
    };
    each_piece(file, entry.range.start..at, &mut add)?;
    add(INJECTED.as_bytes())?;
    each_piece(file, after..entry.range.end, &mut add)?;
    writer.entry(&About {
        name: TARGET_ENTRY,
        deflated: false,
        crc: crc.finalize(),
        packed: entry.size,
        size: entry.size,
    })?;
    writer.copy(input, file, entry.range.start..at)?;
    writer.bytes(INJECTED.into())?;
    writer.copy(input, file, after..entry.range.end)
}

fn resources<R: Read + Seek>(
    apks: &mut [Checked<R>],
    sorted: &Sorted,
    package: Option<&str>,
) -> anyhow::Result<Vec<u8>> {
    let base = read(&mut apks[sorted.base].file, RESOURCES, MAX_RESOURCES)?;
    let base = base.context("base.apk has none")?;
    let mut splits = Vec::new();
    for &index in &sorted.others {
        splits.extend(read(&mut apks[index].file, RESOURCES, MAX_RESOURCES)?);
    }
    arsc::merge(&base, &splits, package)
}

/// What [`unpack`] says of a bundle with more in it than any Discord has.
#[derive(Debug)]
pub struct TooLarge;

impl fmt::Display for TooLarge {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "more than {MAX_APKS} APKs, or more than {} GB of them",
            MAX_UNPACKED >> 30
        )
    }
}

impl std::error::Error for TooLarge {}

/// The APKs in a bundle such as `.apks`, `.xapk` or `.apkm`: a zip file with APKs in it. `each` gets
/// the number of an APK and a piece of it, from first to last. False for what is no bundle, and
/// [`TooLarge`] before more is unpacked than a phone should have to hold.
pub fn unpack<R: Read + Seek>(
    file: &mut R,
    each: impl FnMut(usize, Part) -> anyhow::Result<()>,
) -> anyhow::Result<bool> {
    unpack_at_most(MAX_UNPACKED, file, each)
}

pub(crate) fn unpack_at_most<R: Read + Seek>(
    most: u64,
    file: &mut R,
    mut each: impl FnMut(usize, Part) -> anyhow::Result<()>,
) -> anyhow::Result<bool> {
    let mut archive = apk::open(file)?;
    if archive.index_for_name(apk::MANIFEST).is_some() {
        return Ok(false);
    }
    let (mut count, mut unpacked) = (0, 0);
    // What is really there counts, not what the file says of itself.
    let mut add = |bytes: u64| -> anyhow::Result<()> {
        unpacked += bytes;
        ensure!(unpacked <= most, TooLarge);
        Ok(())
    };
    for index in 0..archive.len() {
        let mut entry = archive.by_index(index)?;
        if entry.is_dir() || !entry.name()?.to_ascii_lowercase().ends_with(".apk") {
            continue;
        }
        ensure!(count < MAX_APKS, TooLarge);
        if entry.compression() == CompressionMethod::Stored {
            let start = entry.data_start().context("an entry without a place")?;
            let range = start..start + entry.compressed_size();
            add(entry.compressed_size())?;
            each(count, Part::Copy { input: 0, range })?;
        } else {
            loop {
                let mut piece = Vec::new();
                (&mut entry).take(4 << 20).read_to_end(&mut piece)?;
                if piece.is_empty() {
                    break;
                }
                add(piece.len() as u64)?;
                each(count, Part::Bytes(piece))?;
            }
        }
        count += 1;
    }
    Ok(count > 0)
}
