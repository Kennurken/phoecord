//! Taskbar pins of a running Phoenix start through PhoeCord (issue #416).
//!
//! Desktop Phoenix gets the loader only when `phoecord launch --channel phoenix` starts it. If a
//! user pins the running window to the taskbar, Windows pins plain `Discord.exe`, and every start
//! from that pin comes without the loader (and without the access gate's bypass, 2.4.26).
//!
//! The fix: once the client's main window exists, the loader sets that window's AppUserModel
//! properties (`RelaunchCommand`, `RelaunchDisplayNameResource`, `RelaunchIconResource`, then
//! `ID`). A pin made from the window afterwards runs `phoecord launch --channel phoenix`.
//!
//! Plan §2.4 item 6 stays: Discord's own files and shortcuts are not touched, and there is no
//! IFEO. Only pins made after this change are affected; an older pin keeps starting plain
//! `Discord.exe`. Only a client a `phoecord launch` started is changed
//! ([`crate::choice::ENV_LAUNCHER`] names the launcher).
//!
//! Known gap: Microsoft recommends clearing these properties before the window is destroyed. We
//! do not subclass the client's window, so they are left to the shell.
//!
//! **Not run on Phoenix** (2.5.1).

use std::path::Path;

/// The AppUserModel ID given to the Phoenix window.
pub const APP_ID: &str = "PhoeCord.DiscordPhoenix";

/// The name a pin shows: the same as the Start menu shortcut `phoecord install` creates.
pub const DISPLAY_NAME: &str = "Discord Phoenix (PhoeCord)";

/// The command a pin runs: `"<launcher>" launch --channel phoenix`. `None` when the path is not
/// valid Unicode or holds a `"`, which cannot be quoted.
pub fn relaunch_command(launcher: &Path) -> Option<String> {
    let path = launcher.to_str()?;
    if path.contains('"') {
        return None;
    }
    Some(format!("\"{path}\" launch --channel phoenix"))
}

/// The pin's icon: the first icon of the client's own exe, `<exe>,0`. `None` when the path is not
/// valid Unicode.
pub fn icon_resource(exe: &Path) -> Option<String> {
    Some(format!("{},0", exe.to_str()?))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    #[test]
    fn command_quotes_the_path() {
        let p = PathBuf::from(r"C:\Program Files\PhoeCord\phoecord.exe");
        assert_eq!(
            relaunch_command(&p).as_deref(),
            Some(r#""C:\Program Files\PhoeCord\phoecord.exe" launch --channel phoenix"#)
        );
    }

    #[test]
    fn command_without_spaces_is_still_quoted() {
        let p = PathBuf::from(r"C:\pc\phoecord.exe");
        assert_eq!(
            relaunch_command(&p).as_deref(),
            Some(r#""C:\pc\phoecord.exe" launch --channel phoenix"#)
        );
    }

    #[test]
    fn command_refuses_a_quote_in_the_path() {
        assert_eq!(relaunch_command(&PathBuf::from("C:\\a\"b\\p.exe")), None);
    }

    #[test]
    fn icon_is_the_first_of_the_exe() {
        let p = PathBuf::from(r"C:\Users\me\AppData\Local\Discord Phoenix\Discord.exe");
        assert_eq!(
            icon_resource(&p).as_deref(),
            Some(r"C:\Users\me\AppData\Local\Discord Phoenix\Discord.exe,0")
        );
    }

    #[cfg(unix)]
    #[test]
    fn non_unicode_paths_are_refused() {
        use std::os::unix::ffi::OsStrExt;
        let p = Path::new(std::ffi::OsStr::from_bytes(b"/x/\xff/phoecord"));
        assert_eq!(relaunch_command(p), None);
        assert_eq!(icon_resource(p), None);
    }
}
