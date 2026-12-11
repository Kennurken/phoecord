//! Install step: a menu shortcut that starts one Discord channel through the proxy.
//!
//! The client's own shortcut does not pass `--proxy-server`, so a proxy that runs at login is not
//! used by it. This shortcut runs `phoecord launch --channel <c>` instead (which reuses the running
//! proxy).
//!
//! * Windows: `<Start Menu>\Programs\Discord Canary (PhoeCord).lnk`, made through [`System`].
//! * Linux: `$XDG_DATA_HOME/applications/Discord Canary (PhoeCord).desktop`.
//! * macOS: skipped; `phoecord launch --channel <c>` is the way.
//!
//! The file is logged as a `File` step, so `uninstall` removes it like any other file.

use crate::Channel;
use crate::ca::create_dir_logged;
use crate::discover::Client;
use crate::log::{InstallLog, Step};
use crate::system::{Env, Os, System};
use anyhow::{Context, Result};
use std::path::{Path, PathBuf};

/// What `setup` did about the shortcut.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Outcome {
    /// No channel was chosen.
    NotRequested,
    /// The shortcut file now exists.
    Created { name: String, path: PathBuf },
    /// This OS has no simple shortcut; the CLI says what to run instead.
    Unsupported(Os),
}

/// `Discord Canary (PhoeCord)`.
pub fn name(channel: Channel) -> String {
    let client = match channel {
        Channel::Stable => "Discord",
        Channel::Ptb => "Discord PTB",
        Channel::Canary => "Discord Canary",
        // Its own name, so it is never taken for Discord's own Phoenix shortcut (2.2.8).
        Channel::Phoenix => "Discord Phoenix",
    };
    format!("{client} (PhoeCord)")
}

/// The arguments the shortcut passes: `launch --channel canary`.
pub fn arguments(channel: Channel) -> String {
    format!("launch --channel {}", channel.name())
}

/// Where the shortcut file goes, or `None` on an OS without one.
pub fn path(env: &Env, channel: Channel) -> Option<PathBuf> {
    let name = name(channel);
    match env.os {
        Os::Windows => Some(env.start_menu.join(format!("{name}.lnk"))),
        Os::Linux => Some(env.applications_dir.join(format!("{name}.desktop"))),
        Os::MacOs => None,
    }
}

/// What a shortcut starts: a channel, and for a second install of the same channel its folder.
///
/// `launch --channel phoenix` alone starts the first Phoenix of the list (see
/// [`crate::launch::choose`]); any other Phoenix is started by its folder (`--client`), so it
/// needs a shortcut of its own, named after that folder.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Target {
    pub channel: Channel,
    /// `Some` for a client that is not the first of its channel.
    pub root: Option<PathBuf>,
}

impl Target {
    /// The target for `client`, among the `listed` clients (in discovery order).
    #[must_use]
    pub fn of(listed: &[Client], client: &Client) -> Target {
        let first = listed.iter().find(|c| c.channel == client.channel);
        let is_first = first.is_some_and(|f| f.root == client.root || same_folder(f, client));
        Target {
            channel: client.channel,
            root: (!is_first).then(|| client.root.clone()),
        }
    }
}

fn same_folder(a: &Client, b: &Client) -> bool {
    let real = |p: &Path| std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf());
    real(&a.root) == real(&b.root)
}

/// A short stable tag of a folder (FNV-1a of the lower-cased path with `/` separators), so two
/// Phoenix folders never share a shortcut file.
fn folder_tag(root: &Path) -> String {
    let text = root.to_string_lossy().replace('\\', "/").to_lowercase();
    let mut h: u32 = 0x811c_9dc5;
    for b in text.trim_end_matches('/').bytes() {
        h ^= u32::from(b);
        h = h.wrapping_mul(0x0100_0193);
    }
    format!("{:06x}", h & 0x00ff_ffff)
}

/// [`name`] of a [`Target`]: with a folder, `Discord Phoenix (PhoeCord, 1a2b3c)`.
pub fn target_name(t: &Target) -> String {
    match &t.root {
        None => name(t.channel),
        Some(root) => {
            let plain = name(t.channel);
            let base = plain.strip_suffix(" (PhoeCord)").unwrap_or(&plain);
            format!("{base} (PhoeCord, {})", folder_tag(root))
        }
    }
}

/// The words after `phoecord` that a shortcut of `t` passes.
pub fn target_args(t: &Target) -> Vec<String> {
    let mut a: Vec<String> = arguments(t.channel)
        .split(' ')
        .map(str::to_string)
        .collect();
    if let Some(root) = &t.root {
        a.push("--client".into());
        a.push(root.display().to_string());
    }
    a
}

/// The arguments as one command line, a folder in double quotes.
pub fn target_arguments(t: &Target) -> String {
    match &t.root {
        None => arguments(t.channel),
        Some(root) => format!("{} --client \"{}\"", arguments(t.channel), root.display()),
    }
}

/// Where the shortcut of `t` goes, or `None` on an OS without one.
pub fn target_path(env: &Env, t: &Target) -> Option<PathBuf> {
    let name = target_name(t);
    match env.os {
        Os::Windows => Some(env.start_menu.join(format!("{name}.lnk"))),
        Os::Linux => Some(env.applications_dir.join(format!("{name}.desktop"))),
        Os::MacOs => None,
    }
}

/// Whether PhoeCord is set up for exactly this `client`: the shortcut that starts that very
/// install exists. For a client that is not the first of its channel that is the shortcut named
/// after its folder (or PhoeCord's own "other install" one, for its `DiscordPhoenix\app`), never
/// the plain channel one, which starts another install. `None` on an OS without shortcuts.
#[must_use]
pub fn is_set_up(env: &Env, listed: &[Client], client: &Client) -> Option<bool> {
    let t = Target::of(listed, client);
    let file = target_path(env, &t)?;
    if file.exists() {
        return Some(true);
    }
    if t.root.is_some() && crate::discover::is_phoecord_install(client) {
        let other = crate::early_access::install_shortcut_name();
        let ext = if env.os == Os::Windows {
            "lnk"
        } else {
            "desktop"
        };
        let dir = if env.os == Os::Windows {
            &env.start_menu
        } else {
            &env.applications_dir
        };
        return Some(dir.join(format!("{other}.{ext}")).exists());
    }
    Some(false)
}

/// One word of an `Exec=` line, quoted the way the Desktop Entry specification wants: in double
/// quotes, with `"`, a backtick, `$` and `\` escaped, `%` doubled (it starts a field code), and
/// every backslash doubled once more for the file's own string escapes.
pub(crate) fn exec_word(word: &str) -> String {
    let mut out = String::from("\"");
    for c in word.chars() {
        match c {
            '"' | '`' | '$' => {
                out.push_str("\\\\");
                out.push(c);
            }
            '\\' => out.push_str("\\\\\\\\"),
            '%' => out.push_str("%%"),
            _ => out.push(c),
        }
    }
    out.push('"');
    out
}

/// The text of a `.desktop` file that starts `exe` with `args` (each one word) under `name`.
/// `icon` is a path or a theme icon name.
pub(crate) fn desktop_entry(name: &str, exe: &Path, args: &[String], icon: Option<&str>) -> String {
    let mut exec = exec_word(&exe.display().to_string());
    for a in args {
        exec.push(' ');
        if a.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
        {
            exec.push_str(a);
        } else {
            exec.push_str(&exec_word(a));
        }
    }
    let icon = icon.map(|i| format!("Icon={i}\n")).unwrap_or_default();
    format!(
        "[Desktop Entry]\nType=Application\nName={name}\n\
         Comment=Start Discord through the PhoeCord proxy\n\
         Exec={exec}\n{icon}Terminal=false\nCategories=Network;InstantMessaging;\n"
    )
}

pub(crate) fn desktop_text(exe: &Path, t: &Target) -> String {
    // Phoenix has no icon of its own to name here; the theme's `discord` is the nearest.
    let icon = (t.channel == Channel::Phoenix).then_some("discord");
    desktop_entry(&target_name(t), exe, &target_args(t), icon)
}

/// Create the shortcut for `channel` and log it. Safe to repeat: the file is rewritten, logged once.
pub fn install_shortcut(
    env: &Env,
    sys: &dyn System,
    log: &InstallLog,
    channel: Channel,
) -> Result<Outcome> {
    install_target_shortcut(
        env,
        sys,
        log,
        &Target {
            channel,
            root: None,
        },
    )
}

/// [`install_shortcut`] for a [`Target`]: a second Phoenix gets a shortcut of its own that starts
/// it by its folder.
pub fn install_target_shortcut(
    env: &Env,
    sys: &dyn System,
    log: &InstallLog,
    t: &Target,
) -> Result<Outcome> {
    let Some(file) = target_path(env, t) else {
        return Ok(Outcome::Unsupported(env.os));
    };
    let name = target_name(t);
    let existed = file.exists();
    if let Some(dir) = file.parent() {
        create_dir_logged(log, dir)?;
    }
    match env.os {
        Os::Windows => sys.shortcut_create(
            &file,
            &env.proxy_exe,
            &target_arguments(t),
            &format!("Start {name} through PhoeCord"),
        )?,
        _ => std::fs::write(&file, desktop_text(&env.proxy_exe, t))
            .with_context(|| format!("writing {}", file.display()))?,
    }
    if !existed {
        log.record(Step::File { path: file.clone() })?;
    }
    Ok(Outcome::Created { name, path: file })
}

/// The PowerShell that creates a `.lnk` through the WScript.Shell COM object. Every value is a
/// single-quoted PowerShell string, so nothing in a path or argument is interpreted.
pub fn lnk_script(lnk: &Path, target: &Path, args: &str, description: &str) -> String {
    let q = |s: &str| format!("'{}'", s.replace('\'', "''"));
    format!(
        "$s = (New-Object -ComObject WScript.Shell).CreateShortcut({}); \
         $s.TargetPath = {}; $s.Arguments = {}; $s.Description = {}; \
         $s.WindowStyle = 7; $s.Save()",
        q(&lnk.display().to_string()),
        q(&target.display().to_string()),
        q(args),
        q(description),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::install::install_with;
    use crate::system::fake::{FakeSystem, env};
    use crate::uninstall::uninstall_all;

    #[test]
    fn names_follow_the_channel() {
        assert_eq!(name(Channel::Canary), "Discord Canary (PhoeCord)");
        assert_eq!(name(Channel::Stable), "Discord (PhoeCord)");
        assert_eq!(name(Channel::Ptb), "Discord PTB (PhoeCord)");
        assert_eq!(arguments(Channel::Ptb), "launch --channel ptb");
        assert_eq!(name(Channel::Phoenix), "Discord Phoenix (PhoeCord)");
        assert_eq!(arguments(Channel::Phoenix), "launch --channel phoenix");
    }

    #[test]
    fn phoenix_gets_its_own_shortcut_and_uninstall_removes_it() {
        let t = tempfile::tempdir().unwrap();
        let e = env(Os::Windows, t.path());
        let sys = FakeSystem::default();
        let r = install_with(&e, &sys, Some(Channel::Phoenix)).unwrap();
        let lnk = e.start_menu.join("Discord Phoenix (PhoeCord).lnk");
        assert_eq!(
            r.shortcut,
            Outcome::Created {
                name: "Discord Phoenix (PhoeCord)".into(),
                path: lnk.clone()
            }
        );
        assert!(
            sys.calls().contains(&format!(
                "shortcut_create {} {} launch --channel phoenix",
                lnk.display(),
                e.proxy_exe.display()
            )),
            "{:?}",
            sys.calls()
        );
        // Discord's own shortcuts are never touched: the only one made is ours.
        let made: Vec<_> = sys
            .calls()
            .into_iter()
            .filter(|c| c.starts_with("shortcut_create"))
            .collect();
        assert_eq!(made.len(), 1);
        let u = uninstall_all(&e, &sys).unwrap();
        assert!(u.is_clean(), "{:?}", u.failed);
        assert!(!lnk.exists());
    }

    #[test]
    fn windows_asks_the_system_for_a_lnk_in_the_start_menu_and_logs_it() {
        let t = tempfile::tempdir().unwrap();
        let e = env(Os::Windows, t.path());
        let sys = FakeSystem::default();
        let r = install_with(&e, &sys, Some(Channel::Canary)).unwrap();
        let lnk = e.start_menu.join("Discord Canary (PhoeCord).lnk");
        assert_eq!(
            r.shortcut,
            Outcome::Created {
                name: "Discord Canary (PhoeCord)".into(),
                path: lnk.clone()
            }
        );
        assert!(
            sys.calls().contains(&format!(
                "shortcut_create {} {} launch --channel canary",
                lnk.display(),
                e.proxy_exe.display()
            )),
            "{:?}",
            sys.calls()
        );
        assert!(
            r.log
                .iter()
                .any(|x| x.step == Step::File { path: lnk.clone() })
        );
    }

    #[test]
    fn linux_writes_a_desktop_file_that_runs_launch() {
        let t = tempfile::tempdir().unwrap();
        let mut e = env(Os::Linux, t.path());
        e.proxy_exe = "/opt/phoecord/phoecord".into();
        let sys = FakeSystem::default();
        install_with(&e, &sys, Some(Channel::Stable)).unwrap();
        let f = e.applications_dir.join("Discord (PhoeCord).desktop");
        let text = std::fs::read_to_string(&f).unwrap();
        assert!(text.contains("Name=Discord (PhoeCord)"), "{text}");
        assert!(
            text.contains("Exec=\"/opt/phoecord/phoecord\" launch --channel stable"),
            "{text}"
        );
        assert!(!sys.calls().iter().any(|c| c.starts_with("shortcut_create")));
    }

    #[test]
    fn exec_words_are_quoted_for_a_desktop_file() {
        assert_eq!(exec_word("/usr/bin/phoecord"), "\"/usr/bin/phoecord\"");
        assert_eq!(exec_word("/home/a b/50%"), "\"/home/a b/50%%\"");
        assert_eq!(exec_word("a\"b$c`d"), "\"a\\\\\"b\\\\$c\\\\`d\"");
        assert_eq!(exec_word("a\\b"), "\"a\\\\\\\\b\"");
    }

    #[test]
    fn a_desktop_entry_quotes_an_argument_with_a_space_and_names_its_icon() {
        let text = desktop_entry(
            "Discord Phoenix (PhoeCord)",
            Path::new("/usr/bin/phoecord"),
            &["launch".into(), "--client".into(), "/home/a b/app".into()],
            Some("/home/a b/discord.png"),
        );
        assert!(
            text.contains("Exec=\"/usr/bin/phoecord\" launch --client \"/home/a b/app\"\n"),
            "{text}"
        );
        assert!(text.contains("Icon=/home/a b/discord.png\n"), "{text}");
        assert!(text.starts_with("[Desktop Entry]\nType=Application\n"));
    }

    fn phoenix(root: &str) -> Client {
        Client {
            channel: Channel::Phoenix,
            source: crate::discover::Source::Native,
            root: root.into(),
            exe: format!("{root}/Discord.exe").into(),
            version: None,
        }
    }

    #[test]
    fn the_first_phoenix_keeps_the_plain_shortcut_and_another_one_gets_its_own() {
        let a = phoenix("C:/L/Discord/phoenix-2.0.101321");
        let b = phoenix("D:/Games/Discord/phoenix-2.0.101304");
        let listed = [a.clone(), b.clone()];
        let ta = Target::of(&listed, &a);
        let tb = Target::of(&listed, &b);
        assert_eq!(ta.root, None);
        assert_eq!(target_name(&ta), "Discord Phoenix (PhoeCord)");
        assert_eq!(tb.root, Some(b.root.clone()));
        assert_ne!(target_name(&tb), target_name(&ta));
        assert!(target_name(&tb).starts_with("Discord Phoenix (PhoeCord, "));
        assert_eq!(
            target_arguments(&tb),
            "launch --channel phoenix --client \"D:/Games/Discord/phoenix-2.0.101304\""
        );
    }

    #[test]
    fn installing_the_second_phoenix_makes_its_own_shortcut_and_leaves_the_first_off() {
        let t = tempfile::tempdir().unwrap();
        let e = env(Os::Windows, t.path());
        let sys = FakeSystem::default();
        let a = phoenix("C:/L/Discord/phoenix-2.0.101321");
        let b = phoenix("D:/Games/Discord/phoenix-2.0.101304");
        let listed = [a.clone(), b.clone()];
        assert_eq!(is_set_up(&e, &listed, &a), Some(false));
        assert_eq!(is_set_up(&e, &listed, &b), Some(false));
        std::fs::create_dir_all(&e.data_dir).unwrap();
        let log = InstallLog::in_dir(&e.data_dir);
        let tb = Target::of(&listed, &b);
        install_target_shortcut(&e, &sys, &log, &tb).unwrap();
        // The custom one is on; the default one is not, and no plain shortcut was made.
        assert_eq!(is_set_up(&e, &listed, &b), Some(true));
        assert_eq!(is_set_up(&e, &listed, &a), Some(false));
        assert!(!e.start_menu.join("Discord Phoenix (PhoeCord).lnk").exists());
        assert!(
            sys.calls().iter().any(
                |c| c.contains("--client") && c.contains("D:/Games/Discord/phoenix-2.0.101304")
            ),
            "{:?}",
            sys.calls()
        );
        // And the other way round.
        install_shortcut(&e, &sys, &log, Channel::Phoenix).unwrap();
        assert_eq!(is_set_up(&e, &listed, &a), Some(true));
    }

    #[test]
    fn a_linux_desktop_file_for_a_folder_passes_client() {
        let b = phoenix("/opt/discord phoenix");
        let t = Target {
            channel: Channel::Phoenix,
            root: Some(b.root),
        };
        let text = desktop_text(Path::new("/usr/bin/phoecord"), &t);
        assert!(
            text.contains("launch --channel phoenix --client \"/opt/discord phoenix\"\n"),
            "{text}"
        );
    }

    #[test]
    fn macos_skips_it_and_says_so() {
        let t = tempfile::tempdir().unwrap();
        let e = env(Os::MacOs, t.path());
        let r = install_with(&e, &FakeSystem::default(), Some(Channel::Canary)).unwrap();
        assert_eq!(r.shortcut, Outcome::Unsupported(Os::MacOs));
    }

    #[test]
    fn no_channel_means_no_shortcut() {
        let t = tempfile::tempdir().unwrap();
        let e = env(Os::Windows, t.path());
        let sys = FakeSystem::default();
        let r = install_with(&e, &sys, None).unwrap();
        assert_eq!(r.shortcut, Outcome::NotRequested);
        assert!(!sys.calls().iter().any(|c| c.starts_with("shortcut_create")));
    }

    #[test]
    fn repeating_setup_logs_the_shortcut_once() {
        let t = tempfile::tempdir().unwrap();
        let e = env(Os::Windows, t.path());
        let sys = FakeSystem::default();
        install_with(&e, &sys, Some(Channel::Canary)).unwrap();
        let again = install_with(&e, &sys, Some(Channel::Canary)).unwrap();
        assert_eq!(again.added, 0);
        let lnks = again
            .log
            .iter()
            .filter(|x| matches!(&x.step, Step::File { path } if path.extension().is_some_and(|e| e == "lnk")))
            .count();
        assert_eq!(lnks, 1);
    }

    #[test]
    fn uninstall_removes_the_shortcut_on_every_os() {
        for os in [Os::Windows, Os::Linux] {
            let t = tempfile::tempdir().unwrap();
            let e = env(os, t.path());
            let sys = FakeSystem::default();
            let r = install_with(&e, &sys, Some(Channel::Canary)).unwrap();
            let Outcome::Created { path, .. } = r.shortcut else {
                panic!("{os:?}")
            };
            assert!(path.is_file());
            let u = uninstall_all(&e, &sys).unwrap();
            assert!(u.is_clean(), "{os:?}: {:?}", u.failed);
            assert!(!path.exists(), "{os:?}: shortcut left");
            assert!(
                u.removed
                    .iter()
                    .any(|s| matches!(s, Step::File { path: p } if *p == path))
            );
        }
    }

    #[test]
    fn the_powershell_quotes_every_value() {
        let s = lnk_script(
            Path::new(r"C:\Users\O'Neil\Start Menu\Discord (PhoeCord).lnk"),
            Path::new(r"C:\Program Files\phoecord.exe"),
            "launch --channel canary",
            "Start $(evil) through PhoeCord",
        );
        assert!(s.contains(r"'C:\Users\O''Neil\Start Menu\Discord (PhoeCord).lnk'"));
        assert!(s.contains("$s.Arguments = 'launch --channel canary'"));
        assert!(s.contains("'Start $(evil) through PhoeCord'"));
    }
}
