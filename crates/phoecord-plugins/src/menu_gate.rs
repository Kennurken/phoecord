//! Which plugin menu entries a context menu draws for its target (a per-target predicate on top
//! of the entries a plugin declares in [`phoecord_core::Manifest::menu`]).
//!
//! A plugin declares an entry once, for every message or channel; the loader asks [`applies`]
//! when it builds the menu and leaves out the entries that do not apply, as Vencord's patches
//! only add them where they fit:
//!
//! * VoiceDownload's "Download voice message": voice messages only;
//! * MessageLogger's "View Edit History" and "Clear message history": messages it kept
//!   something of (an edit, a deletion);
//! * VoiceChatUtilities' "Voice Tools": voice and stage channels.
//!
//! The data is in the plugins' statics, so it is read in the process that runs the plugins:
//! the engine of an in-process launch, or the proxy. On the proxy transport the proxy pushes the
//! data itself to the loader ahead of time, as the sets of [`Kind`] ([`snapshot`], and a new one
//! after each [`changed`]), so that the loader decides from its own copy ([`answer_from`]) with no
//! round trip and the first frame of a menu is already right. An older proxy that pushes nothing
//! is asked per target over the pipe with [`code`] and [`answer`]. An entry nothing here knows is
//! always drawn.

use crate::{message_logger, voice_chat_utilities, voice_download};
use std::sync::{Condvar, Mutex, PoisonError};
use std::time::Duration;

/// One set of ids the menu gate decides from, as the proxy pushes it to the loader.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Kind {
    /// Voice messages seen (VoiceDownload): "Download voice message" is drawn on these.
    VoiceMessages = 1,
    /// Messages MessageLogger kept something of: its history entries are drawn on these.
    LoggedMessages = 2,
    /// Channels known not to be voice or stage channels: "Voice Tools" is left out on these (a
    /// channel never seen keeps it, as [`voice_chat_utilities::is_voice_channel`] says).
    NonVoiceChannels = 3,
}

impl Kind {
    pub const ALL: [Kind; 3] = [
        Kind::VoiceMessages,
        Kind::LoggedMessages,
        Kind::NonVoiceChannels,
    ];

    /// The kind of its number on the pipe.
    pub fn from_u8(n: u8) -> Option<Kind> {
        Kind::ALL.into_iter().find(|k| *k as u8 == n)
    }

    /// The entry of [`code`] `code` is decided by this kind.
    pub fn of_code(code: u8) -> Option<Kind> {
        match code {
            1 => Some(Kind::VoiceMessages),
            2 | 3 => Some(Kind::LoggedMessages),
            4 => Some(Kind::NonVoiceChannels),
            _ => None,
        }
    }

    /// The most ids the loader keeps of this kind (the oldest go first). The proxy keeps fewer of
    /// the messages (4096 voice messages, MessageLogger's `cache_size`); channels are all of the
    /// account's servers.
    pub fn cap(self) -> usize {
        match self {
            Kind::VoiceMessages => 8_192,
            Kind::LoggedMessages => 20_000,
            Kind::NonVoiceChannels => 50_000,
        }
    }
}

/// The ids of `kind` this process knows now.
pub fn snapshot(kind: Kind) -> Vec<u64> {
    match kind {
        Kind::VoiceMessages => voice_download::shared_voice().ids(),
        Kind::LoggedMessages => message_logger::shared_marks().ids(),
        Kind::NonVoiceChannels => voice_chat_utilities::non_voice_channels(),
    }
}

/// [`answer`] from the sets of [`Kind`]: `contains(kind, id)` says whether `id` is in that set.
/// The loader's copy of the sets answers so.
pub fn answer_from(code: u8, target: u64, contains: impl Fn(Kind, u64) -> bool) -> bool {
    match Kind::of_code(code) {
        Some(Kind::NonVoiceChannels) => !contains(Kind::NonVoiceChannels, target),
        Some(kind) => contains(kind, target),
        None => true,
    }
}

/// How many times the sets of [`Kind`] changed, and who waits for the next change.
static GENERATION: Mutex<u64> = Mutex::new(0);
static CHANGED: Condvar = Condvar::new();

/// Says that a set of [`Kind`] may have changed: the proxy pushes the difference to the loader.
pub fn changed() {
    let mut n = GENERATION.lock().unwrap_or_else(PoisonError::into_inner);
    *n = n.wrapping_add(1);
    CHANGED.notify_all();
}

/// The number of changes so far.
pub fn generation() -> u64 {
    *GENERATION.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Waits up to `limit` for a change after generation `seen`; returns the generation then.
pub fn wait_changed(seen: u64, limit: Duration) -> u64 {
    let n = GENERATION.lock().unwrap_or_else(PoisonError::into_inner);
    let (n, _) = CHANGED
        .wait_timeout_while(n, limit, |n| *n == seen)
        .unwrap_or_else(PoisonError::into_inner);
    *n
}

/// `plugin`'s `entry` as the number the loader sends over its pipe; `None` for an entry that is
/// always drawn.
pub fn code(plugin: &str, entry: &str) -> Option<u8> {
    match (plugin, entry) {
        (voice_download::PLUGIN_ID, voice_download::MENU_DOWNLOAD) => Some(1),
        ("message_logger", message_logger::MENU_HISTORY) => Some(2),
        ("message_logger", message_logger::MENU_CLEAR_MESSAGE) => Some(3),
        (voice_chat_utilities::PLUGIN_ID, voice_chat_utilities::MENU_TOOLS) => Some(4),
        _ => None,
    }
}

/// Whether the entry of [`code`] `code` is drawn for the message or channel `target`.
pub fn answer(code: u8, target: u64) -> bool {
    match code {
        1 => voice_download::is_voice(target),
        2 | 3 => message_logger::shared_marks().get(target).is_some(),
        4 => voice_chat_utilities::is_voice_channel(target),
        _ => true,
    }
}

/// [`answer`] for an entry by name.
pub fn applies(plugin: &str, entry: &str, target: u64) -> bool {
    code(plugin, entry).is_none_or(|c| answer(c, target))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unknown_entries_are_always_drawn() {
        assert!(applies("view_raw", "view_raw", 1));
        assert_eq!(code("view_raw", "view_raw"), None);
    }

    #[test]
    fn each_gated_entry_has_a_code() {
        for (p, e) in [
            ("voice_download", "voice_download"),
            ("message_logger", "view_edit_history"),
            ("message_logger", "clear_message_history"),
            ("voice_chat_utilities", "voice_tools"),
        ] {
            assert!(code(p, e).is_some(), "{p}/{e}");
        }
    }

    #[test]
    fn the_sets_decide_as_the_plugins_do() {
        let sets = |kind: Kind, id: u64| match kind {
            Kind::VoiceMessages => id == 10,
            Kind::LoggedMessages => id == 20,
            Kind::NonVoiceChannels => id == 30,
        };
        assert!(answer_from(1, 10, sets));
        assert!(!answer_from(1, 20, sets));
        assert!(answer_from(2, 20, sets));
        assert!(answer_from(3, 20, sets));
        assert!(!answer_from(3, 10, sets));
        // Voice Tools: left out on a known text channel, kept on any other.
        assert!(!answer_from(4, 30, sets));
        assert!(answer_from(4, 31, sets));
        assert!(answer_from(99, 1, sets));
    }

    #[test]
    fn kinds_round_trip_their_numbers() {
        for k in Kind::ALL {
            assert_eq!(Kind::from_u8(k as u8), Some(k));
        }
        assert_eq!(Kind::from_u8(0), None);
        for code in 1..=4 {
            assert!(Kind::of_code(code).is_some());
        }
    }

    #[test]
    fn a_change_wakes_the_waiter() {
        let seen = generation();
        let waiter = std::thread::spawn(move || wait_changed(seen, Duration::from_secs(10)));
        std::thread::sleep(Duration::from_millis(20));
        changed();
        assert_ne!(waiter.join().unwrap(), seen);
    }

    #[test]
    fn a_message_with_nothing_kept_has_no_history_entries() {
        assert!(!applies("message_logger", "view_edit_history", 777_001));
        assert!(!applies("message_logger", "clear_message_history", 777_001));
    }
}
