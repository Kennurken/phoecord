//! Phase 5, 5.4.6: whether PhoeCord fits a build of Discord for Android, told from its APKs before
//! anything is installed.
//!
//! [`check`] looks for everything the loader looks for when Discord starts
//! (`phoecord-loader-android`, `start.rs`), in the same places and with the same code where there
//! is some, and for what the patcher changes. A build where something is missing starts without
//! PhoeCord, and the user is told nothing; here it is found while the old Discord is still there.
//!
//! That everything is there does not prove that it works. Which builds were seen working is in
//! `signatures/android-tried.txt` ([`was_tried`]).

#[cfg(any(test, feature = "fixtures"))]
pub mod fixtures;
#[cfg(test)]
mod tests;

use std::ffi::CStr;
use std::fs::File;
use std::io::{BufReader, Read};
use std::path::{Path, PathBuf};

use anyhow::Context;
use phoecord_android_bridge::needs::{self, Method};
use phoecord_android_bridge::{Names, class_methods, view_names};
use phoecord_android_ui::Screens;
use zip::ZipArchive;

const TRIED: &str = include_str!("../../../signatures/android-tried.txt");
/// Where the libraries of a 64-bit ARM phone are in an APK.
const LIBRARIES: &str = "lib/arm64-v8a";
/// The host library is about 10 MB.
const MAX_LIBRARY: u64 = 1 << 30;

/// One thing the loader needs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Part {
    /// What it is, for us.
    pub name: &'static str,
    /// Only the settings page needs it: without it plugins work and are switched by a command.
    pub only_page: bool,
    /// Why it is not there, or not as we know it.
    pub wrong: Option<String>,
}

/// What [`check`] found.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Check {
    pub parts: Vec<Part>,
}

impl Check {
    /// PhoeCord starts in this Discord.
    pub fn fits(&self) -> bool {
        self.missing().next().is_none()
    }

    /// Its settings page is there too.
    pub fn has_page(&self) -> bool {
        self.fits() && self.parts.iter().all(|part| part.wrong.is_none())
    }

    /// Why it does not fit, in words for us.
    pub fn missing(&self) -> impl Iterator<Item = &str> {
        let needed = self.parts.iter().filter(|part| !part.only_page);
        needed.filter_map(|part| part.wrong.as_deref())
    }
}

/// Looks through the APKs of one installed Discord, `base` among them.
pub fn check(base: &Path, apks: &[PathBuf]) -> Check {
    let mut parts = Vec::new();
    let mut part = |name, only_page, result: anyhow::Result<()>| {
        parts.push(Part {
            name,
            only_page,
            wrong: result.err().map(|error| format!("{error:#}")),
        });
    };
    part(
        "Discord's library, which loads ours",
        false,
        phoecord_android_patcher::check(apks),
    );
    part("the table of names", false, Names::from_apk(base).map(drop));
    part(
        "GuestHost",
        false,
        has_methods(
            base,
            needs::GUEST_HOST,
            &[needs::INVOKE, needs::TURN_FAILED],
        ),
    );
    part(
        "WasmRuntime",
        false,
        has_methods(
            base,
            needs::WASM_RUNTIME,
            &[needs::DISPATCH, needs::DESTROY],
        ),
    );
    part(
        "the host library",
        false,
        has_exports(apks, &[needs::DISPATCH_EXPORT, needs::DESTROY_EXPORT]),
    );
    part(
        "the table of views",
        true,
        view_names(base)
            .and_then(|names| {
                Screens::default()
                    .set_names(&names)
                    .map_err(anyhow::Error::msg)
            })
            .context("the table of views"),
    );
    part(
        "GuestHost's drawing",
        true,
        has_methods(base, needs::GUEST_HOST, &[needs::APPLY_OPS]),
    );
    Check { parts }
}

/// Whether PhoeCord was seen working on this version, given as an APK names it: `359.24 - Stable`.
/// Another channel's build of the same number is another build.
pub fn was_tried(version_name: &str) -> bool {
    is_in(TRIED, version_name)
}

fn is_in(list: &str, version_name: &str) -> bool {
    let version = version_name.trim();
    let version = version.strip_suffix(" - Stable").unwrap_or(version);
    list.lines()
        .filter_map(|line| line.split('#').next())
        .map(str::trim)
        .any(|tried| !tried.is_empty() && tried == version)
}

fn has_methods(base: &Path, class: &CStr, wanted: &[Method]) -> anyhow::Result<()> {
    let class = class.to_string_lossy();
    let has = class_methods(base, &class)?.with_context(|| format!("no class {class}"))?;
    let missing: Vec<String> = wanted
        .iter()
        .map(|(name, signature)| [name.to_string_lossy(), signature.to_string_lossy()].concat())
        .filter(|method| !has.contains(method))
        .collect();
    anyhow::ensure!(missing.is_empty(), "{class} has no {}", missing.join(", "));
    Ok(())
}

/// Looks for the names of the exports anywhere in the library, each as a whole string: a stripped
/// library need not have the headers that say where its table of names is.
fn has_exports(apks: &[PathBuf], wanted: &[&CStr]) -> anyhow::Result<()> {
    let library = needs::HOST_LIBRARY;
    let bytes = read_library(apks, library)?.with_context(|| format!("no {library}"))?;
    let missing: Vec<_> = wanted
        .iter()
        .filter(|name| {
            let whole = [&[0], name.to_bytes_with_nul()].concat();
            memchr::memmem::find(&bytes, &whole).is_none()
        })
        .map(|name| name.to_string_lossy())
        .collect();
    anyhow::ensure!(
        missing.is_empty(),
        "{library} has no {}",
        missing.join(", ")
    );
    Ok(())
}

fn read_library(apks: &[PathBuf], name: &str) -> anyhow::Result<Option<Vec<u8>>> {
    let entry = format!("{LIBRARIES}/{name}");
    for path in apks {
        let read = || -> anyhow::Result<Option<Vec<u8>>> {
            let mut apk = ZipArchive::new(BufReader::new(File::open(path)?))?;
            let Some(index) = apk.index_for_name(&entry) else {
                return Ok(None);
            };
            let mut bytes = Vec::new();
            let library = apk.by_index(index)?;
            library.take(MAX_LIBRARY).read_to_end(&mut bytes)?;
            Ok(Some(bytes))
        };
        if let Some(bytes) = read().with_context(|| format!("reading {name}"))? {
            return Ok(Some(bytes));
        }
    }
    Ok(None)
}
