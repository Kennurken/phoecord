//! Open Discord through PhoeCord at sign-in (Windows).
//!
//! Discord's own installer adds `Discord`, `DiscordCanary`, `DiscordPTB` or `DiscordDevelopment`
//! to `HKCU\Software\Microsoft\Windows\CurrentVersion\Run` (`Update.exe --processStart ...`), so at
//! sign-in the plain client starts, without PhoeCord. With this option on:
//!
//! * PhoeCord writes its own Run value ([`VALUE_NAME`]) that runs the command of the "Discord
//!   (PhoeCord)" shortcut for the picked install;
//! * Discord's own Run values are removed, each one logged as a [`Step::DiscordRunKeyRemoved`], and
//!   Discord's `OPEN_ON_STARTUP` in its `settings.json` is set to `false` (logged too), because
//!   Discord writes its Run value again whenever that setting is on;
//! * turning the option off, and `uninstall`, put every removed value and setting back exactly;
//! * `phoecord run` and `phoecord launch` call [`enforce`], which takes a value that came back away
//!   again.
//!
//! The decisions (which values go, what command is written, what is put back) are plain functions;
//! the registry goes through [`System`], so tests use the fake one.
//!
//! Linux (`~/.config/autostart`) and macOS are not covered yet: everything here answers
//! [`Outcome::Unsupported`] there.

use crate::discover::Client;
use crate::log::{Entry, InstallLog, Step};
use crate::shortcut::{self, Target};
use crate::system::{Env, Os, System};
use anyhow::{Context, Result};
use std::path::{Path, PathBuf};

/// PhoeCord's Run value.
pub const VALUE_NAME: &str = "PhoeCord Discord";
/// The Run values Discord's own clients write.
pub const DISCORD_VALUES: [&str; 4] = [
    "Discord",
    "DiscordCanary",
    "DiscordPTB",
    "DiscordDevelopment",
];
/// The folders under the user's config folder (`%APPDATA%`) that hold each client's `settings.json`.
const SETTINGS_DIRS: [&str; 4] = [
    "discord",
    "discordcanary",
    "discordptb",
    "discorddevelopment",
];
const SETTINGS_KEY: &str = "OPEN_ON_STARTUP";
/// A file in the data folder: the user turned the option off, so a repair or a new setup does not
/// turn it on again.
pub const OPT_OUT_FILE: &str = "no-discord-autostart";

/// What was done.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Outcome {
    /// Not on this OS (Linux and macOS: later).
    Unsupported(Os),
    /// The user turned the option off (see [`OPT_OUT_FILE`]); nothing was changed.
    OptedOut,
    /// The option is on: PhoeCord's value is written; these are the names of Discord's own Run
    /// values taken away now.
    Enabled { removed: Vec<String> },
}

/// The command PhoeCord's Run value runs: `"<phoecord.exe>" launch --channel <c>`, plus
/// `--client "<folder>"` for an install that is not the first of its channel. Exactly what the
/// "Discord (PhoeCord)" shortcut runs.
#[must_use]
pub fn command(env: &Env, t: &Target) -> String {
    format!(
        "\"{}\" {}",
        env.proxy_exe.display(),
        shortcut::target_arguments(t)
    )
}

/// Is this Run value one of Discord's own? Its name is one of [`DISCORD_VALUES`] (the registry
/// ignores case) and it starts Discord through `Update.exe`; a value that merely has such a name
/// but runs something else is not touched.
#[must_use]
pub fn is_discord_value(name: &str, value: &str) -> bool {
    DISCORD_VALUES.iter().any(|n| n.eq_ignore_ascii_case(name))
        && value.to_lowercase().contains("update.exe")
}

/// The values of `run` (a listing of the Run key) that are Discord's own and have to go.
#[must_use]
pub fn values_to_remove(run: &[(String, String)]) -> Vec<(String, String)> {
    run.iter()
        .filter(|(n, v)| is_discord_value(n, v))
        .cloned()
        .collect()
}

/// What turning the option off puts back: the removed Run values, in the order they were removed.
#[must_use]
pub fn restore_list(entries: &[Entry]) -> Vec<(String, String)> {
    entries
        .iter()
        .filter_map(|e| match &e.step {
            Step::DiscordRunKeyRemoved { name, value } => Some((name.clone(), value.clone())),
            _ => None,
        })
        .collect()
}

/// `settings.json` text with `"OPEN_ON_STARTUP": true` changed to `false` (nothing else touched:
/// spacing and key order stay), or `None` when the key is missing or already not `true`.
#[must_use]
pub fn open_on_startup_off(text: &str) -> Option<String> {
    flip_open_on_startup(text, "true", "false")
}

/// The reverse of [`open_on_startup_off`].
#[must_use]
pub fn open_on_startup_on(text: &str) -> Option<String> {
    flip_open_on_startup(text, "false", "true")
}

fn flip_open_on_startup(text: &str, from: &str, to: &str) -> Option<String> {
    let key = format!("\"{SETTINGS_KEY}\"");
    let at = text.find(&key)?;
    let after = &text[at + key.len()..];
    let rest = after.trim_start().strip_prefix(':')?.trim_start();
    if !rest.starts_with(from) {
        return None;
    }
    // `true` must be the whole word, not the start of something else.
    if rest[from.len()..]
        .chars()
        .next()
        .is_some_and(|c| c.is_ascii_alphanumeric())
    {
        return None;
    }
    let value_at = text.len() - rest.len();
    let out = format!(
        "{}{to}{}",
        &text[..value_at],
        &text[value_at + from.len()..]
    );
    // Never write something that is not JSON any more.
    serde_json::from_str::<serde_json::Value>(&out).ok()?;
    Some(out)
}

/// Where each Discord client's `settings.json` is.
#[must_use]
pub fn settings_files(env: &Env) -> Vec<PathBuf> {
    SETTINGS_DIRS
        .iter()
        .map(|d| env.config_home.join(d).join("settings.json"))
        .collect()
}

fn opt_out_path(env: &Env) -> PathBuf {
    env.data_dir.join(OPT_OUT_FILE)
}

/// Did the user turn the option off?
#[must_use]
pub fn opted_out(env: &Env) -> bool {
    opt_out_path(env).exists()
}

/// Remember (or forget) that the user turned the option off.
pub fn set_opted_out(env: &Env, off: bool) -> Result<()> {
    let p = opt_out_path(env);
    if off {
        std::fs::create_dir_all(&env.data_dir)?;
        std::fs::write(&p, b"")?;
    } else if let Err(e) = std::fs::remove_file(&p)
        && e.kind() != std::io::ErrorKind::NotFound
    {
        return Err(e).with_context(|| format!("removing {}", p.display()));
    }
    Ok(())
}

/// Is PhoeCord's Run value in place (the install log says so)?
#[must_use]
pub fn is_on(env: &Env) -> bool {
    env.os == Os::Windows
        && InstallLog::in_dir(&env.data_dir).read().is_ok_and(|e| {
            e.iter()
                .any(|e| matches!(e.step, Step::DiscordRunKey { .. }))
        })
}

/// The command PhoeCord's Run value runs now, from the install log; `None` when the option is off.
#[must_use]
pub fn current_command(env: &Env) -> Option<String> {
    InstallLog::in_dir(&env.data_dir)
        .read()
        .ok()?
        .into_iter()
        .rev()
        .find_map(|e| match e.step {
            Step::DiscordRunKey { value, .. } => Some(value),
            _ => None,
        })
}

/// The [`Target`] to open at sign-in when none was picked: the first of `listed`.
#[must_use]
pub fn default_target(listed: &[Client]) -> Option<Target> {
    listed.first().map(|c| Target::of(listed, c))
}

/// Turn the option on for `t`: write PhoeCord's Run value and take Discord's own away. Safe to
/// repeat. Does nothing (and says so) when the user turned the option off.
pub fn enable(env: &Env, sys: &dyn System, log: &InstallLog, t: &Target) -> Result<Outcome> {
    if env.os != Os::Windows {
        return Ok(Outcome::Unsupported(env.os));
    }
    if opted_out(env) {
        return Ok(Outcome::OptedOut);
    }
    let step = Step::DiscordRunKey {
        name: VALUE_NAME.into(),
        value: command(env, t),
    };
    // Another install picked before: forget its line, the value is overwritten below.
    let entries = log.read()?;
    if entries
        .iter()
        .any(|e| matches!(&e.step, Step::DiscordRunKey { .. }) && e.step != step)
    {
        let rest: Vec<Entry> = entries
            .into_iter()
            .filter(|e| !matches!(e.step, Step::DiscordRunKey { .. }))
            .collect();
        log.rewrite(&rest)?;
    }
    if let Step::DiscordRunKey { name, value } = &step {
        sys.run_key_set(name, value)?;
    }
    log.record(step)?;
    let removed = suppress(env, sys, log)?;
    Ok(Outcome::Enabled { removed })
}

/// Take Discord's own Run values away (logging each first, so a crash in between still lets
/// `uninstall` put it back) and set Discord's own `OPEN_ON_STARTUP` to `false`. Returns the names
/// of the Run values removed now.
fn suppress(env: &Env, sys: &dyn System, log: &InstallLog) -> Result<Vec<String>> {
    let mut removed = Vec::new();
    for (name, value) in values_to_remove(&sys.run_key_list()?) {
        log.record(Step::DiscordRunKeyRemoved {
            name: name.clone(),
            value,
        })?;
        sys.run_key_delete(&name)?;
        removed.push(name);
    }
    for path in settings_files(env) {
        if let Err(e) = switch_off_setting(log, &path) {
            // Not worth failing the option for: the Run value is gone anyway.
            tracing::warn!("{}: {e:#}", path.display());
        }
    }
    Ok(removed)
}

fn switch_off_setting(log: &InstallLog, path: &Path) -> Result<()> {
    let Ok(text) = std::fs::read_to_string(path) else {
        return Ok(());
    };
    let Some(new) = open_on_startup_off(&text) else {
        return Ok(());
    };
    // Log before the change, so that a crash in between is still undone.
    log.record(Step::DiscordOpenOnStartup {
        path: path.to_path_buf(),
    })?;
    write_atomic(path, &new)
}

fn write_atomic(path: &Path, text: &str) -> Result<()> {
    let tmp = path.with_extension("json.phoecord-tmp");
    std::fs::write(&tmp, text).with_context(|| format!("writing {}", tmp.display()))?;
    std::fs::rename(&tmp, path).with_context(|| format!("replacing {}", path.display()))
}

/// Put Discord's `OPEN_ON_STARTUP` back to `true` where PhoeCord set it to `false`.
pub(crate) fn restore_setting(path: &Path) -> Result<()> {
    let Ok(text) = std::fs::read_to_string(path) else {
        return Ok(());
    };
    match open_on_startup_on(&text) {
        Some(new) => write_atomic(path, &new),
        None => Ok(()),
    }
}

/// On `run` and `launch`: when the option is on and Discord wrote its Run value (or its setting)
/// again, take it away again. Returns the names removed. Never changes anything when the option is
/// off. Errors are for the caller to log: starting Discord must not wait on this.
pub fn enforce(env: &Env, sys: &dyn System) -> Result<Vec<String>> {
    if !is_on(env) {
        return Ok(Vec::new());
    }
    let log = InstallLog::in_dir(&env.data_dir);
    suppress(env, sys, &log)
}

/// Turn the option off: delete PhoeCord's Run value, put back every Discord value and setting
/// that was taken away, and drop those steps from the log. Remembers the choice
/// ([`OPT_OUT_FILE`]), so a repair does not turn it on again.
pub fn disable(env: &Env, sys: &dyn System, log: &InstallLog) -> Result<()> {
    if env.os != Os::Windows {
        return Ok(());
    }
    set_opted_out(env, true)?;
    let entries = log.read()?;
    let mut keep = Vec::new();
    let mut failed = false;
    for e in entries.into_iter().rev() {
        let done = match &e.step {
            Step::DiscordRunKey { name, .. } => sys.run_key_delete(name).is_ok(),
            Step::DiscordRunKeyRemoved { name, value } => sys.run_key_set(name, value).is_ok(),
            Step::DiscordOpenOnStartup { path } => restore_setting(path).is_ok(),
            _ => {
                keep.push(e);
                continue;
            }
        };
        if !done {
            failed = true;
            keep.push(e);
        }
    }
    keep.reverse();
    log.rewrite(&keep)?;
    if failed {
        anyhow::bail!("could not put every Discord start-up entry back; try again");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Channel;
    use crate::system::fake::{FakeSystem, env};

    const UPDATE: &str =
        r#""C:\Users\u\AppData\Local\Discord\Update.exe" --processStart Discord.exe"#;

    fn reg(pairs: &[(&str, &str)]) -> Vec<(String, String)> {
        pairs
            .iter()
            .map(|(a, b)| (a.to_string(), b.to_string()))
            .collect()
    }

    fn target(root: Option<&str>) -> Target {
        Target {
            channel: Channel::Canary,
            root: root.map(PathBuf::from),
        }
    }

    #[test]
    fn command_is_the_shortcuts_command() {
        let t = tempfile::tempdir().unwrap();
        let e = env(Os::Windows, t.path());
        let exe = e.proxy_exe.display().to_string();
        assert_eq!(
            command(&e, &target(None)),
            format!("\"{exe}\" launch --channel canary")
        );
        assert_eq!(
            command(&e, &target(Some(r"D:\Discord Phoenix\app"))),
            format!("\"{exe}\" launch --channel canary --client \"D:\\Discord Phoenix\\app\"")
        );
    }

    #[test]
    fn picks_only_discords_own_values() {
        let run = reg(&[
            ("Discord", UPDATE),
            ("discordcanary", UPDATE),
            ("DiscordPTB", UPDATE),
            ("DiscordDevelopment", UPDATE),
            ("PhoeCord", r#""C:\p\phoecord.exe" run"#),
            (
                "PhoeCord Discord",
                r#""C:\p\phoecord.exe" launch --channel stable"#,
            ),
            ("Discord", "C:\\tools\\other.exe"),
            ("Steam", r#""C:\Steam\steam.exe" -silent"#),
        ]);
        let got: Vec<_> = values_to_remove(&run).into_iter().map(|(n, _)| n).collect();
        assert_eq!(
            got,
            [
                "Discord",
                "discordcanary",
                "DiscordPTB",
                "DiscordDevelopment"
            ]
        );
    }

    #[test]
    fn settings_text_changes_only_the_value() {
        let on = "{\n  \"IS_MAXIMIZED\": true,\n  \"OPEN_ON_STARTUP\" :  true ,\n  \"X\": 1\n}";
        let off = open_on_startup_off(on).unwrap();
        assert_eq!(
            off,
            "{\n  \"IS_MAXIMIZED\": true,\n  \"OPEN_ON_STARTUP\" :  false ,\n  \"X\": 1\n}"
        );
        assert_eq!(open_on_startup_on(&off).unwrap(), on);
        // Missing, already off, or not a plain boolean: nothing to do.
        assert_eq!(open_on_startup_off("{\"A\":1}"), None);
        assert_eq!(open_on_startup_off(&off), None);
        assert_eq!(open_on_startup_off("{\"OPEN_ON_STARTUP\":\"true\"}"), None);
        assert_eq!(open_on_startup_off("{\"OPEN_ON_STARTUP\":trueish}"), None);
    }

    #[test]
    fn off_on_other_systems() {
        let t = tempfile::tempdir().unwrap();
        for os in [Os::Linux, Os::MacOs] {
            let e = env(os, t.path());
            let sys = FakeSystem::default();
            let log = InstallLog::in_dir(&e.data_dir);
            assert_eq!(
                enable(&e, &sys, &log, &target(None)).unwrap(),
                Outcome::Unsupported(os)
            );
            assert!(sys.calls().is_empty());
        }
    }

    fn setup() -> (tempfile::TempDir, Env, FakeSystem, InstallLog) {
        let t = tempfile::tempdir().unwrap();
        let e = env(Os::Windows, t.path());
        std::fs::create_dir_all(&e.data_dir).unwrap();
        let sys = FakeSystem::default();
        *sys.run_values.borrow_mut() = reg(&[
            ("Discord", UPDATE),
            ("DiscordCanary", UPDATE),
            ("Steam", "steam.exe"),
        ]);
        let log = InstallLog::in_dir(&e.data_dir);
        (t, e, sys, log)
    }

    fn names(sys: &FakeSystem) -> Vec<String> {
        let mut v: Vec<_> = sys
            .run_values
            .borrow()
            .iter()
            .map(|(n, _)| n.clone())
            .collect();
        v.sort();
        v
    }

    #[test]
    fn enable_swaps_the_values_and_disable_restores_them_exactly() {
        let (_t, e, sys, log) = setup();
        let before = sys.run_values.borrow().clone();
        let out = enable(&e, &sys, &log, &target(None)).unwrap();
        assert_eq!(
            out,
            Outcome::Enabled {
                removed: vec!["Discord".into(), "DiscordCanary".into()]
            }
        );
        assert_eq!(names(&sys), ["PhoeCord Discord", "Steam"]);
        assert!(is_on(&e));
        assert_eq!(restore_list(&log.read().unwrap()).len(), 2);

        // Discord wrote its value again: enforce takes it away, logs it once.
        sys.run_values
            .borrow_mut()
            .push(("Discord".into(), UPDATE.into()));
        assert_eq!(enforce(&e, &sys).unwrap(), ["Discord"]);
        assert_eq!(restore_list(&log.read().unwrap()).len(), 2);
        assert_eq!(enforce(&e, &sys).unwrap(), Vec::<String>::new());

        disable(&e, &sys, &log).unwrap();
        let mut now = sys.run_values.borrow().clone();
        let mut want = before;
        now.sort();
        want.sort();
        assert_eq!(now, want);
        assert!(!is_on(&e));
        assert!(opted_out(&e));
        assert!(log.read().unwrap().is_empty());
        // Off: enabling again is refused until the user turns it on.
        assert_eq!(
            enable(&e, &sys, &log, &target(None)).unwrap(),
            Outcome::OptedOut
        );
        set_opted_out(&e, false).unwrap();
        assert!(matches!(
            enable(&e, &sys, &log, &target(None)).unwrap(),
            Outcome::Enabled { .. }
        ));
    }

    #[test]
    fn enforce_does_nothing_while_off() {
        let (_t, e, sys, _log) = setup();
        assert!(enforce(&e, &sys).unwrap().is_empty());
        assert!(!sys.calls().iter().any(|c| c.starts_with("run_key_delete")));
    }

    #[test]
    fn picking_another_install_replaces_the_value() {
        let (_t, e, sys, log) = setup();
        enable(&e, &sys, &log, &target(None)).unwrap();
        enable(&e, &sys, &log, &target(Some(r"D:\P\app"))).unwrap();
        let own: Vec<_> = sys
            .run_values
            .borrow()
            .iter()
            .filter(|(n, _)| n == VALUE_NAME)
            .cloned()
            .collect();
        assert_eq!(own.len(), 1);
        assert!(own[0].1.contains("--client"));
        let n = log
            .read()
            .unwrap()
            .iter()
            .filter(|e| matches!(e.step, Step::DiscordRunKey { .. }))
            .count();
        assert_eq!(n, 1);
    }

    #[test]
    fn settings_json_is_switched_off_and_back() {
        let (_t, e, sys, log) = setup();
        let file = e.config_home.join("discordcanary/settings.json");
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        let text = "{\"OPEN_ON_STARTUP\": true, \"START_MINIMIZED\": false}";
        std::fs::write(&file, text).unwrap();
        enable(&e, &sys, &log, &target(None)).unwrap();
        assert!(
            std::fs::read_to_string(&file)
                .unwrap()
                .contains("\"OPEN_ON_STARTUP\": false")
        );
        disable(&e, &sys, &log).unwrap();
        assert_eq!(std::fs::read_to_string(&file).unwrap(), text);
    }

    #[test]
    fn a_failed_restore_stays_in_the_log() {
        let (_t, e, sys, log) = setup();
        enable(&e, &sys, &log, &target(None)).unwrap();
        *sys.fail_on.borrow_mut() = Some("run_key_set".into());
        assert!(disable(&e, &sys, &log).is_err());
        assert_eq!(restore_list(&log.read().unwrap()).len(), 2);
    }

    #[test]
    fn setup_phase_runs_and_uninstall_puts_everything_back() {
        use crate::install::{Phase, PhaseState, install_target_with_progress};
        let (_t, e, sys, _log) = setup();
        let before = sys.run_values.borrow().clone();
        let mut seen = Vec::new();
        let r = install_target_with_progress(&e, &sys, Some(&target(None)), &mut |p, s| {
            seen.push((p, s))
        })
        .unwrap();
        assert!(matches!(r.discord_autostart, Some(Outcome::Enabled { .. })));
        assert!(seen.contains(&(Phase::DiscordAutostart, PhaseState::Done)));
        assert_eq!(names(&sys), ["PhoeCord", "PhoeCord Discord", "Steam"]);
        crate::uninstall::uninstall_all(&e, &sys).unwrap();
        let mut now = sys.run_values.borrow().clone();
        let mut want = before;
        now.sort();
        want.sort();
        assert_eq!(now, want);
    }
}
