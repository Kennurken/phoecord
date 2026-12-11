//! ImageFilename: an image's file name (Vencord: ImageFilename).
//!
//! Ported from Vencord `src/plugins/imageFilename/index.ts` (GPL-3.0-or-later, Copyright (c) 2025
//! Vendicated and contributors; author Ven). Vencord gives each image in chat a tooltip: its file
//! name, the last part of its link's path, when the path ends in `.png`, `.jpg`, `.jpeg`, `.gif`,
//! `.webp` or `.avif`; the whole link with `showFullUrl` on, and always for a GIF of Tenor, Giphy
//! or Imgur, whose file names say nothing.
//!
//! Here (task P.52) Phoenix has no tooltip layer a plugin can use, so the message menu gets
//! "Image File Names": it asks Discord for the message and shows, in a notification, the same
//! text Vencord's tooltip would for each of its images (attachments, then embed pictures), one
//! per line. Not ported: the tooltip itself (no hook on hovering an image yet).

use phoecord_core::plugin::HostResponse;
use phoecord_core::{Event, EventKind, Host, Manifest, MenuEntry, Plugin, UiEvent, Val, Verdict};

const PLUGIN_ID: &str = "image_filename";
/// The message menu entry.
const MENU_NAMES: &str = "image_filenames";
/// Vencord's `ImageExtensionRe`.
const EXTENSIONS: [&str; 6] = [".png", ".jpg", ".jpeg", ".gif", ".webp", ".avif"];
/// Vencord's `GifHostRegex`: these hosts and their subdomains.
const GIF_HOSTS: [&str; 3] = ["tenor.com", "giphy.com", "imgur.com"];

fn host_and_path(url: &str) -> Option<(&str, &str)> {
    let rest = url
        .strip_prefix("https://")
        .or_else(|| url.strip_prefix("http://"))?;
    let end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let host = rest[..end].rsplit('@').next().unwrap_or("");
    let host = host.split(':').next().unwrap_or("");
    let tail = &rest[end..];
    let path = tail.split(['?', '#']).next().unwrap_or("");
    (!host.is_empty()).then_some((host, path))
}

fn is_gif_host(host: &str) -> bool {
    let host = host.to_ascii_lowercase();
    GIF_HOSTS
        .iter()
        .any(|g| host == *g || host.ends_with(&format!(".{g}")))
}

/// Vencord's `getTitle` for the image at `src`: its file name, or `src` itself for a GIF host or
/// with `full` (`showFullUrl`); `None` when the link does not end in an image's extension.
pub fn title(src: &str, full: bool) -> Option<String> {
    let (host, path) = host_and_path(src)?;
    let gif = is_gif_host(host);
    let lower = path.to_ascii_lowercase();
    if !gif && !EXTENSIONS.iter().any(|e| lower.ends_with(e)) {
        return None;
    }
    if gif || full {
        Some(src.to_string())
    } else {
        path.rsplit('/').next().map(str::to_string)
    }
}

/// The links of `message`'s images: attachments, then each embed's link, picture and thumbnail.
pub fn image_links(message: &Val) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut add = |u: Option<&str>| {
        if let Some(u) = u
            && !out.iter().any(|o| o == u)
        {
            out.push(u.to_string());
        }
    };
    for a in message.get("attachments").map(Val::as_list).unwrap_or(&[]) {
        add(a.str_at(&["url"]));
    }
    for e in message.get("embeds").map(Val::as_list).unwrap_or(&[]) {
        if matches!(e.str_at(&["type"]), Some("image" | "gifv")) {
            add(e.str_at(&["url"]));
        }
        add(e.str_at(&["image", "url"]));
        add(e.str_at(&["thumbnail", "url"]));
    }
    out
}

fn fetch(host: &mut dyn Host, channel: u64, id: u64) -> Option<Val> {
    let route = format!("/channels/{channel}/messages?limit=1&around={id}");
    match host.rest("GET", &route, None).ok()? {
        HostResponse {
            status: 200..=299,
            body: Some(page),
            ..
        } => page
            .as_list()
            .iter()
            .find(|m| m.id_at(&["id"]) == Some(id))
            .cloned(),
        _ => None,
    }
}

pub struct ImageFilename {
    manifest: Manifest,
}

impl ImageFilename {
    pub fn new() -> ImageFilename {
        let mut m = Manifest::new(
            PLUGIN_ID,
            "ImageFilename",
            env!("CARGO_PKG_VERSION"),
            "Display the file name of images & GIFs as a tooltip when hovering over them",
        );
        m.authors = vec!["Ven".into()];
        m.vencord = Some("ImageFilename".into());
        m.menu = vec![MenuEntry::new(MENU_NAMES, "menu-image-filenames").with_icon("ImageText")];
        ImageFilename { manifest: m }
    }

    fn show(&self, host: &mut dyn Host, channel: u64, id: u64) {
        let full = host
            .setting("showFullUrl")
            .and_then(|v| v.as_bool())
            .unwrap_or(false);
        let titles: Vec<String> = fetch(host, channel, id)
            .map(|m| image_links(&m))
            .unwrap_or_default()
            .iter()
            .filter_map(|u| title(u, full))
            .collect();
        let head = host.t("menu-image-filenames", &[]);
        let body = if titles.is_empty() {
            host.t("image-filename-none", &[])
        } else {
            titles.join("\n")
        };
        host.notify(&head, &body);
    }
}

impl Default for ImageFilename {
    fn default() -> Self {
        Self::new()
    }
}

impl Plugin for ImageFilename {
    fn manifest(&self) -> &Manifest {
        &self.manifest
    }

    fn wants(&self, event: &EventKind) -> bool {
        matches!(event, EventKind::Ui { name } if *name == "menu_action")
    }

    fn on_event(&self, host: &mut dyn Host, event: Event<'_>) -> Verdict {
        if let Event::Ui(UiEvent::MenuAction {
            entry: MENU_NAMES,
            channel_id,
            message_id,
        }) = event
        {
            self.show(host, channel_id, message_id);
        }
        Verdict::Pass
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::{Rec, j};

    #[test]
    fn titles_are_made_as_vencord_makes_them() {
        let png = "https://cdn.discordapp.com/attachments/1/2/Cat%20Photo.PNG?ex=1";
        assert_eq!(title(png, false).as_deref(), Some("Cat%20Photo.PNG"));
        assert_eq!(title(png, true).as_deref(), Some(png));
        let tenor = "https://media.tenor.com/abc/tenor.mp4";
        assert_eq!(title(tenor, false).as_deref(), Some(tenor));
        assert_eq!(
            title("https://i.imgur.com/x", false).as_deref(),
            Some("https://i.imgur.com/x")
        );
        assert_eq!(
            title("https://cdn.discordapp.com/a/b/file.zip", false),
            None
        );
        assert_eq!(title("https://nottenor.com/a.txt", false), None);
        assert_eq!(title("not a link", false), None);
    }

    fn host_with(message: &str) -> Rec {
        let mut host = Rec::default();
        let mut ok = HostResponse::new(200);
        ok.body = Some(j(&format!("[{message}]")));
        host.rest_answers
            .insert("GET /channels/10/messages?limit=1&around=20".into(), ok);
        host
    }

    fn click(host: &mut Rec) {
        ImageFilename::new().on_event(
            host,
            Event::Ui(UiEvent::MenuAction {
                entry: MENU_NAMES,
                channel_id: 10,
                message_id: 20,
            }),
        );
    }

    #[test]
    fn the_entry_lists_the_names_of_the_messages_images() {
        let message = r#"{"id":"20","attachments":[
            {"url":"https://cdn.discordapp.com/attachments/1/2/a.png?ex=1"},
            {"url":"https://cdn.discordapp.com/attachments/1/3/notes.txt"}],
            "embeds":[{"type":"gifv","url":"https://tenor.com/view/cat-123"},
                      {"type":"rich","image":{"url":"https://example.org/i/b.webp"}}]}"#;
        let mut host = host_with(message);
        click(&mut host);
        assert_eq!(
            host.notes,
            [(
                "Image File Names".into(),
                "a.png\nhttps://tenor.com/view/cat-123\nb.webp".into()
            )]
        );
        let mut full = host_with(message);
        full.settings.insert("showFullUrl".into(), Val::Bool(true));
        click(&mut full);
        assert!(
            full.notes[0]
                .1
                .starts_with("https://cdn.discordapp.com/attachments/1/2/a.png")
        );
        let mut none = host_with(r#"{"id":"20","content":"hi"}"#);
        click(&mut none);
        assert_eq!(none.notes[0].1, "This message has no images.");
    }
}
