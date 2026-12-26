//! `phoecord-android-check <folder or APKs>`: what [`phoecord_android_check::check`] says about one
//! Discord, as text for the issue of a new build. Ends with 0 when PhoeCord fits, with 1 when it does
//! not, and with 2 when that can't be told.

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::{env, fs};

use anyhow::{Context, bail, ensure};
use phoecord_android_check::{Check, check, was_tried};
use phoecord_android_patcher::{DISCORD_CERTIFICATE, Original, inspect};

const USAGE: &str = "usage: phoecord-android-check <folder with Discord's APKs>, or \
                     <base.apk> <split.apk>...";

fn main() -> ExitCode {
    match run(env::args_os().skip(1).collect()) {
        Ok((fits, report)) => {
            print!("{report}");
            ExitCode::from(u8::from(!fits))
        }
        Err(error) => {
            eprintln!("error: {error:#}");
            ExitCode::from(2)
        }
    }
}

fn run(args: Vec<OsString>) -> anyhow::Result<(bool, String)> {
    let apks = apks(args)?;
    let discord = Discord::read(&apks)?;
    let check = check(&discord.base, &apks);
    let name = &discord.version_name;
    Ok((check.fits(), report(&discord, &check, was_tried(name))))
}

/// The APKs that are named, and those in the folders that are named.
fn apks(args: Vec<OsString>) -> anyhow::Result<Vec<PathBuf>> {
    let mut apks = Vec::new();
    for arg in args {
        ensure!(!arg.to_string_lossy().starts_with("--"), "{USAGE}");
        let path = PathBuf::from(arg);
        if !path.is_dir() {
            apks.push(path);
            continue;
        }
        let reading = || format!("reading {}", path.display());
        for entry in fs::read_dir(&path).with_context(reading)? {
            let file = entry.with_context(reading)?.path();
            if file
                .extension()
                .is_some_and(|e| e.eq_ignore_ascii_case("apk"))
            {
                apks.push(file);
            }
        }
    }
    ensure!(!apks.is_empty(), "no APK given\n{USAGE}");
    apks.sort();
    Ok(apks)
}

struct Discord {
    base: PathBuf,
    count: usize,
    version_name: String,
    version_code: u64,
    /// Every APK is signed with the certificate known as Discord's.
    is_discords: bool,
}

impl Discord {
    fn read(apks: &[PathBuf]) -> anyhow::Result<Self> {
        let read = |path: &PathBuf| inspect(path).with_context(|| path.display().to_string());
        let all = apks.iter().map(read).collect::<anyhow::Result<Vec<_>>>()?;
        let mut bases = apks.iter().zip(&all).filter(|(_, apk)| apk.split.is_none());
        let (Some((path, base)), None) = (bases.next(), bases.next()) else {
            bail!("give base.apk of one Discord and all its splits");
        };
        ensure!(
            all.iter().all(|apk| apk.version_code == base.version_code),
            "these APKs are of different versions of Discord"
        );
        let is_discords = |apk: &Original| hex(&apk.certificate) == DISCORD_CERTIFICATE;
        Ok(Self {
            base: Path::to_path_buf(path),
            count: apks.len(),
            version_name: base.version_name.clone().unwrap_or_default(),
            version_code: base.version_code,
            is_discords: all
                .iter()
                .all(|apk| apk.doubt.is_none() && is_discords(apk)),
        })
    }
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn report(discord: &Discord, check: &Check, tried: bool) -> String {
    let verdict = match (check.fits(), tried) {
        (false, _) => "does not fit",
        (true, true) => "fits, and was seen working",
        (true, false) => "fits, not tried yet",
    };
    let Discord {
        version_name,
        version_code,
        count,
        ..
    } = discord;
    let signer = if discord.is_discords {
        "signed by Discord"
    } else {
        "**not** signed with the certificate known as Discord's"
    };
    let mut text = format!(
        "**Discord {version_name} ({version_code}): {verdict}**\n\n{count} APKs, {signer}.\n\n\
         | What PhoeCord needs | |\n|:---|:---|\n"
    );
    for part in &check.parts {
        let found = part.wrong.as_deref().unwrap_or("found");
        text += &format!("| {} | {} |\n", part.name, found.replace('|', "\\|"));
    }
    if check.fits() && !check.has_page() {
        text += "\nWithout the settings page: plugins are switched with `/phoecord`.\n";
    }
    if check.fits() && !tried {
        text += "\nNext: install it and see it work in Phoenix. Only then add the version to \
                 `signatures/android-tried.txt`.\n";
    }
    text
}

#[cfg(test)]
mod tests {
    use phoecord_android_check::Part;

    use super::*;

    fn discord() -> Discord {
        Discord {
            base: "base.apk".into(),
            count: 6,
            version_name: "359.24 - Stable".into(),
            version_code: 359_024,
            is_discords: true,
        }
    }

    fn found(wrong: Option<&str>, only_page: bool) -> Check {
        let name = "the table";
        let wrong = wrong.map(Into::into);
        Check {
            parts: vec![Part {
                name,
                only_page,
                wrong,
            }],
        }
    }

    #[test]
    fn the_report_begins_with_the_verdict() {
        let first = |check: &Check, tried| {
            let report = report(&discord(), check, tried);
            report.lines().next().unwrap().to_owned()
        };
        assert_eq!(
            first(&found(None, false), true),
            "**Discord 359.24 - Stable (359024): fits, and was seen working**"
        );
        assert!(first(&found(None, false), false).ends_with("fits, not tried yet**"));
        assert!(first(&found(Some("gone"), true), false).ends_with("fits, not tried yet**"));
        // Also a version that worked: then these are not its APKs.
        assert!(first(&found(Some("gone"), false), true).ends_with("does not fit**"));
    }

    #[test]
    fn the_report_says_what_is_missing_and_what_comes_next() {
        let text = report(&discord(), &found(Some("no x | y"), false), false);
        assert!(text.contains("| the table | no x \\| y |"), "{text}");
        assert!(!text.contains("Next:"));
        let text = report(&discord(), &found(Some("gone"), true), false);
        assert!(text.contains("Without the settings page"), "{text}");
        assert!(text.contains("Next:"));
        let mut other = discord();
        other.is_discords = false;
        assert!(report(&other, &found(None, false), true).contains("**not** signed"));
    }

    #[test]
    fn a_folder_gives_its_apks() {
        let dir = tempfile::tempdir().unwrap();
        for name in ["split.apk", "base.APK", "kept.json"] {
            fs::write(dir.path().join(name), "").unwrap();
        }
        let found = apks(vec![dir.path().into()]).unwrap();
        assert_eq!(
            found,
            ["base.APK", "split.apk"].map(|name| dir.path().join(name))
        );
        assert!(apks(vec![]).is_err());
        assert!(apks(vec!["--help".into()]).is_err());
        let error = run(vec![dir.path().into()]).unwrap_err();
        assert!(format!("{error:#}").contains("not an APK"), "{error:#}");
    }
}
