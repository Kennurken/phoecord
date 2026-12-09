//! What a plugin's menu entry does outside the client (task 2.4.14): open a link in the browser,
//! copy a text to the clipboard; (P.49) save a file to the Downloads folder; and (2.3.18) play a
//! video in a window of its own. A UI in the same process sets how ([`set_opener`],
//! [`set_copier`]: the loader in an in-process launch on Phoenix); with none, or when it refuses,
//! [`open_or_tell`] and [`copy_or_tell`] show the text as a notification instead, so the user can
//! still take it.

use phoecord_core::Host;
use std::sync::OnceLock;

/// Opens a link outside the client (the browser); `false` when it was not opened.
pub type Opener = fn(&str) -> bool;
/// Puts a text on the clipboard; `false` when it was not put there.
pub type Copier = fn(&str) -> bool;
/// Starts saving the file at a link under a name (P.49); the path it gets, or `None` when the
/// link was refused.
pub type Downloader = fn(&str, &str) -> Option<String>;
/// Plays a video in a small window over the others (PictureInPicture, 2.3.18); `false` when no
/// window was opened.
pub type Player = fn(&Video) -> bool;

/// A video for [`Player`].
#[derive(Clone, Debug, PartialEq)]
pub struct Video {
    /// Its link (`https`).
    pub url: String,
    /// `(width, height)` in pixels, when Discord gave them.
    pub size: Option<(u32, u32)>,
    /// Start again at the end (PictureInPicture's `loop`).
    pub looping: bool,
    /// The window's title.
    pub title: String,
}

static OPENER: OnceLock<Opener> = OnceLock::new();
static APP_OPENER: OnceLock<Opener> = OnceLock::new();
static COPIER: OnceLock<Copier> = OnceLock::new();
static DOWNLOADER: OnceLock<Downloader> = OnceLock::new();
static PLAYER: OnceLock<Player> = OnceLock::new();

/// How links are opened. The first one set stays.
pub fn set_opener(open: Opener) {
    let _ = OPENER.set(open);
}

/// How an app's link is opened in its app (P.54, OpenInApp's only: the shared [`open`] keeps to
/// `https`). The first one set stays.
pub fn set_app_opener(open: Opener) {
    let _ = APP_OPENER.set(open);
}

/// How texts are copied. The first one set stays.
pub fn set_copier(copy: Copier) {
    let _ = COPIER.set(copy);
}

/// How files are saved. The first one set stays.
pub fn set_downloader(download: Downloader) {
    let _ = DOWNLOADER.set(download);
}

/// How videos are played in a window. The first one set stays.
pub fn set_player(play: Player) {
    let _ = PLAYER.set(play);
}

/// Plays `video` in a window; `false` when there is no player or it refused.
pub fn play(video: &Video) -> bool {
    PLAYER.get().is_some_and(|play| play(video))
}

/// Starts saving `url` as `name`; the path, or `None` when there is no downloader or it refused.
pub fn download(url: &str, name: &str) -> Option<String> {
    DOWNLOADER.get().and_then(|d| d(url, name))
}

/// Opens `url`; `false` when there is no opener or it refused.
pub fn open(url: &str) -> bool {
    OPENER.get().is_some_and(|open| open(url))
}

/// Opens an app's link `url` in its app; `false` when there is no app opener or it refused.
pub fn open_app(url: &str) -> bool {
    APP_OPENER.get().is_some_and(|open| open(url))
}

/// Copies `text`; `false` when there is no copier or it refused.
pub fn copy(text: &str) -> bool {
    COPIER.get().is_some_and(|copy| copy(text))
}

/// Opens `url`, else shows it as a notification titled `title`. Whether it was opened.
pub fn open_or_tell(host: &mut dyn Host, title: &str, url: &str) -> bool {
    let opened = open(url);
    if !opened {
        host.notify(title, url);
    }
    opened
}

/// Copies `text`, else shows it as a notification titled `title`. Whether it was copied.
pub fn copy_or_tell(host: &mut dyn Host, title: &str, text: &str) -> bool {
    let copied = copy(text);
    if !copied {
        host.notify(title, text);
    }
    copied
}

/// `text` as JavaScript's `encodeURIComponent` writes it: letters, digits and `-_.!~*'()` as they
/// are, every other byte of its UTF-8 as `%XX`.
pub fn encode_uri_component(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for b in text.bytes() {
        if b.is_ascii_alphanumeric() || b"-_.!~*'()".contains(&b) {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encoding_matches_encode_uri_component() {
        assert_eq!(
            encode_uri_component("https://cdn.discordapp.com/a b/ü.png?ex=1&is=2"),
            "https%3A%2F%2Fcdn.discordapp.com%2Fa%20b%2F%C3%BC.png%3Fex%3D1%26is%3D2"
        );
        assert_eq!(encode_uri_component("-_.!~*'()"), "-_.!~*'()");
    }

    #[test]
    fn without_an_opener_or_copier_the_text_is_shown() {
        // Nothing is set in this test binary: the notification carries the text.
        let mut host = crate::testutil::Rec::default();
        assert!(!open_or_tell(&mut host, "T", "https://example.com/"));
        assert!(!copy_or_tell(
            &mut host,
            "T",
            "<https://discord.com/users/1>"
        ));
        assert_eq!(
            host.notes,
            [
                ("T".to_string(), "https://example.com/".to_string()),
                ("T".to_string(), "<https://discord.com/users/1>".to_string()),
            ]
        );
    }
}
