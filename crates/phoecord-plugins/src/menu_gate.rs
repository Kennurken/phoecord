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
//! the engine of an in-process launch, or the proxy (the loader then asks over its pipe with
//! [`code`] and [`answer`]). An entry nothing here knows is always drawn.

use crate::{message_logger, voice_chat_utilities, voice_download};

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
    fn a_message_with_nothing_kept_has_no_history_entries() {
        assert!(!applies("message_logger", "view_edit_history", 777_001));
        assert!(!applies("message_logger", "clear_message_history", 777_001));
    }
}
