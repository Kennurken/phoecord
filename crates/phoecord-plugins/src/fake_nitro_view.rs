//! What FakeNitro shows on screen (task 2.4.9): received links that stand for an emoji or a
//! sticker, as data a UI draws in their place.
//!
//! Adapted from Vencord `src/plugins/fakeNitro/index.tsx` (`transformAst`,
//! `patchFakeNitroStickers`, `shouldIgnoreEmbed`, `filterAttachments`; GPL-3.0-or-later,
//! Copyright (c) 2022 Vendicated and contributors).
//!
//! The `fake_nitro` plugin fills [`shared_view`] from what the client receives: your real Nitro
//! tier (before it unlocks the pickers), the names of your servers' emoji and stickers (`READY`,
//! `GUILD_CREATE`, `GUILD_EMOJIS_UPDATE`, `GUILD_STICKERS_UPDATE`) and, for each message with
//! such a link, its [`Transformed`] ([`View::message`]). A row asks by message id; the ranges are
//! byte ranges of the message's own text. Traffic is not changed for this.
//!
//! The notice Vencord adds to the popout of such an emoji or sticker is the loader's
//! `phoenix-fake-nitro-emoji` and `phoenix-fake-nitro-sticker`.
//!
//! # Images (task 2.4.10)
//!
//! A row draws each emoji and sticker from [`FakeEmoji::image_url`] and
//! [`FakeSticker::image_url`]. Once rows draw them in this process ([`View::show_images`]), the
//! plugin hides what would show them twice ([`View::hide_embeds`], Vencord's `shouldIgnoreEmbed`
//! and `filterAttachments`): the image embeds of the [`Transformed::hidden`] links and the GIF
//! attachments that are stickers, in `MESSAGE_CREATE`, `MESSAGE_UPDATE` and the history. Before
//! that the client is left to show them, so nothing goes from the screen with nothing in its
//! place.

use crate::state::Bounded;
use phoecord_core::route::query_pairs;
use phoecord_core::{Host, Val};
use std::ops::Range;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};

/// Gateway events [`View::observe`] reads.
pub const EVENTS: &[&str] = &[
    "READY",
    "USER_UPDATE",
    "GUILD_CREATE",
    "GUILD_EMOJIS_UPDATE",
    "GUILD_STICKERS_UPDATE",
    "MESSAGE_CREATE",
    "MESSAGE_UPDATE",
];
const NAMES: usize = 50_000;
const MESSAGES: usize = 5_000;

/// Vencord's `transformEmojis`, `transformStickers` and `transformCompoundSentence`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rules {
    pub emojis: bool,
    pub stickers: bool,
    /// Also in a message that says more than the one link.
    pub compound: bool,
}

impl Default for Rules {
    fn default() -> Self {
        Rules {
            emojis: true,
            stickers: true,
            compound: false,
        }
    }
}

impl Rules {
    pub fn read(host: &dyn Host) -> Rules {
        let flag = |k: &str, d: bool| host.setting(k).and_then(|v| v.as_bool()).unwrap_or(d);
        Rules {
            emojis: flag("transformEmojis", true),
            stickers: flag("transformStickers", true),
            compound: flag("transformCompoundSentence", false),
        }
    }
}

/// A link to draw as the emoji it points at.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FakeEmoji {
    /// The bytes of the message's text the emoji replaces (the whole masked link).
    pub range: Range<usize>,
    pub id: u64,
    /// Without colons.
    pub name: String,
    pub animated: bool,
}

/// A link or GIF attachment to draw as a sticker.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FakeSticker {
    /// The bytes of the message's text to take out; `None` for one that came as an attachment.
    pub range: Option<Range<usize>>,
    pub id: u64,
    pub name: String,
    /// An animated sticker, sent as a GIF.
    pub gif: bool,
}

impl FakeEmoji {
    /// The emoji's picture, `size` pixels (a GIF when animated).
    pub fn image_url(&self, size: u32) -> String {
        let ext = if self.animated { "gif" } else { "webp" };
        format!(
            "https://cdn.discordapp.com/emojis/{}.{ext}?size={size}",
            self.id
        )
    }
}

impl FakeSticker {
    /// The sticker's picture, `size` pixels.
    pub fn image_url(&self, size: u32) -> String {
        let ext = if self.gif { "gif" } else { "png" };
        format!(
            "https://media.discordapp.net/stickers/{}.{ext}?size={size}",
            self.id
        )
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Transformed {
    pub emojis: Vec<FakeEmoji>,
    pub stickers: Vec<FakeSticker>,
    /// The links drawn as emoji or stickers: their image embeds and GIF attachments are not shown.
    pub hidden: Vec<String>,
}

impl Transformed {
    pub fn is_empty(&self) -> bool {
        self.emojis.is_empty() && self.stickers.is_empty()
    }
}

/// The links of a message: the range of the text each takes (a masked link's whole
/// `[name](link)`) and its address.
fn links(text: &str) -> Vec<(Range<usize>, &str)> {
    let mut out = Vec::new();
    let mut from = 0;
    while let Some(found) = text[from..].find("http") {
        let start = from + found;
        let rest = &text[start..];
        if !(rest.starts_with("https://") || rest.starts_with("http://")) {
            from = start + 4;
            continue;
        }
        let end = rest
            .find(|c: char| c.is_whitespace() || matches!(c, ')' | '>' | '<'))
            .map_or(text.len(), |n| start + n);
        let url = &text[start..end];
        let mut range = start..end;
        if text[..start].ends_with("](")
            && text[end..].starts_with(')')
            && let Some(open) = text[..start - 2].rfind('[')
        {
            range = open..end + 1;
        }
        out.push((range, url));
        from = end;
    }
    out
}

/// The digits right after `marker` in `url` that `after` follows, as an id; with what follows.
fn id_after<'a>(url: &'a str, marker: &str) -> Option<(u64, &'a str)> {
    let rest = &url[url.find(marker)? + marker.len()..];
    let end = rest.find(|c: char| !c.is_ascii_digit())?;
    Some((rest[..end].parse().ok()?, &rest[end..]))
}

fn param(url: &str, name: &str) -> Option<String> {
    let query = url.split_once('?')?.1;
    query_pairs(query)
        .into_iter()
        .find(|(key, value)| key == name && !value.is_empty())
        .map(|(_, value)| value)
}

/// The emoji a link stands for: its id and extension.
fn emoji_link(url: &str) -> Option<(u64, &str)> {
    let (id, rest) = id_after(url, "/emojis/")?;
    let ext = rest.strip_prefix('.')?;
    ["png", "webp", "gif"]
        .into_iter()
        .find(|e| ext.starts_with(e))
        .map(|e| (id, e))
}

fn sticker_link(url: &str) -> Option<u64> {
    let (id, rest) = id_after(url, "/stickers/")?;
    rest.starts_with('.').then_some(id)
}

/// An animated sticker FakeNitro uploads: `/attachments/<channel>/<attachment>/<sticker>.gif`.
fn gif_sticker_link(url: &str) -> Option<u64> {
    let (_, rest) = id_after(url, "/attachments/")?;
    let (_, rest) = id_after(rest, "/")?;
    let (id, rest) = id_after(rest, "/")?;
    rest.starts_with(".gif").then_some(id)
}

#[derive(Default)]
struct Names {
    emojis: Option<Bounded<u64, String>>,
    stickers: Option<Bounded<u64, String>>,
}

fn learn(names: &mut Option<Bounded<u64, String>>, list: Option<&Val>) {
    let names = names.get_or_insert_with(|| Bounded::new(NAMES));
    for item in list.map(Val::as_list).unwrap_or(&[]) {
        if let (Some(id), Some(name)) = (item.id_at(&["id"]), item.str_at(&["name"])) {
            names.insert(id, name.to_string());
        }
    }
}

fn known(names: &Option<Bounded<u64, String>>, id: u64) -> Option<String> {
    names.as_ref()?.get(&id).cloned()
}

impl Names {
    fn guild(&mut self, g: &Val) {
        learn(&mut self.emojis, g.get("emojis"));
        learn(&mut self.stickers, g.get("stickers"));
    }

    /// What a UI draws for a message with this text and these attachments.
    fn transform(&self, text: &str, attachments: &[Val], rules: Rules) -> Transformed {
        let mut out = Transformed::default();
        let found = links(text);
        let alone = found.len() == 1
            && found[0].0 == (text.len() - text.trim_start().len()..text.trim_end().len());
        for (range, url) in found {
            if !rules.compound && !alone {
                break;
            }
            if rules.emojis
                && let Some((id, ext)) = emoji_link(url)
            {
                out.emojis.push(FakeEmoji {
                    range,
                    id,
                    name: known(&self.emojis, id)
                        .or_else(|| param(url, "name"))
                        .unwrap_or_else(|| "FakeNitroEmoji".into()),
                    animated: ext == "gif" || param(url, "animated").as_deref() == Some("true"),
                });
            } else if rules.stickers
                && let Some((id, gif)) = self.sticker(url)
            {
                out.stickers.push(FakeSticker {
                    range: Some(range),
                    id,
                    name: self.sticker_name(url, id),
                    gif,
                });
            } else {
                continue;
            }
            out.hidden.push(url.to_string());
        }
        if rules.stickers {
            for a in attachments {
                if a.str_at(&["content_type"]) == Some("image/gif")
                    && let Some(url) = a.str_at(&["url"])
                    && let Some(id) = gif_sticker_link(url)
                    && let Some(name) = known(&self.stickers, id)
                {
                    out.stickers.push(FakeSticker {
                        range: None,
                        id,
                        name,
                        gif: true,
                    });
                    out.hidden.push(url.to_string());
                }
            }
        }
        out
    }

    /// The sticker a link stands for, and whether it is a GIF one. A GIF attachment's link is a
    /// sticker only if it is one of your servers' stickers: nothing else tells it from any GIF.
    fn sticker(&self, url: &str) -> Option<(u64, bool)> {
        if let Some(id) = sticker_link(url) {
            return Some((id, false));
        }
        let id = gif_sticker_link(url)?;
        known(&self.stickers, id).map(|_| (id, true))
    }

    fn sticker_name(&self, url: &str, id: u64) -> String {
        known(&self.stickers, id)
            .or_else(|| param(url, "name"))
            .unwrap_or_else(|| "FakeNitroSticker".into())
    }
}

struct State {
    me: Option<u64>,
    premium: Option<i64>,
    names: Names,
    messages: Bounded<u64, Transformed>,
}

impl Default for State {
    fn default() -> Self {
        State {
            me: None,
            premium: None,
            names: Names::default(),
            messages: Bounded::new(MESSAGES),
        }
    }
}

/// What FakeNitro's UI reads.
#[derive(Default)]
pub struct View(Mutex<State>, AtomicBool);

impl View {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Your real Nitro tier (0 none, 1 Classic, 2 Nitro, 3 Basic), not the one the client is
    /// told; `None` before `READY`.
    pub fn real_premium(&self) -> Option<i64> {
        self.lock().premium
    }

    /// Says that rows in this process now draw the emoji and stickers: from then on
    /// [`View::hide_embeds`] hides what would show them twice.
    pub fn show_images(&self) {
        self.1.store(true, Ordering::Relaxed);
    }

    pub fn images_shown(&self) -> bool {
        self.1.load(Ordering::Relaxed)
    }

    /// Takes the embeds and attachments of a message's [`Transformed::hidden`] links out of it,
    /// once [`View::show_images`] was said; whether it changed. Run after observing the message
    /// (an embed update without text uses what its creation was seen to hold).
    pub fn hide_embeds(&self, message: &mut Val) -> bool {
        if !self.images_shown() {
            return false;
        }
        let Some(id) = message.id_at(&["id"]) else {
            return false;
        };
        let hidden = match self.lock().messages.get(&id) {
            Some(found) if !found.hidden.is_empty() => found.hidden.clone(),
            _ => return false,
        };
        let mut changed = false;
        for key in ["embeds", "attachments"] {
            if let Some(list) = message.get_mut(key).and_then(Val::as_list_mut) {
                let before = list.len();
                list.retain(|item| {
                    let url = item.str_at(&["url"]);
                    !url.is_some_and(|url| hidden.iter().any(|h| h == url))
                });
                changed |= list.len() != before;
            }
        }
        changed
    }

    /// What to draw in message `id` instead of its links; `None` for a message without any.
    pub fn message(&self, id: u64) -> Option<Transformed> {
        self.lock().messages.get(&id).cloned()
    }

    /// A message from the gateway or the history. One without text (an embed update) changes
    /// nothing.
    pub fn observe_message(&self, message: &Val, rules: Rules) {
        let (Some(id), Some(text)) = (message.id_at(&["id"]), message.str_at(&["content"])) else {
            return;
        };
        let attachments = message
            .get("attachments")
            .map(Val::as_list)
            .unwrap_or_default();
        let mut state = self.lock();
        let found = state.names.transform(text, attachments, rules);
        if found.is_empty() {
            state.messages.remove(&id);
        } else {
            state.messages.insert(id, found);
        }
    }

    /// One dispatch's data, as the client received it (before `fake_nitro` edits it).
    pub fn observe(&self, name: &str, d: &Val, rules: Rules) {
        if matches!(name, "MESSAGE_CREATE" | "MESSAGE_UPDATE") {
            self.observe_message(d, rules);
            return;
        }
        let mut state = self.lock();
        let tier = |user: &Val| user.get("premium_type").and_then(Val::as_i64);
        match name {
            "READY" => {
                if let Some(user) = d.get("user") {
                    state.me = user.id_at(&["id"]);
                    state.premium = Some(tier(user).unwrap_or(0));
                }
                for g in d.get("guilds").map(Val::as_list).unwrap_or(&[]) {
                    state.names.guild(g);
                }
            }
            "USER_UPDATE" => {
                if d.id_at(&["id"]).is_some()
                    && d.id_at(&["id"]) == state.me
                    && let Some(t) = tier(d)
                {
                    state.premium = Some(t);
                }
            }
            "GUILD_CREATE" | "GUILD_EMOJIS_UPDATE" | "GUILD_STICKERS_UPDATE" => {
                state.names.guild(d)
            }
            _ => {}
        }
    }
}

/// The view the built-in plugin fills, which a UI hook in the same process reads.
pub fn shared_view() -> Arc<View> {
    static SHARED: OnceLock<Arc<View>> = OnceLock::new();
    SHARED.get_or_init(Arc::default).clone()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::j;

    const EMOJI: &str = "https://cdn.discordapp.com/emojis/111111.webp?size=48&name=wave";

    fn view_of(text: &str, rules: Rules) -> Option<Transformed> {
        let view = View::default();
        let message = Val::Map(vec![
            (Val::Str("id".into()), Val::Int(5)),
            (Val::Str("content".into()), Val::Str(text.into())),
        ]);
        view.observe_message(&message, rules);
        view.message(5)
    }

    fn compound() -> Rules {
        Rules {
            compound: true,
            ..Rules::default()
        }
    }

    #[test]
    fn a_message_that_is_one_emoji_link_becomes_that_emoji() {
        for text in [EMOJI.to_string(), format!(" [wave]({EMOJI}) ")] {
            let found = view_of(&text, Rules::default()).unwrap();
            let [emoji] = &found.emojis[..] else {
                panic!("{found:?}");
            };
            assert_eq!(&text[emoji.range.clone()], text.trim());
            assert_eq!(
                (emoji.id, emoji.name.as_str(), emoji.animated),
                (111111, "wave", false)
            );
            assert_eq!(found.hidden, [EMOJI]);
        }
        let gif = "https://cdn.discordapp.com/emojis/2.gif";
        let found = view_of(gif, Rules::default()).unwrap();
        assert!(found.emojis[0].animated);
        assert_eq!(found.emojis[0].name, "FakeNitroEmoji");
    }

    #[test]
    fn a_sentence_is_left_alone_unless_compound_sentences_are_on() {
        let text = format!("привет [wave]({EMOJI}) and {EMOJI}");
        assert_eq!(view_of(&text, Rules::default()), None);
        let found = view_of(&text, compound()).unwrap();
        let taken: Vec<&str> = found
            .emojis
            .iter()
            .map(|e| &text[e.range.clone()])
            .collect();
        assert_eq!(taken, [format!("[wave]({EMOJI})").as_str(), EMOJI]);
    }

    #[test]
    fn other_links_and_switched_off_kinds_are_not_transformed() {
        for text in [
            "https://example.com/a.png",
            "https://cdn.discordapp.com/emojis/x.png",
            "https://cdn.discordapp.com/emojis/5.svg",
            "http-ish text",
            // A GIF attachment that is no sticker of yours.
            "https://media.discordapp.net/attachments/1/2/3.gif",
        ] {
            assert_eq!(view_of(text, compound()), None, "{text}");
        }
        let off = Rules {
            emojis: false,
            ..Rules::default()
        };
        assert_eq!(view_of(EMOJI, off), None);
        let off = Rules {
            stickers: false,
            ..Rules::default()
        };
        assert_eq!(
            view_of("https://media.discordapp.net/stickers/7.png", off),
            None
        );
    }

    #[test]
    fn sticker_links_and_your_stickers_gifs_become_stickers() {
        let view = View::default();
        view.observe(
            "READY",
            &j(r#"{"user":{"id":"1"},"guilds":[{"id":"2",
                "emojis":[{"id":"111111","name":"realname"}],
                "stickers":[{"id":"3","name":"dance"}]}]}"#),
            Rules::default(),
        );
        view.observe(
            "MESSAGE_CREATE",
            &j(r#"{"id":"5","content":"https://media.discordapp.net/stickers/7.png?size=160&name=cat",
                "attachments":[{"content_type":"image/gif","url":"https://cdn.discordapp.com/attachments/1/2/3.gif"},
                               {"content_type":"image/gif","url":"https://cdn.discordapp.com/attachments/1/2/4.gif"}]}"#),
            Rules::default(),
        );
        let found = view.message(5).unwrap();
        assert_eq!(
            found
                .stickers
                .iter()
                .map(|s| (s.id, s.name.as_str(), s.gif, s.range.is_some()))
                .collect::<Vec<_>>(),
            [(7, "cat", false, true), (3, "dance", true, false)]
        );
        assert_eq!(found.hidden.len(), 2);
        // The server's own name for an emoji wins over the link's.
        view.observe_message(
            &j(&format!(r#"{{"id":"6","content":"{EMOJI}"}}"#)),
            Rules::default(),
        );
        assert_eq!(view.message(6).unwrap().emojis[0].name, "realname");
        // An edit that takes the link out forgets the message; an embed update does not.
        view.observe(
            "MESSAGE_UPDATE",
            &j(r#"{"id":"6","embeds":[]}"#),
            Rules::default(),
        );
        assert!(view.message(6).is_some());
        view.observe(
            "MESSAGE_UPDATE",
            &j(r#"{"id":"6","content":"no"}"#),
            Rules::default(),
        );
        assert_eq!(view.message(6), None);
    }

    #[test]
    fn the_real_tier_is_yours_only() {
        let view = View::default();
        assert_eq!(view.real_premium(), None);
        view.observe("READY", &j(r#"{"user":{"id":"1"}}"#), Rules::default());
        assert_eq!(view.real_premium(), Some(0));
        view.observe(
            "USER_UPDATE",
            &j(r#"{"id":"2","premium_type":2}"#),
            Rules::default(),
        );
        assert_eq!(view.real_premium(), Some(0));
        view.observe(
            "USER_UPDATE",
            &j(r#"{"id":"1","premium_type":2}"#),
            Rules::default(),
        );
        assert_eq!(view.real_premium(), Some(2));
    }
}
