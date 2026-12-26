//! The signing key (`key.rs`) in a file on this computer.
//!
//! Java 8 wrote Sun's own format, and a file may hold a kind of key that is not signed with here.
//! Such a keystore still works through `apksigner` (`sdk.rs`), which needs the Android SDK and Java.
//!
//! A keystore that can't be read is an error, never a reason to make another key.

use std::fs::{self, File};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

use anyhow::Context;

use crate::key::{Pair, new_keystore};
use crate::sdk::ApkSigner;
use crate::sign;

/// A keystore with one key is about 2 KB.
const MAX_KEYSTORE: u64 = 1 << 20;
/// How the files of Java 8 start (JKS, and JCEKS beside it).
const JAVA8_MAGIC: [&[u8]; 2] = [&[0xFE, 0xED, 0xFE, 0xED], &[0xCE, 0xCE, 0xCE, 0xCE]];

/// `~/.local/share/phoecord/android-signing.jks` (or the platform's equivalent): next to other
/// local app data, never inside the repository, because a signing key is not something to
/// commit even when it is this disposable.
pub fn default_path() -> anyhow::Result<PathBuf> {
    Ok(dirs::data_local_dir()
        .context("no local data directory on this platform")?
        .join("phoecord")
        .join("android-signing.jks"))
}

/// How the APKs are signed: by us, or by `apksigner` for a keystore we can't use ourselves.
pub enum Key {
    Ours(Box<Pair>),
    Sdk(ApkSigner),
}

impl Key {
    /// The key at `path`, and whether it had to be made.
    pub fn open_or_make(path: &Path) -> anyhow::Result<(Self, bool)> {
        // Not `exists`: it also says no when the file is there but can't be looked at.
        let there = path
            .try_exists()
            .with_context(|| format!("looking for the signing key {}", path.display()))?;
        if !there {
            make(path).with_context(|| format!("making a signing key at {}", path.display()))?;
        }
        let key =
            Self::open(path).with_context(|| format!("the signing key {}", path.display()))?;
        Ok((key, !there))
    }

    fn open(path: &Path) -> anyhow::Result<Self> {
        let mut bytes = Vec::new();
        File::open(path)?
            .take(MAX_KEYSTORE)
            .read_to_end(&mut bytes)?;
        if JAVA8_MAGIC.iter().any(|magic| bytes.starts_with(magic)) {
            return ApkSigner::find(path)
                .map(Self::Sdk)
                .context("it is in the old format of Java 8, which only apksigner can use");
        }
        match Pair::from_keystore(&bytes)? {
            Some(pair) => Ok(Self::Ours(Box::new(pair))),
            None => ApkSigner::find(path)
                .map(Self::Sdk)
                .context("it is of a kind that only apksigner can use"),
        }
    }

    /// Signs an aligned APK in place. `spare` is a path in the same folder tree that is free.
    pub fn sign(&self, apk: &Path, spare: &Path) -> anyhow::Result<()> {
        match self {
            Self::Ours(pair) => sign::sign(apk, pair),
            Self::Sdk(tool) => {
                fs::rename(apk, spare)?;
                tool.sign(spare, apk)?;
                fs::remove_file(spare)?;
                Ok(())
            }
        }
    }
}

/// Writes a new key, all of it or nothing, and never over a file that is there by now.
fn make(path: &Path) -> anyhow::Result<()> {
    let bytes = new_keystore()?;
    let dir = path.parent().context("not a file's path")?;
    let dir = if dir.as_os_str().is_empty() {
        Path::new(".")
    } else {
        dir
    };
    fs::create_dir_all(dir)?;
    // Only its owner can read it (on Windows by the folder it is in).
    let mut file = tempfile::NamedTempFile::new_in(dir)?;
    file.write_all(&bytes)?;
    file.as_file().sync_all()?;
    file.persist_noclobber(path)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_keystore_that_cannot_be_read_is_left_alone() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("key.jks");
        for bytes in [&b""[..], b"a key", &[0x30, 0x82, 0xFF, 0xFF]] {
            fs::write(&path, bytes).unwrap();
            let error = format!("{:#}", Key::open_or_make(&path).err().unwrap());
            assert!(error.contains("no other key was made"), "{error}");
            assert_eq!(fs::read(&path).unwrap(), bytes);
        }
    }

    #[test]
    fn a_key_is_made_once_and_never_over_a_file() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("new").join("key.jks");
        let (Key::Ours(first), true) = Key::open_or_make(&path).unwrap() else {
            panic!("not a new key of ours");
        };
        let (Key::Ours(second), false) = Key::open_or_make(&path).unwrap() else {
            panic!("not the same key");
        };
        assert_eq!(first.certificate(), second.certificate());

        let bytes = fs::read(&path).unwrap();
        assert!(make(&path).is_err());
        assert_eq!(fs::read(&path).unwrap(), bytes);
        // Nothing half-made is left beside it.
        assert_eq!(fs::read_dir(path.parent().unwrap()).unwrap().count(), 1);
    }
}
