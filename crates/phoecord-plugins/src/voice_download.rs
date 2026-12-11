//! VoiceDownload: a way to save a voice message (Vencord: VoiceDownload).
//!
//! Ported from Vencord `src/plugins/voiceDownload/index.tsx` (GPL-3.0-or-later, Copyright (c)
//! 2024 Vendicated and contributors; author puv). Vencord adds a download button to the voice
//! message's player; on the desktop it opens the file's link in the browser.
//!
//! Here the message menu gets "Download voice message": it asks Discord for the clicked message
//! (`GET /channels/{id}/messages?limit=1&around={id}`) and answers with the file's link in a
//! message only the user sees; opening it saves the file the same way. A plugin cannot add the
//! entry to voice messages only, so it is on every message and says when there is nothing to
//! download. Only links to Discord's attachment hosts are shown.
//!
//! needs: a button on the player (a Phase 2 UI hook), and a host call that saves a file.

use phoecord_core::plugin::HostResponse;
use phoecord_core::{Event, EventKind, Host, Manifest, MenuEntry, Plugin, UiEvent, Val, Verdict};

/// The message context menu entry.
const MENU_DOWNLOAD: &str = "voice_download";
const PLUGIN_ID: &str = "voice_download";
/// The message flag of a voice message (`IS_VOICE_MESSAGE`).
const VOICE_MESSAGE: i64 = 1 << 13;
/// Where Discord serves attachments.
const HOSTS: &[&str] = &[
    "https://cdn.discordapp.com/attachments/",
    "https://media.discordapp.net/attachments/",
];

pub struct VoiceDownload {
    manifest: Manifest,
}

impl VoiceDownload {
    pub fn new() -> VoiceDownload {
        let mut manifest = Manifest::new(
            PLUGIN_ID,
            "VoiceDownload",
            env!("CARGO_PKG_VERSION"),
            "Download voice messages",
        );
        manifest.authors = vec!["puv".into()];
        manifest.vencord = Some("VoiceDownload".into());
        manifest.menu =
            vec![MenuEntry::new(MENU_DOWNLOAD, "menu-voice-download").with_icon("Download")];
        VoiceDownload { manifest }
    }
}

impl Default for VoiceDownload {
    fn default() -> Self {
        Self::new()
    }
}

/// Whether `url` can be shown: one of Discord's attachment links, with nothing that would end
/// the `<…>` around it.
fn is_attachment_link(url: &str) -> bool {
    HOSTS.iter().any(|host| url.starts_with(host))
        && !url
            .chars()
            .any(|c| c.is_whitespace() || c.is_control() || matches!(c, '<' | '>'))
}

/// The links of the voice files `message` carries: the attachments of a voice message, or any
/// attachment with a waveform.
fn voice_links(message: &Val) -> Vec<&str> {
    let flagged = matches!(message.at(&["flags"]), Some(Val::Int(f)) if f & VOICE_MESSAGE != 0);
    message
        .at(&["attachments"])
        .map(Val::as_list)
        .unwrap_or_default()
        .iter()
        .filter(|a| flagged || a.str_at(&["waveform"]).is_some())
        .filter_map(|a| a.str_at(&["url"]))
        .filter(|url| is_attachment_link(url))
        .collect()
}

/// What the click answers with.
fn answer(host: &mut dyn Host, channel_id: u64, message_id: u64) -> String {
    let route = format!("/channels/{channel_id}/messages?limit=1&around={message_id}");
    let page = match host.rest("GET", &route, None) {
        Ok(HostResponse {
            status: 200..=299,
            body,
            ..
        }) => body.unwrap_or(Val::Null),
        Ok(HostResponse { status, .. }) => {
            let error = format!("HTTP {status}");
            return host.t("voice_download-failed", &[("error", &error)]);
        }
        Err(e) => return host.t("voice_download-failed", &[("error", &e)]),
    };
    let Some(message) = page
        .as_list()
        .iter()
        .find(|m| m.id_at(&["id"]) == Some(message_id))
    else {
        return host.t("voice_download-not-found", &[]);
    };
    let links = voice_links(message);
    if links.is_empty() {
        return host.t("voice_download-not-voice", &[]);
    }
    links
        .iter()
        .map(|url| host.t("voice_download-link", &[("url", &format!("<{url}>"))]))
        .collect::<Vec<_>>()
        .join("\n")
}

impl Plugin for VoiceDownload {
    fn manifest(&self) -> &Manifest {
        &self.manifest
    }

    fn wants(&self, event: &EventKind) -> bool {
        matches!(
            event,
            EventKind::Ui {
                name: "menu_action"
            }
        )
    }

    fn on_event(&self, host: &mut dyn Host, event: Event<'_>) -> Verdict {
        if let Event::Ui(UiEvent::MenuAction {
            entry: MENU_DOWNLOAD,
            channel_id,
            message_id,
        }) = event
        {
            let text = answer(host, channel_id, message_id);
            host.emit_dispatch(crate::commands::local_message(channel_id, &text));
        }
        Verdict::Pass
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::Rec;

    const ROUTE: &str = "/channels/9/messages?limit=1&around=5";
    const FILE: &str = "https://cdn.discordapp.com/attachments/9/5/voice-message.ogg?ex=1&hm=2";

    fn click(h: &mut Rec, entry: &str) {
        VoiceDownload::new().on_event(
            h,
            Event::Ui(UiEvent::MenuAction {
                entry,
                channel_id: 9,
                message_id: 5,
            }),
        );
    }

    fn shown(message: &str) -> String {
        let mut h = Rec::default().answer("GET", ROUTE, 200, &format!("[{message}]"));
        click(&mut h, MENU_DOWNLOAD);
        let sent = h.dispatched.last().expect("a local message");
        assert_eq!(sent.str_at(&["d", "channel_id"]), Some("9"));
        assert_eq!(sent.at(&["d", "flags"]), Some(&Val::Int(64)));
        sent.str_at(&["d", "content"]).unwrap().to_string()
    }

    #[test]
    fn a_voice_message_answers_with_its_link() {
        let text = shown(&format!(
            r#"{{"id":"5","flags":8192,"attachments":[{{"url":"{FILE}"}}]}}"#
        ));
        assert!(text.contains(&format!("<{FILE}>")), "{text}");
    }

    #[test]
    fn a_waveform_marks_a_voice_file_without_the_flag() {
        let text = shown(&format!(
            r#"{{"id":"5","attachments":[{{"url":"{FILE}","waveform":"AAA="}}]}}"#
        ));
        assert!(text.contains(FILE), "{text}");
    }

    #[test]
    fn other_messages_and_foreign_links_show_no_link() {
        for message in [
            r#"{"id":"5","content":"hi"}"#.to_string(),
            format!(r#"{{"id":"5","flags":0,"attachments":[{{"url":"{FILE}"}}]}}"#),
            r#"{"id":"5","flags":8192,"attachments":[{"url":"https://example.com/a.ogg"}]}"#.into(),
            r#"{"id":"5","flags":8192,"attachments":[{"url":"https://cdn.discordapp.com/attachments/a> b"}]}"#.into(),
        ] {
            let text = shown(&message);
            assert!(!text.contains("http"), "{message} -> {text}");
        }
    }

    #[test]
    fn a_refusal_and_a_missing_message_are_said() {
        let mut h = Rec::default();
        click(&mut h, MENU_DOWNLOAD);
        let text = h.dispatched[0].str_at(&["d", "content"]).unwrap();
        assert!(text.contains("HTTP 404"), "{text}");
        assert!(!shown(r#"{"id":"6","flags":8192}"#).contains("http"));
    }

    #[test]
    fn another_entry_does_nothing() {
        let mut h = Rec::default();
        click(&mut h, "view_raw");
        assert!(h.dispatched.is_empty());
    }
}
