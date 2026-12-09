//! What a message row shows for MessageLogger and Translate (task 2.4.9): the part that does not
//! depend on GPUI. [`plan`] turns what the plugins keep about one message into a [`RowPlan`]: how
//! the client's own element is wrapped (red text, a wash) or hidden, the [`Node`]s that go under
//! it, and a button pinned over it that shows while the row is hovered. `hooks::row_ui` draws it.
//!
//! What it shows follows Vencord's MessageLogger and Translate (GPL-3.0-or-later, by Vendicated
//! and contributors): `deleteStyle` (red text, or a red overlay), `inlineEdits` (earlier versions
//! always shown, with their times; otherwise behind a "History" button), `collapseDeleted` (a
//! deleted message folded into one line until shown), attachments an edit removed, the
//! translation under the message with "Dismiss", and a "Translate" button on hover. Motion: what
//! appears fades in and slides up into place, a pill pops in, the overlay's tint eases in, and
//! "Translating…" pulses until the answer is drawn.
//!
//! AntiRickroll (task P.8): a message with a rickroll link gets the script's red line under it
//! ("⚠️ This link is a known rickroll."), and, where clicks reach PhoeCord, a "Details" link
//! that opens the plugin's Rickroll Check window.
//!
//! FakeNitro (task 2.4.11): a message whose links stand for emoji or stickers
//! ([`phoecord_plugins::fake_nitro_view`]) gets a line under it naming them, with Vencord's notice
//! ("renders like a real emoji only for you") at its end, shown while the row is hovered. Vencord puts that
//! notice in the emoji's popout. Over the line, the emoji and stickers themselves (2.4.10, with
//! the client's image element of 2.4.12; not drawn where it is not located).

use super::actions::Actions;
use super::kit::{Axis, Hover, Node, Press, Size, Surface, Tone};
use super::labels::{FAKE_EMOJI_NOTICE, FAKE_STICKER_NOTICE};
use super::motion::{Ease, Key, Motions, POP, TINT, mix};
use super::translation;
use phoecord_i18n::{Args, Localizer};
use phoecord_plugins::anti_rickroll::Rickroll;
use phoecord_plugins::fake_nitro_view::Transformed;
use phoecord_plugins::message_logger::Mark;
use phoecord_plugins::translate::MessageTranslation;
use std::collections::HashSet;
use std::time::{Duration, Instant};

/// The hover group of a row PhoeCord composed.
pub const ROW_GROUP: &str = "phoecord-row";

/// The keys of the row's strings, so a test can check both languages have them.
pub const KEYS: &[&str] = &[
    "phoenix-message-deleted",
    "phoenix-message-edited",
    "phoenix-row-history",
    "phoenix-row-hide-history",
    "phoenix-row-unlogged",
    "phoenix-row-removed",
    "phoenix-row-hidden",
    "phoenix-row-show",
    "phoenix-row-hide",
    "phoenix-row-sent",
    "phoenix-translate-dismiss",
    "phoenix-translate-button",
    "phoenix-row-rickroll-known",
    "phoenix-row-rickroll-custom",
    "phoenix-row-rickroll-details",
];

/// Vencord's `deleteStyle`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum DeleteStyle {
    /// The message's text in red.
    #[default]
    Text,
    /// A red tint over the whole message.
    Overlay,
}

impl DeleteStyle {
    pub fn parse(value: &str) -> DeleteStyle {
        match value {
            "overlay" => DeleteStyle::Overlay,
            _ => DeleteStyle::Text,
        }
    }
}

/// The row's settings, read from `[plugins.message_logger]` and `[plugins.translate]`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RowSettings {
    pub delete_style: DeleteStyle,
    pub inline_edits: bool,
    pub collapse_deleted: bool,
    /// The "Translate" button on hover (Translate is on).
    pub translate_button: bool,
}

impl Default for RowSettings {
    fn default() -> Self {
        RowSettings {
            delete_style: DeleteStyle::Text,
            inline_edits: true,
            collapse_deleted: false,
            translate_button: true,
        }
    }
}

/// What a click on the row does.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum RowAction {
    Dismiss(u64),
    Translate {
        message: u64,
        channel: u64,
    },
    /// Open or close a message's history.
    History(u64),
    /// Show or fold a collapsed deleted message.
    Reveal(u64),
    /// Open AntiRickroll's window for a message.
    Rickroll {
        message: u64,
        channel: u64,
    },
}

/// What the user opened, by message.
#[derive(Default)]
pub struct RowState {
    open_history: HashSet<u64>,
    revealed: HashSet<u64>,
}

impl RowState {
    pub fn toggle_history(&mut self, id: u64) {
        if !self.open_history.remove(&id) {
            self.open_history.insert(id);
        }
    }

    pub fn open_history_contains(&self, id: u64) -> bool {
        self.open_history.contains(&id)
    }

    pub fn toggle_revealed(&mut self, id: u64) {
        if !self.revealed.remove(&id) {
            self.revealed.insert(id);
        }
    }
}

/// What is known about one row's message.
#[derive(Clone, Copy, Debug)]
pub struct Row<'a> {
    pub id: u64,
    pub mark: Option<&'a Mark>,
    pub translation: Option<&'a MessageTranslation>,
    /// Its channel, for the "Translate" button; `None` hides it.
    pub channel: Option<u64>,
    /// Its links FakeNitro draws as emoji or stickers.
    pub fake: Option<&'a Transformed>,
    /// Its rickroll link, as AntiRickroll found it.
    pub rickroll: Option<&'a Rickroll>,
}

/// What a plan is made with, for one draw.
pub struct Ctx<'a> {
    pub motions: &'a mut Motions,
    pub actions: &'a mut Actions<RowAction>,
    pub now: Instant,
    pub tr: &'a Localizer,
    /// An ISO time as a short local one.
    pub time: &'a dyn Fn(&str) -> Option<String>,
    /// Clicks reach PhoeCord: else no button is drawn.
    pub clickable: bool,
}

/// How the client's element is wrapped.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Around {
    /// The text colour of everything in it.
    pub text: Option<Tone>,
    /// A tint behind it, and how opaque.
    pub wash: Option<(Tone, f32)>,
}

/// What to do with one row.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct RowPlan {
    pub around: Option<Around>,
    /// Leave the client's element out.
    pub hide: bool,
    pub below: Vec<Node>,
    /// Shown over the row's top right while it is hovered.
    pub pinned: Option<Node>,
    /// Something below is shown only while the row is hovered: the row is the hover group.
    pub reveals: bool,
}

impl RowPlan {
    pub fn is_empty(&self) -> bool {
        self.around.is_none() && !self.hide && self.below.is_empty() && self.pinned.is_none()
    }
}

/// The most names listed on FakeNitro's line; the rest are counted.
const FAKE_NAMES: usize = 6;
/// The most emoji and stickers FakeNitro draws in a row (2.4.10), and their sizes.
const FAKE_EMOJI_IMAGES: usize = 16;
const FAKE_STICKER_IMAGES: usize = 3;
const FAKE_EMOJI_PX: f32 = 32.0;
const FAKE_STICKER_PX: f32 = 160.0;

/// How long one pulse of "Translating…" takes.
const PULSE: Duration = Duration::from_millis(1200);
/// The longest text of an earlier version shown on a line.
const VERSION_CHARS: usize = 400;

impl Ctx<'_> {
    fn t(&self, key: &str) -> String {
        self.tr.t(key)
    }

    fn t1(&self, key: &str, name: &str, value: &str) -> String {
        let mut args = Args::new();
        args.set(name.to_string(), value.to_string());
        self.tr.t_args(key, &args)
    }

    fn press(&mut self, kind: &str, id: u64, action: RowAction) -> Press {
        Press {
            id: format!("pc-row-{kind}-{id}"),
            key: self.actions.key(&action),
        }
    }

    /// The entrance of `key` as a node's motion.
    fn enter(&mut self, node: Node, key: Key) -> Node {
        let entrance = self.motions.entrance(key, self.now);
        node.motion(entrance)
    }

    /// A pop-in: fades in and slides a little more, past its place and back.
    fn pop(&mut self, node: Node, key: Key) -> Node {
        let p = self.motions.progress(key, POP, self.now);
        node.motion(super::motion::Entrance {
            opacity: p.clamp(0.0, 1.0),
            offset: 4.0 * (1.0 - p),
        })
    }
}

/// The plan for `row`; empty when neither plugin has something to show.
pub fn plan(row: &Row<'_>, s: &RowSettings, state: &RowState, ctx: &mut Ctx<'_>) -> RowPlan {
    let mut out = RowPlan::default();
    if let Some(mark) = row.mark {
        logged(row.id, mark, s, state, ctx, &mut out);
    }
    if let Some(fake) = row.fake.filter(|f| !f.is_empty())
        && !out.hide
    {
        out.below.push(fake_nitro(row.id, fake, ctx));
        out.reveals = true;
    }
    if let Some(hit) = row.rickroll
        && !out.hide
    {
        out.below.push(rickroll(row.id, hit, ctx));
    }
    match row.translation {
        Some(shown) => out.below.push(translated(row.id, shown, ctx)),
        None => {
            if let (true, true, Some(channel)) = (s.translate_button, ctx.clickable, row.channel) {
                let press = ctx.press(
                    "translate",
                    row.id,
                    RowAction::Translate {
                        message: row.id,
                        channel,
                    },
                );
                let button = Node::button(ctx.t("phoenix-translate-button"), Tone::Accent, press)
                    .hover(Hover::Reveal {
                        group: ROW_GROUP,
                        until: 0.0,
                    });
                out.pinned = Some(button);
            }
        }
    }
    out
}

/// AntiRickroll's line: the script's warning in red, and a "Details" link to its window when
/// clicks reach PhoeCord.
fn rickroll(id: u64, hit: &Rickroll, ctx: &mut Ctx<'_>) -> Node {
    let key = if hit.custom {
        "phoenix-row-rickroll-custom"
    } else {
        "phoenix-row-rickroll-known"
    };
    let warning = Node::text(ctx.t(key), Tone::Danger, Size::Small);
    if !ctx.clickable {
        return warning;
    }
    let press = ctx.press(
        "rickroll",
        id,
        RowAction::Rickroll {
            message: id,
            channel: hit.channel,
        },
    );
    let details = Node::link(ctx.t("phoenix-row-rickroll-details"), Tone::Accent, press);
    Node::row(6.0, vec![warning, details]).wrap_children()
}

/// FakeNitro's pictures (2.4.10): the emoji, then the stickers, over its line. Where the client's
/// image element is not located they are not drawn and the line stays alone.
fn fake_images(fake: &Transformed) -> Vec<Node> {
    let emojis = fake
        .emojis
        .iter()
        .take(FAKE_EMOJI_IMAGES)
        .map(|e| Node::image(e.image_url(64), FAKE_EMOJI_PX, FAKE_EMOJI_PX));
    let stickers = fake
        .stickers
        .iter()
        .take(FAKE_STICKER_IMAGES)
        .map(|s| Node::image(s.image_url(160), FAKE_STICKER_PX, FAKE_STICKER_PX));
    emojis.chain(stickers).collect()
}

/// FakeNitro's pictures over its line: a pill, the names, and the notice while the row is hovered.
fn fake_nitro(id: u64, fake: &Transformed, ctx: &mut Ctx<'_>) -> Node {
    let line = fake_line(id, fake, ctx);
    let images = fake_images(fake);
    if images.is_empty() {
        return line;
    }
    Node::column(4.0, vec![Node::row(4.0, images).wrap_children(), line])
}

fn fake_line(id: u64, fake: &Transformed, ctx: &mut Ctx<'_>) -> Node {
    let names: Vec<String> = fake
        .emojis
        .iter()
        .map(|e| format!(":{}:", e.name))
        .chain(fake.stickers.iter().map(|s| s.name.clone()))
        .collect();
    let mut listed = names
        .iter()
        .take(FAKE_NAMES)
        .cloned()
        .collect::<Vec<_>>()
        .join(" ");
    if names.len() > FAKE_NAMES {
        listed.push_str(&format!(" +{}", names.len() - FAKE_NAMES));
    }
    let notice = if fake.emojis.is_empty() {
        FAKE_STICKER_NOTICE
    } else {
        FAKE_EMOJI_NOTICE
    };
    let pill = ctx.pop(
        Node::pill("✨ FakeNitro", Tone::Accent),
        Key::new("fn-pill", id, 0),
    );
    // On the same line: a hidden box keeps its room, and a line of its own would stay blank.
    let notice = Node::text(ctx.t(notice), Tone::Muted, Size::Caption).hover(Hover::Reveal {
        group: ROW_GROUP,
        until: 0.0,
    });
    Node::row(
        6.0,
        vec![pill, Node::text(listed, Tone::Muted, Size::Small), notice],
    )
    .wrap_children()
}

fn logged(
    id: u64,
    mark: &Mark,
    s: &RowSettings,
    state: &RowState,
    ctx: &mut Ctx<'_>,
    out: &mut RowPlan,
) {
    if mark.deleted {
        let collapsed = s.collapse_deleted && !state.revealed.contains(&id);
        let pill = Node::pill(
            format!("🗑 {}", ctx.t("phoenix-message-deleted")),
            Tone::Danger,
        );
        let pill = ctx.pop(pill, Key::new("ml-deleted", id, 0));
        let mut line = vec![pill];
        if collapsed {
            out.hide = true;
            line.push(Node::text(
                ctx.t("phoenix-row-hidden"),
                Tone::Muted,
                Size::Small,
            ));
        } else {
            let tint = ctx
                .motions
                .progress(Key::new("ml-tint", id, 0), TINT, ctx.now);
            out.around = Some(match s.delete_style {
                DeleteStyle::Text => Around {
                    text: Some(Tone::Danger),
                    wash: None,
                },
                DeleteStyle::Overlay => Around {
                    text: None,
                    wash: Some((Tone::Danger, mix(0.0, 0.12, tint))),
                },
            });
            if let Some(at) = mark.posted_at.as_deref().and_then(|t| (ctx.time)(t)) {
                line.push(Node::text(
                    ctx.t1("phoenix-row-sent", "time", &at),
                    Tone::Muted,
                    Size::Caption,
                ));
            }
        }
        if s.collapse_deleted && ctx.clickable {
            let label = if collapsed {
                "phoenix-row-show"
            } else {
                "phoenix-row-hide"
            };
            let press = ctx.press("reveal", id, RowAction::Reveal(id));
            line.push(Node::link(ctx.t(label), Tone::Accent, press));
        }
        out.below.push(Node::row(6.0, line));
        if collapsed {
            return;
        }
    }
    if !mark.history.is_empty() {
        let open = s.inline_edits || state.open_history.contains(&id);
        if open {
            let history = history_quote(id, mark, ctx);
            let key = Key::new("ml-history", id, mark.history.len() as u64);
            let mut parts = vec![ctx.enter(history, key)];
            if !s.inline_edits && ctx.clickable {
                let press = ctx.press("history", id, RowAction::History(id));
                parts.push(Node::link(
                    ctx.t("phoenix-row-hide-history"),
                    Tone::Muted,
                    press,
                ));
            }
            out.below.push(Node::column(4.0, parts));
        } else {
            let pill = Node::pill(ctx.t("phoenix-message-edited"), Tone::Muted);
            let mut line = vec![ctx.pop(pill, Key::new("ml-edited", id, 0))];
            if ctx.clickable {
                let count = mark.history.len().to_string();
                let label = ctx.t1("phoenix-row-history", "count", &count);
                let press = ctx.press("history", id, RowAction::History(id));
                line.push(Node::link(label, Tone::Accent, press));
            }
            out.below.push(Node::row(6.0, line));
        }
    }
    for (i, gone) in mark.removed_attachments.iter().enumerate() {
        let line = Node::row(
            6.0,
            vec![
                Node::text(format!("📎 {}", gone.filename), Tone::Muted, Size::Small),
                Node::pill(ctx.t("phoenix-row-removed"), Tone::Muted),
            ],
        )
        .dim(0.7);
        let key = Key::new("ml-removed", id, i as u64);
        let line = ctx.enter(line, key);
        out.below.push(line);
    }
}

/// The earlier versions, oldest first, each with its time, in a muted quote.
fn history_quote(id: u64, mark: &Mark, ctx: &mut Ctx<'_>) -> Node {
    let mut lines = Vec::new();
    if mark.has_unlogged_versions() {
        lines.push(Node::text(
            ctx.t("phoenix-row-unlogged"),
            Tone::Muted,
            Size::Caption,
        ));
    }
    for version in &mark.history {
        let mut text: String = version.content.chars().take(VERSION_CHARS).collect();
        if version.content.chars().count() > VERSION_CHARS {
            text.push('…');
        }
        let mut line = Vec::new();
        if let Some(at) = version.at.as_deref().and_then(|t| (ctx.time)(t)) {
            line.push(Node::text(at, Tone::Muted, Size::Caption));
        }
        for part in translation::wrapped(&text) {
            line.push(Node::text(part, Tone::Muted, Size::Small));
        }
        lines.push(Node::row(8.0, line));
    }
    let _ = id;
    Node::column(2.0, lines).surface(Surface::Quote(Tone::Muted))
}

/// What goes under a message Translate keeps something for.
fn translated(id: u64, shown: &MessageTranslation, ctx: &mut Ctx<'_>) -> Node {
    let dismiss = |ctx: &mut Ctx<'_>| {
        ctx.clickable.then(|| {
            let press = ctx.press("dismiss", id, RowAction::Dismiss(id));
            Node::link(ctx.t("phoenix-translate-dismiss"), Tone::Muted, press)
        })
    };
    match shown {
        MessageTranslation::Translating => {
            let key = Key::new("tr-pulse", id, 0);
            let t = ctx.motions.elapsed(key, ctx.now);
            ctx.motions.hold(ctx.now + Duration::from_millis(50));
            let phase = (t.as_secs_f32() / PULSE.as_secs_f32()).fract();
            let glow = Ease::InOutSine.at(1.0 - (2.0 * phase - 1.0).abs());
            let dot = Node::dot(Tone::Accent, 6.0).dim(mix(0.35, 1.0, glow));
            let line = Node::row(
                6.0,
                vec![
                    dot,
                    Node::text(
                        ctx.t("phoenix-translate-translating"),
                        Tone::Muted,
                        Size::Small,
                    ),
                ],
            );
            let quote =
                Node::stack(Axis::Column, 2.0, vec![line]).surface(Surface::Quote(Tone::Accent));
            ctx.enter(quote, Key::new("tr", id, 0))
        }
        MessageTranslation::Translated {
            text,
            source_language,
        } => {
            let mut lines: Vec<Node> = translation::wrapped(text)
                .into_iter()
                .map(|line| Node::text(line, Tone::Text, Size::Body))
                .collect();
            let mut foot = vec![Node::text(
                ctx.t1("phoenix-translate-from", "language", source_language),
                Tone::Muted,
                Size::Caption,
            )];
            foot.extend(dismiss(ctx));
            lines.push(Node::row(8.0, foot));
            let quote = Node::column(4.0, lines).surface(Surface::Quote(Tone::Accent));
            ctx.enter(quote, Key::new("tr", id, 1))
        }
        MessageTranslation::Sent {
            source_language, ..
        } => {
            let mut foot = vec![Node::text(
                ctx.t1("phoenix-translate-from", "language", source_language),
                Tone::Muted,
                Size::Caption,
            )];
            foot.extend(dismiss(ctx));
            ctx.enter(Node::row(8.0, foot), Key::new("tr", id, 2))
        }
        MessageTranslation::Failed { error } => {
            let mut lines: Vec<Node> =
                translation::wrapped(&ctx.t1("phoenix-translate-failed", "error", error))
                    .into_iter()
                    .map(|line| Node::text(line, Tone::Danger, Size::Small))
                    .collect();
            lines.extend(dismiss(ctx));
            let quote = Node::column(4.0, lines).surface(Surface::Quote(Tone::Danger));
            ctx.enter(quote, Key::new("tr", id, 3))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use phoecord_plugins::message_logger::{Attachment, Version};

    const ID: u64 = 1_576_002_719_922_262_037;

    struct Fixture {
        motions: Motions,
        actions: Actions<RowAction>,
        tr: Localizer,
        clickable: bool,
    }

    impl Fixture {
        fn new(frames: bool) -> Fixture {
            Fixture {
                motions: Motions::new(frames),
                actions: Actions::default(),
                tr: Localizer::new("en"),
                clickable: true,
            }
        }

        fn plan(&mut self, row: &Row<'_>, s: &RowSettings, state: &RowState) -> RowPlan {
            self.plan_at(row, s, state, Instant::now())
        }

        fn plan_at(
            &mut self,
            row: &Row<'_>,
            s: &RowSettings,
            state: &RowState,
            now: Instant,
        ) -> RowPlan {
            let time = |iso: &str| iso.get(11..16).map(str::to_string);
            let mut ctx = Ctx {
                motions: &mut self.motions,
                actions: &mut self.actions,
                now,
                tr: &self.tr,
                time: &time,
                clickable: self.clickable,
            };
            plan(row, s, state, &mut ctx)
        }
    }

    fn row<'a>(mark: Option<&'a Mark>, tr: Option<&'a MessageTranslation>) -> Row<'a> {
        Row {
            id: ID,
            mark,
            translation: tr,
            channel: None,
            fake: None,
            rickroll: None,
        }
    }

    fn fake(emojis: &[&str], stickers: &[&str]) -> Transformed {
        use phoecord_plugins::fake_nitro_view::{FakeEmoji, FakeSticker};
        Transformed {
            emojis: emojis
                .iter()
                .enumerate()
                .map(|(i, name)| FakeEmoji {
                    range: 0..1,
                    id: i as u64 + 1,
                    name: name.to_string(),
                    animated: false,
                })
                .collect(),
            stickers: stickers
                .iter()
                .enumerate()
                .map(|(i, name)| FakeSticker {
                    range: None,
                    id: i as u64 + 100,
                    name: name.to_string(),
                    gif: false,
                })
                .collect(),
            hidden: Vec::new(),
        }
    }

    #[test]
    fn fake_nitro_names_its_emoji_and_reveals_the_notice_on_hover() {
        let mut f = Fixture::new(true);
        let fake = fake(&["wave", "cat"], &[]);
        let r = Row {
            fake: Some(&fake),
            rickroll: None,
            ..row(None, None)
        };
        let out = f.plan(&r, &RowSettings::default(), &RowState::default());
        assert!(out.reveals);
        let texts = out.below[0].texts();
        assert!(texts.contains(&"✨ FakeNitro"), "{texts:?}");
        assert!(texts.contains(&":wave: :cat:"), "{texts:?}");
        assert!(
            texts.iter().any(|t| t.contains("FakeNitro emoji")),
            "{texts:?}"
        );
        // The pictures (2.4.10) over the line.
        let column = out.below[0].boxed().expect("pictures and a line");
        let pictures = column.children[0].boxed().unwrap();
        let urls: Vec<&str> = pictures
            .children
            .iter()
            .filter_map(|n| match n {
                Node::Image { url, width, .. } if *width == FAKE_EMOJI_PX => Some(url.as_str()),
                _ => None,
            })
            .collect();
        assert_eq!(urls.len(), 2);
        assert!(
            urls[0].starts_with("https://cdn.discordapp.com/emojis/"),
            "{urls:?}"
        );
        let line = column.children[1].boxed().expect("one line");
        let notice = line.children.last().and_then(Node::boxed).unwrap();
        assert!(matches!(
            notice.hover,
            Hover::Reveal {
                group: ROW_GROUP,
                ..
            }
        ));
    }

    #[test]
    fn fake_nitro_stickers_get_their_notice_and_long_lists_are_counted() {
        let mut f = Fixture::new(false);
        let stickers = fake(&[], &["Wumpus"]);
        let r = Row {
            fake: Some(&stickers),
            rickroll: None,
            ..row(None, None)
        };
        let out = f.plan(&r, &RowSettings::default(), &RowState::default());
        assert!(
            out.below[0]
                .texts()
                .iter()
                .any(|t| t.contains("FakeNitro sticker"))
        );
        let many = fake(&["a", "b", "c", "d", "e", "f", "g", "h"], &[]);
        let r = Row {
            fake: Some(&many),
            rickroll: None,
            ..row(None, None)
        };
        let out = f.plan(&r, &RowSettings::default(), &RowState::default());
        assert!(out.below[0].texts().contains(&":a: :b: :c: :d: :e: :f: +2"));
        // Nothing to name, nothing drawn.
        let none = fake(&[], &[]);
        let r = Row {
            fake: Some(&none),
            rickroll: None,
            ..row(None, None)
        };
        assert!(
            f.plan(&r, &RowSettings::default(), &RowState::default())
                .is_empty()
        );
    }

    #[test]
    fn a_folded_deleted_message_shows_no_fake_nitro_line() {
        let mut f = Fixture::new(false);
        let mark = deleted();
        let fake = fake(&["wave"], &[]);
        let r = Row {
            fake: Some(&fake),
            rickroll: None,
            ..row(Some(&mark), None)
        };
        let s = RowSettings {
            collapse_deleted: true,
            ..RowSettings::default()
        };
        let out = f.plan(&r, &s, &RowState::default());
        assert!(out.hide && !out.reveals);
        assert!(
            out.below
                .iter()
                .all(|n| !n.texts().contains(&"✨ FakeNitro"))
        );
    }

    fn deleted() -> Mark {
        Mark {
            deleted: true,
            channel_id: 9,
            posted_at: Some("2026-12-02T10:31:00+00:00".into()),
            ..Mark::default()
        }
    }

    fn edited() -> Mark {
        Mark {
            channel_id: 9,
            posted_at: Some("2026-12-02T10:00:00+00:00".into()),
            history: vec![Version {
                content: "helo".into(),
                at: Some("2026-12-02T10:00:00+00:00".into()),
            }],
            current: Version {
                content: "hello".into(),
                at: Some("2026-12-02T10:01:00+00:00".into()),
            },
            ..Mark::default()
        }
    }

    fn texts(plan: &RowPlan) -> Vec<String> {
        plan.below
            .iter()
            .flat_map(|n| n.texts())
            .map(str::to_string)
            .collect()
    }

    #[test]
    fn nothing_known_is_an_empty_plan() {
        let mut f = Fixture::new(true);
        let plan = f.plan(
            &row(None, None),
            &RowSettings::default(),
            &RowState::default(),
        );
        assert!(plan.is_empty());
    }

    #[test]
    fn a_deleted_message_is_red_with_a_pill_and_its_time() {
        let mut f = Fixture::new(false);
        let mark = deleted();
        let plan = f.plan(
            &row(Some(&mark), None),
            &RowSettings::default(),
            &RowState::default(),
        );
        assert_eq!(
            plan.around,
            Some(Around {
                text: Some(Tone::Danger),
                wash: None
            })
        );
        assert!(!plan.hide);
        assert_eq!(texts(&plan), ["🗑 Deleted", "sent 10:31"]);
    }

    #[test]
    fn the_overlay_style_eases_a_red_wash_in() {
        let mut f = Fixture::new(true);
        let mark = deleted();
        let s = RowSettings {
            delete_style: DeleteStyle::Overlay,
            ..RowSettings::default()
        };
        let t0 = Instant::now();
        let first = f.plan_at(&row(Some(&mark), None), &s, &RowState::default(), t0);
        let wash = |p: &RowPlan| p.around.unwrap().wash.unwrap().1;
        assert_eq!(wash(&first), 0.0);
        assert!(f.motions.moving(t0));
        let later = f.plan_at(
            &row(Some(&mark), None),
            &s,
            &RowState::default(),
            t0 + Duration::from_secs(1),
        );
        assert!((wash(&later) - 0.12).abs() < 1e-6);
        assert_eq!(later.around.unwrap().text, None);
    }

    #[test]
    fn a_collapsed_deleted_message_is_one_line_until_shown() {
        let mut f = Fixture::new(false);
        let mark = deleted();
        let s = RowSettings {
            collapse_deleted: true,
            ..RowSettings::default()
        };
        let mut state = RowState::default();
        let plan = f.plan(&row(Some(&mark), None), &s, &state);
        assert!(plan.hide && plan.around.is_none());
        assert_eq!(texts(&plan), ["🗑 Deleted", "Deleted message", "Show"]);
        let key = plan.below[0].presses()[0].key;
        assert_eq!(f.actions.get(key), Some(&RowAction::Reveal(ID)));
        state.toggle_revealed(ID);
        let plan = f.plan(&row(Some(&mark), None), &s, &state);
        assert!(!plan.hide && plan.around.is_some());
        assert_eq!(texts(&plan).last().map(String::as_str), Some("Hide"));
    }

    #[test]
    fn inline_edits_show_each_earlier_version_with_its_time() {
        let mut f = Fixture::new(false);
        let mark = edited();
        let plan = f.plan(
            &row(Some(&mark), None),
            &RowSettings::default(),
            &RowState::default(),
        );
        assert_eq!(plan.around, None);
        assert_eq!(texts(&plan), ["10:00", "helo"]);
        let quote = plan.below[0].boxed().unwrap().children[0].boxed().unwrap();
        assert_eq!(quote.surface, Surface::Quote(Tone::Muted));
    }

    #[test]
    fn without_inline_edits_the_history_opens_with_a_button() {
        let mut f = Fixture::new(false);
        let mark = edited();
        let s = RowSettings {
            inline_edits: false,
            ..RowSettings::default()
        };
        let mut state = RowState::default();
        let plan = f.plan(&row(Some(&mark), None), &s, &state);
        assert_eq!(texts(&plan), ["Edited", "History (1)"]);
        state.toggle_history(ID);
        let plan = f.plan(&row(Some(&mark), None), &s, &state);
        assert_eq!(texts(&plan), ["10:00", "helo", "Hide history"]);
    }

    #[test]
    fn an_edit_older_than_the_log_is_said() {
        let mut f = Fixture::new(false);
        let mut mark = edited();
        mark.history[0].at = Some("2026-12-02T10:00:30+00:00".into());
        let plan = f.plan(
            &row(Some(&mark), None),
            &RowSettings::default(),
            &RowState::default(),
        );
        assert_eq!(texts(&plan)[0], "Earlier versions were not logged");
    }

    #[test]
    fn removed_attachments_are_listed_dimmed() {
        let mut f = Fixture::new(false);
        let mark = Mark {
            removed_attachments: vec![Attachment {
                id: 1,
                filename: "cat.png".into(),
                url: "https://cdn.discordapp.com/x".into(),
                content_type: None,
            }],
            ..edited()
        };
        let plan = f.plan(
            &row(Some(&mark), None),
            &RowSettings::default(),
            &RowState::default(),
        );
        let last = plan.below.last().unwrap();
        assert_eq!(last.texts(), ["📎 cat.png", "Removed"]);
        assert_eq!(last.boxed().unwrap().dim, 0.7);
    }

    #[test]
    fn a_translation_enters_under_the_message_with_dismiss() {
        let mut f = Fixture::new(true);
        let shown = MessageTranslation::Translated {
            text: "Hello".into(),
            source_language: "French".into(),
        };
        let t0 = Instant::now();
        let plan = f.plan_at(
            &row(None, Some(&shown)),
            &RowSettings::default(),
            &RowState::default(),
            t0,
        );
        assert_eq!(texts(&plan), ["Hello", "Translated from French", "Dismiss"]);
        let quote = plan.below[0].boxed().unwrap();
        assert_eq!(quote.surface, Surface::Quote(Tone::Accent));
        assert_eq!(quote.motion.opacity, 0.0, "it starts entering");
        let key = plan.below[0].presses()[0].key;
        assert_eq!(f.actions.get(key), Some(&RowAction::Dismiss(ID)));
        assert!(
            plan.pinned.is_none(),
            "no translate button over a translation"
        );
    }

    #[test]
    fn translating_pulses_and_keeps_frames_coming() {
        let mut f = Fixture::new(true);
        let t0 = Instant::now();
        let shown = MessageTranslation::Translating;
        let r = row(None, Some(&shown));
        let s = RowSettings::default();
        let dim_at = |f: &mut Fixture, at| {
            let plan = f.plan_at(&r, &s, &RowState::default(), at);
            let quote = plan.below[0].boxed().unwrap();
            let line = quote.children[0].boxed().unwrap();
            line.children[0].boxed().unwrap().dim
        };
        let a = dim_at(&mut f, t0);
        let b = dim_at(&mut f, t0 + PULSE / 2);
        assert!(a < 0.4 && b > 0.95, "{a} {b}");
        assert!(f.motions.moving(t0 + PULSE / 2));
    }

    #[test]
    fn a_failed_translation_is_red() {
        let mut f = Fixture::new(false);
        let shown = MessageTranslation::Failed {
            error: "offline".into(),
        };
        let plan = f.plan(
            &row(None, Some(&shown)),
            &RowSettings::default(),
            &RowState::default(),
        );
        assert_eq!(texts(&plan), ["Could not translate: offline", "Dismiss"]);
        let quote = plan.below[0].boxed().unwrap();
        assert_eq!(quote.surface, Surface::Quote(Tone::Danger));
    }

    #[test]
    fn the_translate_button_shows_on_hover_when_the_channel_is_known() {
        let mut f = Fixture::new(false);
        let mut r = row(None, None);
        let s = RowSettings::default();
        assert!(f.plan(&r, &s, &RowState::default()).pinned.is_none());
        r.channel = Some(9);
        let plan = f.plan(&r, &s, &RowState::default());
        let button = plan.pinned.unwrap();
        assert_eq!(button.texts(), ["Translate"]);
        assert_eq!(
            button.boxed().unwrap().hover,
            Hover::Reveal {
                group: ROW_GROUP,
                until: 0.0
            }
        );
        let key = button.presses()[0].key;
        assert_eq!(
            f.actions.get(key),
            Some(&RowAction::Translate {
                message: ID,
                channel: 9
            })
        );
        f.clickable = false;
        assert!(f.plan(&r, &s, &RowState::default()).pinned.is_none());
    }

    #[test]
    fn both_languages_have_every_key() {
        for lang in ["en", "ru"] {
            let tr = Localizer::new(lang);
            for key in KEYS {
                assert!(tr.try_t(key).is_some(), "{lang}: {key}");
            }
        }
    }

    /// P.8: the script's red line under a rickroll, by kind, with "Details" only where clicks
    /// reach PhoeCord.
    #[test]
    fn a_rickroll_gets_the_warning_and_a_details_link() {
        let known = Rickroll {
            channel: 9,
            url: "https://youtu.be/dQw4w9WgXcQ".into(),
            custom: false,
        };
        let mut f = Fixture::new(true);
        let r = Row {
            rickroll: Some(&known),
            ..row(None, None)
        };
        let out = f.plan(&r, &RowSettings::default(), &RowState::default());
        let texts = out.below[0].texts();
        assert_eq!(
            texts,
            ["⚠️ This link is a known rickroll.", "Details"],
            "{texts:?}"
        );
        let press = out.below[0].presses()[0].clone();
        assert_eq!(
            f.actions.get(press.key),
            Some(&RowAction::Rickroll {
                message: ID,
                channel: 9
            })
        );

        let custom = Rickroll {
            custom: true,
            ..known
        };
        let mut f = Fixture::new(true);
        f.clickable = false;
        let r = Row {
            rickroll: Some(&custom),
            ..row(None, None)
        };
        let out = f.plan(&r, &RowSettings::default(), &RowState::default());
        assert_eq!(
            out.below[0].texts(),
            ["⚠️ This link is matching one of your filters for rickrolls."]
        );
        assert!(out.below[0].presses().is_empty(), "no clicks: no link");
    }
}
