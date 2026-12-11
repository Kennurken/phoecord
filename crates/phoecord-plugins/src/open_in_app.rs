//! OpenInApp: open links in their apps instead of the browser (Vencord: OpenInApp).
//!
//! Ported from Vencord `src/plugins/openInApp/index.ts` and `native.ts` (GPL-3.0-or-later,
//! Copyright (c) 2023 Vendicated and contributors; authors Ven, surgedevs). Vencord catches a
//! click on a link in chat: a Spotify, Steam, Epic Games, Tidal or Apple Music link (each
//! switched by its setting, all on) opens in its app through the app's own link
//! (`spotify://track/…`, `steam://openurl/…`, `com.epicgames.launcher://store/…`, `tidal://…`,
//! `itunes://music.apple.com/us/…`), with a toast "Opened link in native app". Short links
//! (`spotify.link`, `s.team`) are first followed to where they point. In a user's profile, a
//! linked Spotify or Steam account opens in its app too.
//!
//! Here (task P.54) Phoenix's link clicks do not reach plugins, so the message menu gets "Open in
//! App": it asks Discord for the message and opens the first of its links (in its text, then its
//! embeds) that an app takes, after following a short link (`HEAD`, the `location` header, at most
//! five hops, through `Host::fetch_with` to the two short link hosts only). The app's link is opened
//! by the loader's app opener (`outside::open_app`), which takes these five schemes only; the
//! opener every other plugin shares keeps to `https`. Unlike Vencord, a Spotify link's
//! query (`?si=…`) is not carried into the app's link. Not ported: a plain click on a link (no hook
//! on Phoenix's link opening yet) and the profile's linked accounts (the loader opens those itself,
//! outside the plugin chain).

use crate::outside;
use phoecord_core::plugin::HostResponse;
use phoecord_core::{Event, EventKind, Host, Manifest, MenuEntry, Plugin, UiEvent, Val, Verdict};
use regex::Regex;
use std::sync::OnceLock;

const PLUGIN_ID: &str = "open_in_app";
/// The message menu entry.
const MENU_OPEN: &str = "open_in_app";
/// The most redirects followed for a short link.
const HOPS: usize = 5;
/// The schemes the apps' links use (Vencord's `ALLOWED_PROTOCOLS`).
pub const APP_SCHEMES: [&str; 5] = [
    "spotify:",
    "steam:",
    "com.epicgames.launcher:",
    "tidal:",
    "itunes:",
];

/// One of Vencord's rules: its setting, the link it takes and the app's link it makes.
pub struct Rule {
    pub key: &'static str,
    pattern: &'static str,
    short: Option<&'static str>,
    make: fn(&regex::Captures) -> String,
}

/// Vencord's rules, in its order.
pub const RULES: [Rule; 5] = [
    Rule {
        key: "spotify",
        pattern: r"^https://open\.spotify\.com/(?:intl-[a-z]{2}/)?(track|album|artist|playlist|user|episode|prerelease)/([^?#]+)",
        short: Some(r"^https://spotify\.link/.+$"),
        make: |c| format!("spotify://{}/{}", &c[1], &c[2]),
    },
    Rule {
        key: "steam",
        pattern: r"^https://(steamcommunity\.com|(?:help|store)\.steampowered\.com)/.+$",
        short: Some(r"^https://s\.team/.+$"),
        make: |c| format!("steam://openurl/{}", &c[0]),
    },
    Rule {
        key: "epic",
        pattern: r"^https://store\.epicgames\.com/(.+)$",
        short: None,
        make: |c| format!("com.epicgames.launcher://store/{}", &c[1]),
    },
    Rule {
        key: "tidal",
        pattern: r"^https://(?:listen\.)?tidal\.com/(?:browse/)?(track|album|artist|playlist|user|video|mix)/([a-f0-9-]+).*",
        short: None,
        make: |c| format!("tidal://{}/{}", &c[1], &c[2]),
    },
    Rule {
        key: "itunes",
        pattern: r"^https://(?:geo\.)?music\.apple\.com/([a-z]{2}/)?(album|artist|playlist|song|curator)/([^/?#]+)/?([^/?#]+)?(?:\?.*)?(?:#.*)?$",
        short: None,
        make: |c| match c.get(4) {
            Some(id) => format!(
                "itunes://music.apple.com/us/{}/{}/{}",
                &c[2],
                &c[3],
                id.as_str()
            ),
            None => format!("itunes://music.apple.com/us/{}/{}", &c[2], &c[3]),
        },
    },
];

fn compiled() -> &'static [(Regex, Option<Regex>); 5] {
    static RES: OnceLock<[(Regex, Option<Regex>); 5]> = OnceLock::new();
    RES.get_or_init(|| {
        RULES.each_ref().map(|r| {
            (
                Regex::new(r.pattern).expect("rule"),
                r.short.map(|s| Regex::new(s).expect("short link")),
            )
        })
    })
}

fn on(host: &dyn Host, key: &str) -> bool {
    host.setting(key).and_then(|v| v.as_bool()).unwrap_or(true)
}

/// The app's link for `url` by the rules switched on, when one takes it.
pub fn app_link(url: &str, enabled: impl Fn(&str) -> bool) -> Option<String> {
    RULES
        .iter()
        .zip(compiled())
        .filter(|(r, _)| enabled(r.key))
        .find_map(|(r, (re, _))| re.captures(url).map(|c| (r.make)(&c)))
}

/// Whether `url` is a short link of a rule switched on.
pub fn is_short(url: &str, enabled: impl Fn(&str) -> bool) -> bool {
    RULES
        .iter()
        .zip(compiled())
        .any(|(r, (_, s))| enabled(r.key) && s.as_ref().is_some_and(|s| s.is_match(url)))
}

/// Where the short link `url` points, following redirects (Vencord's `resolveRedirect`).
fn resolve(host: &mut dyn Host, url: &str, enabled: &impl Fn(&str) -> bool) -> String {
    let mut at = url.to_string();
    for _ in 0..HOPS {
        if !is_short(&at, enabled) {
            break;
        }
        let next = match host.fetch_with("HEAD", &at, &[], None) {
            Ok(HostResponse { headers, .. }) => headers
                .into_iter()
                .find(|(k, _)| k == "location")
                .map(|(_, v)| v),
            Err(_) => None,
        };
        match next {
            Some(n) if n.starts_with("https://") => at = n,
            _ => break,
        }
    }
    at
}

/// The links of `text`, in order: each `https://` up to a space or a closing mark.
pub fn links_in(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut rest = text;
    while let Some(i) = rest.find("https://") {
        let tail = &rest[i..];
        let end = tail
            .find(|c: char| c.is_whitespace() || matches!(c, '<' | '>' | '"' | ')' | ']' | '|'))
            .unwrap_or(tail.len());
        let link = tail[..end].trim_end_matches(['.', ',', '!', '?', ':', ';', '*', '_', '~']);
        if link.len() > "https://".len() {
            out.push(link.to_string());
        }
        rest = &tail[end..];
    }
    out
}

/// The links of `message`: its text's, then its embeds'.
fn links_of(message: &Val) -> Vec<String> {
    let mut out = links_in(message.str_at(&["content"]).unwrap_or(""));
    for e in message.get("embeds").map(Val::as_list).unwrap_or(&[]) {
        if let Some(u) = e.str_at(&["url"])
            && !out.iter().any(|o| o == u)
        {
            out.push(u.to_string());
        }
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

pub struct OpenInApp {
    manifest: Manifest,
}

impl OpenInApp {
    pub fn new() -> OpenInApp {
        let mut m = Manifest::new(
            PLUGIN_ID,
            "OpenInApp",
            env!("CARGO_PKG_VERSION"),
            "Open links in their respective apps instead of your browser",
        );
        m.authors = vec!["Ven".into(), "surgedevs".into()];
        m.vencord = Some("OpenInApp".into());
        m.menu = vec![MenuEntry::new(MENU_OPEN, "menu-open-in-app").with_icon("WindowLaunch")];
        m.fetch = vec!["spotify.link".into(), "s.team".into()];
        OpenInApp { manifest: m }
    }

    fn open(&self, host: &mut dyn Host, channel: u64, id: u64) {
        let title = host.t("menu-open-in-app", &[]);
        let links = fetch(host, channel, id)
            .map(|m| links_of(&m))
            .unwrap_or_default();
        let settings: Vec<(&str, bool)> = RULES.iter().map(|r| (r.key, on(host, r.key))).collect();
        let enabled = |k: &str| settings.iter().any(|(key, v)| *key == k && *v);
        for link in links {
            let link = if is_short(&link, enabled) {
                resolve(host, &link, &enabled)
            } else {
                link
            };
            if let Some(app) = app_link(&link, enabled) {
                let body = if outside::open_app(&app) {
                    host.t("open-in-app-opened", &[])
                } else {
                    app
                };
                host.notify(&title, &body);
                return;
            }
        }
        let body = host.t("open-in-app-none", &[]);
        host.notify(&title, &body);
    }
}

impl Default for OpenInApp {
    fn default() -> Self {
        Self::new()
    }
}

impl Plugin for OpenInApp {
    fn manifest(&self) -> &Manifest {
        &self.manifest
    }

    fn wants(&self, event: &EventKind) -> bool {
        matches!(event, EventKind::Ui { name } if *name == "menu_action")
    }

    fn on_event(&self, host: &mut dyn Host, event: Event<'_>) -> Verdict {
        if let Event::Ui(UiEvent::MenuAction {
            entry: MENU_OPEN,
            channel_id,
            message_id,
        }) = event
        {
            self.open(host, channel_id, message_id);
        }
        Verdict::Pass
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::{Rec, j};

    const ALL: fn(&str) -> bool = |_| true;

    #[test]
    fn each_rule_makes_its_apps_link() {
        let cases = [
            (
                "https://open.spotify.com/intl-de/track/4uLU6hMCjMI75M1A2tKUQC?si=abc",
                "spotify://track/4uLU6hMCjMI75M1A2tKUQC",
            ),
            (
                "https://store.steampowered.com/app/620/Portal_2/",
                "steam://openurl/https://store.steampowered.com/app/620/Portal_2/",
            ),
            (
                "https://store.epicgames.com/en-US/p/fortnite",
                "com.epicgames.launcher://store/en-US/p/fortnite",
            ),
            (
                "https://tidal.com/browse/track/12345abc?u",
                "tidal://track/12345abc",
            ),
            (
                "https://music.apple.com/kz/album/abbey-road/1441164426?i=1",
                "itunes://music.apple.com/us/album/abbey-road/1441164426",
            ),
            (
                "https://geo.music.apple.com/artist/the-beatles",
                "itunes://music.apple.com/us/artist/the-beatles",
            ),
        ];
        for (from, to) in cases {
            assert_eq!(app_link(from, ALL).as_deref(), Some(to), "{from}");
        }
        assert_eq!(app_link("https://youtube.com/watch?v=x", ALL), None);
        assert_eq!(
            app_link("https://store.epicgames.com/p/x", |k| k != "epic"),
            None
        );
        assert!(is_short("https://spotify.link/abc", ALL));
        assert!(!is_short("https://spotify.link/abc", |k| k != "spotify"));
        assert_eq!(APP_SCHEMES.len(), RULES.len());
    }

    #[test]
    fn links_are_read_from_the_text_and_the_embeds() {
        assert_eq!(
            links_in("see <https://a.b/c>, (https://d.e/f) and https://g.h/i."),
            ["https://a.b/c", "https://d.e/f", "https://g.h/i"]
        );
        let m = j(
            r#"{"content":"[song](https://open.spotify.com/track/1)","embeds":[{"url":"https://open.spotify.com/track/1"},{"url":"https://x.y/z"}]}"#,
        );
        assert_eq!(
            links_of(&m),
            ["https://open.spotify.com/track/1", "https://x.y/z"]
        );
    }

    fn host_with(content: &str) -> Rec {
        let mut host = Rec::default();
        let mut ok = HostResponse::new(200);
        ok.body = Some(j(&format!(r#"[{{"id":"20","content":{content:?}}}]"#)));
        host.rest_answers
            .insert("GET /channels/10/messages?limit=1&around=20".into(), ok);
        host
    }

    fn click(host: &mut Rec) {
        OpenInApp::new().on_event(
            host,
            Event::Ui(UiEvent::MenuAction {
                entry: MENU_OPEN,
                channel_id: 10,
                message_id: 20,
            }),
        );
    }

    #[test]
    fn the_entry_follows_a_short_link_and_opens_the_first_app_link() {
        let mut host = host_with("lol https://example.com https://spotify.link/xyz");
        let mut hop = HostResponse::new(307);
        hop.headers = vec![(
            "location".into(),
            "https://open.spotify.com/album/9?si=1".into(),
        )];
        host.fetch_answers
            .insert("HEAD https://spotify.link/xyz".into(), hop);
        click(&mut host);
        // No opener in tests: the app's link is shown instead.
        assert_eq!(
            host.notes,
            [("Open in App".into(), "spotify://album/9".into())]
        );
        assert_eq!(host.fetch_calls.len(), 1);
    }

    #[test]
    fn a_switched_off_app_and_a_message_without_links_are_said() {
        let mut host = host_with("https://open.spotify.com/track/1");
        host.settings.insert("spotify".into(), Val::Bool(false));
        click(&mut host);
        assert_eq!(host.notes[0].1, "No link in this message opens in an app.");
        let mut plain = host_with("hello");
        click(&mut plain);
        assert_eq!(plain.notes[0].1, "No link in this message opens in an app.");
    }
}
