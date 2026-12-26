//! The command line.

use std::ffi::OsString;
use std::path::PathBuf;

use anyhow::{Context, bail, ensure};
use phoecord_android_patcher::one::Way;

pub const USAGE: &str = "usage: phoecord-android-patcher --loader <libpcl.so> --out <folder> \
                         [--keystore <path>] [--one-apk beside|instead] <base.apk> <split.apk>...

with --one-apk, --out is the file for the one APK: beside the normal Discord or instead of it";

#[derive(Debug, PartialEq)]
pub struct Args {
    pub loader: PathBuf,
    /// The folder the results go to, each under its input's file name.
    pub out: PathBuf,
    /// Absent: the default one, see `key::default_path`.
    pub keystore: Option<PathBuf>,
    /// One APK of them all.
    pub one: Option<Way>,
    pub apks: Vec<PathBuf>,
}

impl Args {
    pub fn parse(args: impl IntoIterator<Item = OsString>) -> anyhow::Result<Self> {
        let mut loader = None;
        let mut out = None;
        let mut keystore = None;
        let mut one = None;
        let mut apks = Vec::new();
        let mut args = args.into_iter();
        while let Some(arg) = args.next() {
            let mut value = || {
                args.next()
                    .map(PathBuf::from)
                    .with_context(|| format!("{} needs a value\n{USAGE}", arg.display()))
            };
            match arg.to_str() {
                Some("--loader") => loader = Some(value()?),
                Some("--out") => out = Some(value()?),
                Some("--keystore") => keystore = Some(value()?),
                Some("--one-apk") => {
                    one = Some(match value()?.to_str() {
                        Some("beside") => Way::Beside,
                        Some("instead") => Way::Instead,
                        _ => bail!("--one-apk is beside or instead\n{USAGE}"),
                    });
                }
                Some(flag) if flag.starts_with("--") => bail!("unknown flag {flag}\n{USAGE}"),
                _ => apks.push(PathBuf::from(arg)),
            }
        }
        ensure!(!apks.is_empty(), "no APK given\n{USAGE}");
        Ok(Self {
            loader: loader.with_context(|| format!("--loader is missing\n{USAGE}"))?,
            out: out.with_context(|| format!("--out is missing\n{USAGE}"))?,
            keystore,
            one,
            apks,
        })
    }
}

/// The command that installs the results: all of them at once, as Android wants a split app.
pub fn install_command(outputs: &[PathBuf]) -> String {
    let mut command = "adb install-multiple".to_owned();
    for output in outputs {
        command.push_str(&format!(" \"{}\"", output.display()));
    }
    command
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(args: &[&str]) -> anyhow::Result<Args> {
        Args::parse(args.iter().map(OsString::from))
    }

    fn paths(names: &[&str]) -> Vec<PathBuf> {
        names.iter().map(PathBuf::from).collect()
    }

    #[test]
    fn parses_base_and_splits() {
        let args = parse(&["--loader", "l.so", "base.apk", "--out", "o", "arm.apk"]).unwrap();
        assert_eq!(
            args,
            Args {
                loader: "l.so".into(),
                out: "o".into(),
                keystore: None,
                one: None,
                apks: paths(&["base.apk", "arm.apk"]),
            }
        );
        let args = parse(&["--loader", "l", "--out", "o", "--keystore", "k", "a"]).unwrap();
        assert_eq!(args.keystore, Some("k".into()));
        let args = parse(&["--loader", "l", "--out", "o", "--one-apk", "beside", "a"]).unwrap();
        assert_eq!(args.one, Some(Way::Beside));
    }

    #[test]
    fn refuses_a_bad_command_line() {
        for (args, want) in [
            (&["--out", "o", "a.apk"][..], "--loader is missing"),
            (&["--loader", "l", "a.apk"], "--out is missing"),
            (&["--loader", "l", "--out", "o"], "no APK given"),
            (&["a.apk", "--loader", "l", "--out"], "--out needs a value"),
            (&["--sign", "a.apk"], "unknown flag --sign"),
            (&["--one-apk", "x"], "--one-apk is beside or instead"),
        ] {
            let error = parse(args).unwrap_err().to_string();
            assert!(error.contains(want), "{error}");
        }
    }

    #[test]
    fn install_command_names_every_result() {
        assert_eq!(
            install_command(&paths(&["my out/base.apk", "arm.apk"])),
            "adb install-multiple \"my out/base.apk\" \"arm.apk\""
        );
    }
}
