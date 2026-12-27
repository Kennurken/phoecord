//! Patching with files and folders, for the command line and the desktop installer: one APK in, one
//! APK out, all signed with the key in a file.
//!
//! A compressed entry is copied raw, the way Discord shipped it; a stored one is written anew where
//! Android wants it: libraries on 16 KB pages, which it maps straight from the APK, everything else
//! on 4 bytes.
//!
//! The results are built in a folder of their own inside the output folder and moved out of it
//! only when every one of them is signed and checked.

use std::ffi::OsStr;
use std::fs::{self, File};
use std::io::{self, BufReader, BufWriter, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};

use anyhow::{Context, bail, ensure};
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipArchive, ZipWriter};

use crate::keyfile::Key;
use crate::one::{self, Checked, Part, Way};
use crate::{ADDED_ENTRY, INJECTED, REPLACED, TARGET_ENTRY, apk, dex, inputs, needed};

/// `libapp.so` is about 100 MB.
const MAX_LIBRARY: u64 = 1 << 30;

/// What to patch, with what, and where the results go.
#[derive(Debug, Clone, Copy)]
pub struct Job<'a> {
    /// `base.apk` and every split of one installed Discord, as they came from the phone.
    pub apks: &'a [PathBuf],
    /// The bytes of `libpcl.so`.
    pub loader: &'a [u8],
    /// The signing key's file; made if there is none. Usually [`default_keystore`]. Every later
    /// patch needs the same one, or Android does not take the result as an update.
    pub keystore: &'a Path,
    /// The folder for the results, each under its input's file name. Made if missing; the
    /// results of an earlier run are replaced.
    pub out: &'a Path,
}

/// What has just been done, for whoever shows it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum Progress<'a> {
    /// There was no signing key at this path; there is one now.
    KeyMade(&'a Path),
    /// One APK is patched, aligned and signed: `done` of `total`.
    Signed {
        name: &'a OsStr,
        done: usize,
        total: usize,
    },
    /// `force_phoenix_in_apk` (5.1.5): whether some `classes*.dex` of this build has
    /// `PhoenixLaunch`'s reader of `launch_client` and was patched to answer `"phoenix"` on its own. `false`
    /// never stops the job; the native patch installs either way.
    PhoenixForced { found: bool },
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct Patched {
    /// The results, in the order of the inputs. Android installs them only all together.
    pub apks: Vec<PathBuf>,
    /// The key is new, so no copy on any phone can be updated with these results: the Discord
    /// that is there has to be uninstalled first.
    pub new_key: bool,
}

/// Whether [`patch`] knows what to change in these APKs, all of one Discord. Writes nothing.
pub fn check(apks: &[PathBuf]) -> anyhow::Result<()> {
    target(apks).map(drop)
}

/// Which APK gets the loader, and its library, changed already.
fn target(apks: &[PathBuf]) -> anyhow::Result<(usize, Vec<u8>)> {
    let holds = apks
        .iter()
        .map(|path| check_file(path).with_context(|| path.display().to_string()))
        .collect::<anyhow::Result<Vec<_>>>()?;
    let target = inputs::only_target(apks, &holds, TARGET_ENTRY)?;
    let mut libapp = read_stored(&apks[target], TARGET_ENTRY)?;
    needed::rename(&mut libapp, REPLACED, INJECTED)
        .with_context(|| format!("{TARGET_ENTRY} is not one this patcher knows"))?;
    Ok((target, libapp))
}

/// No `classes*.dex` of a real build has been over 11 MB.
const MAX_DEX: u64 = 128 << 20;

/// Which APK's `classes*.dex` has `PhoenixLaunch`'s reader of `launch_client` (5.1.5): its index in `apks`,
/// the entry's name, and its patched bytes. `None`: no APK of this build has it, or none of its
/// `classes*.dex` happens to be `dex::force_phoenix`'s to patch; the caller still installs the
/// native patch, this never stops the job.
pub(crate) fn force_phoenix(apks: &[PathBuf]) -> anyhow::Result<Option<(usize, String, Vec<u8>)>> {
    for (i, apk) in apks.iter().enumerate() {
        let mut archive = open(apk).with_context(|| apk.display().to_string())?;
        for number in 1.. {
            let name = match number {
                1 => "classes.dex".to_string(),
                n => format!("classes{n}.dex"),
            };
            let Some(index) = archive.index_for_name(&name) else {
                break;
            };
            let mut entry = archive.by_index(index)?;
            ensure!(
                entry.size() <= MAX_DEX,
                "{name} is too large: {} bytes",
                entry.size()
            );
            let mut bytes = Vec::with_capacity(entry.size() as usize);
            entry
                .by_ref()
                .take(MAX_DEX)
                .read_to_end(&mut bytes)
                .with_context(|| format!("{name} cannot be unpacked"))?;
            drop(entry);
            if bytes.starts_with(b"dex\n") && dex::force_phoenix(&mut bytes)? {
                return Ok(Some((i, name, bytes)));
            }
        }
    }
    Ok(None)
}

/// Patches, aligns and signs one Discord. On an error the output folder holds no new result.
pub fn patch(job: &Job<'_>, mut progress: impl FnMut(Progress<'_>)) -> anyhow::Result<Patched> {
    // Everything that can be wrong with the inputs is found before anything is written.
    let names = inputs::file_names(job.apks)?;
    let outputs: Vec<PathBuf> = names.iter().map(|name| job.out.join(name)).collect();
    let mut read: Vec<&Path> = job.apks.iter().map(PathBuf::as_path).collect();
    read.push(job.keystore);
    inputs::refuse_overwrite(&outputs, &read)?;
    apk::check_loader(job.loader)?;
    let (target, libapp) = target(job.apks)?;
    let dex = force_phoenix(job.apks)?;
    progress(Progress::PhoenixForced {
        found: dex.is_some(),
    });

    let (key, new_key) = Key::open_or_make(job.keystore)?;
    if new_key {
        progress(Progress::KeyMade(job.keystore));
    }

    // Inside the output folder, so that moving the results out is a rename on one disk. Removed
    // with whatever is left in it, also when a step fails.
    fs::create_dir_all(job.out).with_context(|| format!("making {}", job.out.display()))?;
    let work = tempfile::Builder::new()
        .prefix(".unfinished-")
        .tempdir_in(job.out)
        .with_context(|| format!("making a folder in {}", job.out.display()))?;
    // Apart from the file made beside it, so that an input may have any name.
    let signed = work.path().join("signed");
    fs::create_dir(&signed)?;
    for (i, (from, name)) in job.apks.iter().zip(&names).enumerate() {
        let to = signed.join(name);
        let mut replace = Vec::new();
        if i == target {
            replace.push((TARGET_ENTRY, libapp.as_slice()));
        }
        if let Some((dex_i, dex_entry, dex_bytes)) = &dex
            && *dex_i == i
        {
            replace.push((dex_entry.as_str(), dex_bytes.as_slice()));
        }
        let patch = (!replace.is_empty()).then(|| Patch {
            replace: &replace,
            added: (i == target).then_some((ADDED_ENTRY, job.loader)),
        });
        rebuild(from, &to, patch.as_ref())
            .with_context(|| format!("rebuilding {}", name.display()))?;
        key.sign(&to, &work.path().join("unsigned"))
            .and_then(|()| check_alignment(&to))
            .with_context(|| format!("signing {}", name.display()))?;
        progress(Progress::Signed {
            name,
            done: i + 1,
            total: names.len(),
        });
    }

    // The results of an earlier run go first: if a move fails, the set is short, never mixed.
    for output in &outputs {
        if output.exists() {
            fs::remove_file(output).with_context(|| format!("replacing {}", output.display()))?;
        }
    }
    for (name, output) in names.iter().zip(&outputs) {
        fs::rename(signed.join(name), output)
            .with_context(|| format!("writing {}", output.display()))?;
    }
    Ok(Patched {
        apks: outputs,
        new_key,
    })
}

/// Makes one APK of them all at `job.out`, which is then a file: what the page on our site does,
/// for trying it without a browser. Only Discord's own files are taken.
pub fn patch_one(job: &Job<'_>, way: Way) -> anyhow::Result<()> {
    let mut read: Vec<&Path> = job.apks.iter().map(PathBuf::as_path).collect();
    read.push(job.keystore);
    inputs::refuse_overwrite(&[job.out.to_owned()], &read)?;
    let open = |path: &PathBuf| -> anyhow::Result<_> {
        Ok(Checked::new(BufReader::new(File::open(path)?))?)
    };
    let mut apks = job
        .apks
        .iter()
        .map(|path| open(path).with_context(|| path.display().to_string()))
        .collect::<anyhow::Result<Vec<_>>>()?;
    let mut inputs = job
        .apks
        .iter()
        .map(File::open)
        .collect::<io::Result<Vec<_>>>()?;
    let Key::Ours(pair) = Key::open_or_make(job.keystore)?.0 else {
        bail!("this key is one that only apksigner can use");
    };
    // Beside its place until it is whole.
    let dir = job.out.parent().filter(|dir| !dir.as_os_str().is_empty());
    let mut file = tempfile::NamedTempFile::new_in(dir.unwrap_or(Path::new(".")))?;
    let mut to = BufWriter::new(&mut file);
    one::merge(&mut apks, job.loader, way, &pair, |part| {
        match part {
            Part::Copy { input, range } => {
                let from = &mut inputs[input];
                from.seek(SeekFrom::Start(range.start))?;
                io::copy(&mut from.take(range.end - range.start), &mut to)?;
            }
            Part::Bytes(bytes) => to.write_all(&bytes)?,
        }
        Ok(())
    })?;
    to.flush()?;
    drop(to);
    file.persist(job.out)
        .with_context(|| format!("writing {}", job.out.display()))?;
    Ok(())
}

/// What goes into one APK of the job: entries replaced by name, and at most one new entry added
/// at the end. `libapp.so`'s rename and `classes*.dex`'s patch (5.1.5, optional) may land in the
/// same APK of a build or in two different ones; each is one entry of `replace`.
pub(crate) struct Patch<'a> {
    /// Entries whose bytes are replaced, each matched by exact name.
    replace: &'a [(&'a str, &'a [u8])],
    /// The entry added at the end, and its bytes; `None` for an APK that gets no new entry.
    added: Option<(&'a str, &'a [u8])>,
}

fn open(apk: &Path) -> anyhow::Result<ZipArchive<BufReader<File>>> {
    let file = File::open(apk).with_context(|| format!("opening {}", apk.display()))?;
    apk::open(BufReader::new(file))
}

/// Whether this APK, which has to be one of Discord's and not patched yet, holds the library to
/// patch.
pub(crate) fn check_file(path: &Path) -> anyhow::Result<bool> {
    let mut archive = open(path)?;
    apk::check_entries(&mut archive)?;
    ensure!(
        apk::names_package(&apk::manifest(&mut archive)?, apk::PACKAGE),
        "not an APK of Discord ({})",
        apk::PACKAGE
    );
    ensure!(
        archive.index_for_name(ADDED_ENTRY).is_none(),
        "already patched with PhoeCord; take the APKs of the original Discord"
    );
    Ok(archive.index_for_name(TARGET_ENTRY).is_some())
}

/// The bytes of an entry that has to be stored uncompressed.
pub(crate) fn read_stored(apk: &Path, entry: &str) -> anyhow::Result<Vec<u8>> {
    let mut archive = open(apk)?;
    let index = archive
        .index_for_name(entry)
        .with_context(|| format!("{entry} not in {}", apk.display()))?;
    let mut found = archive.by_index(index)?;
    ensure!(
        found.compression() == CompressionMethod::Stored,
        "{entry} is compressed in {}; expected Discord's usual uncompressed native libraries \
         (extractNativeLibs=false)",
        apk.display()
    );
    ensure!(found.size() <= MAX_LIBRARY, "{entry} is too large");
    let mut bytes = Vec::new();
    found
        .read_to_end(&mut bytes)
        .with_context(|| format!("reading {entry} from {}", apk.display()))?;
    Ok(bytes)
}

/// Copies `from` to `to` without the old signature, applying `patch` on the way if there is one.
/// The result is aligned but not signed yet. Folders, which an APK does not need, are left out.
pub(crate) fn rebuild(from: &Path, to: &Path, patch: Option<&Patch<'_>>) -> anyhow::Result<()> {
    let mut archive = open(from)?;
    let file = File::create_new(to).with_context(|| format!("writing {}", to.display()))?;
    let mut writer = ZipWriter::new(BufWriter::new(file));
    let new = SimpleFileOptions::default().compression_method(CompressionMethod::Stored);
    let aligned = |options: SimpleFileOptions, name: &str| {
        options.with_android_alignment(apk::alignment(name))
    };
    for i in 0..archive.len() {
        let entry = archive.by_index_raw(i)?;
        let name = entry.name()?.into_owned();
        if entry.is_dir() || apk::is_signature_file(&name) {
            continue;
        }
        let replaced = patch.and_then(|patch| patch.replace.iter().find(|(n, _)| *n == name));
        if let Some((_, bytes)) = replaced {
            writer.start_file(&name, aligned(new, &name))?;
            writer.write_all(bytes)?;
        } else if entry.compression() == CompressionMethod::Stored {
            let options = aligned(entry.options(), &name);
            drop(entry);
            writer.start_file(&name, options)?;
            // Not raw, so that its checksum is checked.
            io::copy(&mut archive.by_index(i)?, &mut writer)
                .with_context(|| format!("copying {name}"))?;
        } else {
            writer.raw_copy_file(entry)?;
        }
    }
    if let Some((added_name, added_bytes)) = patch.and_then(|patch| patch.added) {
        writer.start_file(added_name, aligned(new, added_name))?;
        writer.write_all(added_bytes)?;
    }
    writer.finish()?.flush()?;
    Ok(())
}

/// Checks a finished APK, whoever signed it: an old `apksigner` lays the entries out again and
/// knows only 4 KB pages.
fn check_alignment(apk: &Path) -> anyhow::Result<()> {
    let mut archive = open(apk)?;
    for i in 0..archive.len() {
        let entry = archive.by_index(i)?;
        if entry.compression() != CompressionMethod::Stored {
            continue;
        }
        let name = entry.name()?;
        let start = entry.data_start().context("an entry without a place")?;
        ensure!(
            start % u64::from(apk::alignment(&name)) == 0,
            "{name} is not aligned in the signed APK"
        );
    }
    Ok(())
}
