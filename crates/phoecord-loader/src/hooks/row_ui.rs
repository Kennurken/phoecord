//! MessageLogger's and Translate's message row (task 2.4.9), on the view-render wrap of 2.3.10:
//! after `RowView`'s render the row is composed as [`crate::ui::row_ui::plan`] says
//! ([`Builders::compose`]): the client's element in red or under a red tint painted over the
//! whole row (so the client's own row background, its hover grey, cannot hide it), or folded
//! away; MessageLogger's earlier versions above the message's text where that text is found in
//! the row (else first under it); what goes under the message (the translation, the other
//! plugins' lines) in the message text's column ([`RowSettings::text_column`]), drawn with the
//! UI kit ([`super::kit_draw`]); a "Translate" button over its top right while it is hovered.
//!
//! While something on the row is still moving, the hook asks the client for one more frame of
//! that row ([`Frames::request`]). A click ([`RowClicks`]) reports a key from [`ROW_KEYS`] up; it
//! acts (dismisses, opens, translates) and notifies the row's view, whose entity the last draw
//! of that message noted, so the change shows at once.
//!
//! UserMessagesPronouns' pronouns go after the author's name in the header (P.10,
//! [`super::header_name`]): once that worked in this run, the muted line under the message is
//! not drawn; until then (a build whose header is not found) it stays.
//!
//! ShikiCodeblocks' colours go into the client's own code block (P.9, [`super::code_block`]); a
//! block whose text is not found keeps the card under the message.
//!
//! This replaces the 2.3.4 marks and the unstyled translation lines (`super::message_row`) when
//! the style functions are found: without them PhoeCord cannot colour, hide or pin anything, and
//! the loader keeps the older hooks. Not run on Phoenix (2.5.1).

use super::abi::Memory;
use super::code_block;
use super::element::{Builders, Child, Composed, Placement};
use super::frames::{self, Frames};
use super::header_name::{self, Image};
use super::kit_draw::KitDraw;
use super::message_row::row_message;
use super::style::{Hsla, Style};
use super::view_wrap::{RenderCall, ViewHook, ViewHooks};
use crate::found::View;
use crate::ui::actions::Actions;
use crate::ui::clock;
use crate::ui::kit::{Node, Size, Tone};
use crate::ui::motion::Motions;
use crate::ui::row_extras::{self, Extras};
use crate::ui::row_ui::{self, Ctx, ROW_GROUP, Row, RowAction, RowSettings, RowState};
use phoecord_i18n::Localizer;
use phoecord_plugins::anti_rickroll::Rickroll;
use phoecord_plugins::fake_nitro_view::Transformed;
use phoecord_plugins::header_marks::HeaderMark;
use phoecord_plugins::message_logger::Mark;
use phoecord_plugins::shiki_codeblocks::{Block as CodeBlock, Look, highlight};
use phoecord_plugins::translate::MessageTranslation;
use phoecord_plugins::user_messages_pronouns::Header;
use std::collections::{HashMap, VecDeque};
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use std::sync::{Arc, Mutex, OnceLock, PoisonError};
use std::time::Instant;

/// The click keys of the message rows: [`crate::hooks::click::ROUTED_KEYS`] and up.
pub const ROW_KEYS: usize = crate::hooks::click::ROUTED_KEYS;

/// Where the "Translate" button sits over the row: at its bottom-right, on the message's last
/// line. Not from the top: a row's top can hold a date divider or the channel's opening header,
/// and a button placed from there floated over them (seen live on 0.1.0.2208, 2026-12-03).
pub const BUTTON_AT: Placement = Placement {
    top: 2.0,
    right: 16.0,
    from_bottom: true,
    from_left: false,
};

/// The most messages whose view entity is kept for their clicks.
const ENTITIES: usize = 512;

/// What the plugins keep about a message.
pub trait RowSource: Send + Sync + 'static {
    fn mark(&self, id: u64) -> Option<Mark>;
    fn translation(&self, id: u64) -> Option<MessageTranslation>;
    fn channel(&self, id: u64) -> Option<u64>;
    /// Its links FakeNitro draws as emoji or stickers.
    fn fake_nitro(&self, _id: u64) -> Option<Transformed> {
        None
    }
    /// Its rickroll link, as AntiRickroll found it.
    fn rickroll(&self, _id: u64) -> Option<Rickroll> {
        None
    }
    /// What the message-row plugins of task 2.4.13 keep about it, `now_ms` being now in
    /// milliseconds since the Unix epoch.
    fn extras(&self, _id: u64, _now_ms: i64) -> Extras {
        Extras::default()
    }
    /// What UserMessagesPronouns puts after the author's name in the header (P.10).
    fn header(&self, _id: u64) -> Option<Header> {
        None
    }
    /// The marks after the author's name: UserVoiceShow's speaker, then MessageLatency's clock.
    fn marks(&self, _id: u64) -> Vec<HeaderMark> {
        Vec::new()
    }
}

pub use phoecord_plugins::show_timeout_duration::Timeout;

type RemoteTimeouts = Box<dyn Fn(u64) -> Option<Timeout> + Send + Sync>;

/// What the proxy knows of a message author's timeout.
static REMOTE_TIMEOUTS: OnceLock<RemoteTimeouts> = OnceLock::new();

pub fn set_remote_timeouts(timeouts: RemoteTimeouts) {
    let _ = REMOTE_TIMEOUTS.set(timeouts);
}

/// The built-in plugins of this process, with the header marks switched on at start.
pub struct Plugins {
    /// `user_voice_show` is on, with `showInMessages`.
    pub voice: bool,
    /// `message_latency` is on.
    pub latency: bool,
}

impl RowSource for Plugins {
    fn mark(&self, id: u64) -> Option<Mark> {
        phoecord_plugins::message_logger::shared_marks().get(id)
    }

    fn translation(&self, id: u64) -> Option<MessageTranslation> {
        phoecord_plugins::translate::shared_translations().get(id)
    }

    fn channel(&self, id: u64) -> Option<u64> {
        phoecord_plugins::translate::shared_translations().channel_of(id)
    }

    fn fake_nitro(&self, id: u64) -> Option<Transformed> {
        phoecord_plugins::fake_nitro_view::shared_view().message(id)
    }

    fn rickroll(&self, id: u64) -> Option<Rickroll> {
        phoecord_plugins::anti_rickroll::rickroll_of(id)
    }

    fn extras(&self, id: u64, now_ms: i64) -> Extras {
        Extras {
            reply: phoecord_plugins::reply_timestamp::shared_replies().get(id),
            timeout: phoecord_plugins::show_timeout_duration::shared_timeouts()
                .of_message(id, now_ms)
                .or_else(|| {
                    let remote = REMOTE_TIMEOUTS.get()?(id)?;
                    (remote.until_ms > now_ms).then_some(remote)
                }),
            pronouns: phoecord_plugins::user_messages_pronouns::shared_pronouns().of_message(id),
            code: phoecord_plugins::shiki_codeblocks::shared_code().of_message(id),
            links: phoecord_plugins::message_link_embeds::shared_previews().of_message(id),
            reactions: phoecord_plugins::who_reacted::shared_reactors().show(id),
        }
    }

    fn header(&self, id: u64) -> Option<Header> {
        let mut header =
            phoecord_plugins::user_messages_pronouns::shared_pronouns().header_of(id)?;
        // The name model, when a name plugin keeps it, knows nicknames the history did not carry.
        let guild = (header.guild != 0).then_some(header.guild);
        if let Some(who) = phoecord_plugins::names::shared_names().who(guild, header.author) {
            let shown = who.shown().to_string();
            if !shown.is_empty() && !header.names.contains(&shown) {
                header.names.insert(0, shown);
            }
        }
        Some(header)
    }

    fn marks(&self, id: u64) -> Vec<HeaderMark> {
        let voice = self
            .voice
            .then(|| phoecord_plugins::user_voice_show::shared_voice().of_message(id));
        let clock = self
            .latency
            .then(|| phoecord_plugins::message_latency::shared_clocks().of_message(id));
        [voice, clock].into_iter().flatten().flatten().collect()
    }
}

/// The client's image, for [`header_name::find`]; set once the row hook is installed.
static IMAGE: OnceLock<Image> = OnceLock::new();
/// The pronouns were put after a name in this run: the line under the message is not drawn.
static HEADER_WORKS: AtomicBool = AtomicBool::new(false);
/// What was logged about the header: bit 0 a placement, bit 1 a miss, bit 2 a refusal.
static HEADER_LOGGED: AtomicU8 = AtomicU8::new(0);

/// What was logged about code blocks: bit 0 a placement, bit 1 a miss, bit 2 a refusal.
static CODE_LOGGED: AtomicU8 = AtomicU8::new(0);

/// What was logged about MessageLogger's earlier versions: bit 0 above the text, bit 1 the text
/// not found, bit 2 a refusal.
static EDITS_LOGGED: AtomicU8 = AtomicU8::new(0);

/// Where the client's image is, so the header's elements can be told by their vtables.
pub fn set_image(base: usize, len: usize) {
    let _ = IMAGE.set(Image { base, len });
}

/// Logs `line` once for `bit`.
fn header_log(bit: u8, line: impl FnOnce() -> String) {
    // Tests do not write to the user's log.
    if !cfg!(test) && HEADER_LOGGED.fetch_or(bit, Ordering::Relaxed) & bit == 0 {
        crate::log::Logger::from_env().log(&line());
    }
}

/// Logs `line` once for `bit`, about MessageLogger's earlier versions.
fn edits_log(bit: u8, line: impl FnOnce() -> String) {
    // Tests do not write to the user's log.
    if !cfg!(test) && EDITS_LOGGED.fetch_or(bit, Ordering::Relaxed) & bit == 0 {
        crate::log::Logger::from_env().log(&line());
    }
}

/// Logs `line` once for `bit`, about code blocks.
fn code_log(bit: u8, line: impl FnOnce() -> String) {
    // Tests do not write to the user's log.
    if !cfg!(test) && CODE_LOGGED.fetch_or(bit, Ordering::Relaxed) & bit == 0 {
        crate::log::Logger::from_env().log(&line());
    }
}

/// What the draws and the clicks share.
pub struct Shared {
    inner: Mutex<Inner>,
}

struct Inner {
    motions: Motions,
    actions: Actions<RowAction>,
    state: RowState,
    entities: HashMap<u64, u64>,
    order: VecDeque<u64>,
}

impl Shared {
    /// `frames`: the client can be asked for frames (else nothing moves).
    pub fn new(frames: bool) -> Arc<Shared> {
        Arc::new(Shared {
            inner: Mutex::new(Inner {
                motions: Motions::new(frames),
                actions: Actions::default(),
                state: RowState::default(),
                entities: HashMap::new(),
                order: VecDeque::new(),
            }),
        })
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl Inner {
    fn note_entity(&mut self, message: u64, entity: u64) {
        if self.entities.insert(message, entity).is_none() {
            self.order.push_back(message);
            if self.order.len() > ENTITIES
                && let Some(old) = self.order.pop_front()
            {
                self.entities.remove(&old);
            }
        }
    }
}

/// The hook on [`View::MessageRow`].
pub struct RowUiHook<M, S> {
    memory: M,
    builders: Builders,
    frames: Option<Frames>,
    strings: Localizer,
    settings: RowSettings,
    source: S,
    shared: Arc<Shared>,
}

impl<M: Memory + Send + Sync + 'static, S: RowSource> RowUiHook<M, S> {
    /// # Safety
    /// `builders` and `frames` must be the client's own functions (or stand-ins with their
    /// effects), and the hook's `after` may run only right after `RowView`'s render, on the
    /// thread that drew it, with the [`RenderCall`] of that render.
    pub unsafe fn new(
        memory: M,
        builders: Builders,
        frames: Option<Frames>,
        strings: Localizer,
        settings: RowSettings,
        source: S,
        shared: Arc<Shared>,
    ) -> Self {
        RowUiHook {
            memory,
            builders,
            frames,
            strings,
            settings,
            source,
            shared,
        }
    }
}

impl<M: Memory + Send + Sync + 'static, S: RowSource> RowUiHook<M, S> {
    /// Puts the marks and "• pronouns" after the author's name in `id`'s header, in the element
    /// at `out`; whether the pronouns went in.
    fn place_header(&self, id: u64, out: usize) -> bool {
        let header = self.source.header(id);
        let marks = self.source.marks(id);
        if header.is_none() && marks.is_empty() {
            return false;
        }
        let Some(&image) = IMAGE.get() else {
            return false;
        };
        let mut names: Vec<&str> = Vec::new();
        for name in marks
            .iter()
            .flat_map(|m| &m.names)
            .chain(header.iter().flat_map(|h| &h.names))
        {
            if !names.contains(&name.as_str()) {
                names.push(name);
            }
        }
        let pronouns = header.as_ref().map(|h| h.pronouns.clone());
        let Some(found) = header_name::find(&self.memory, image, out, &names) else {
            header_log(2, || {
                "message rows: pronouns: a row with pronouns had no name to put them after (a message under another of its author's, or a header drawn otherwise)"
                    .into()
            });
            return false;
        };
        let kit = KitDraw {
            builders: &self.builders,
            key_base: ROW_KEYS,
        };
        let nodes: Vec<Node> = marks
            .iter()
            .map(|m| Node::text(m.mark.text.clone(), Tone::Rgb(m.mark.color), Size::Small))
            .chain(
                pronouns
                    .iter()
                    .map(|p| Node::text(format!("• {p}"), Tone::Muted, Size::Small)),
            )
            .collect();
        // SAFETY: what `new` requires of the builders and of when this runs; `found` was found
        // in the element this render just made, and each drawn child is used once.
        let placed = unsafe {
            let children: Vec<Child> = nodes.iter().filter_map(|node| kit.draw(node)).collect();
            (!children.is_empty())
                .then(|| header_name::place(&self.builders, &self.memory, found, &children))
        };
        match placed {
            Some(Ok(true)) => {
                if pronouns.is_some() {
                    HEADER_WORKS.store(true, Ordering::Relaxed);
                }
                header_log(1, || {
                    format!(
                        "message rows: header: after the name (depth {}, parent vt+{:#x} @{:#x}, string +{:#x})",
                        found.depth, found.parent_rva, found.offset, found.at
                    )
                });
                pronouns.is_some()
            }
            Some(Ok(false)) | None => {
                header_log(4, || {
                    "message rows: pronouns: the name was found, but no row could be styled".into()
                });
                false
            }
            Some(Err(e)) => {
                header_log(4, || format!("message rows: pronouns: not placed ({e:?})"));
                false
            }
        }
    }

    /// MessageLogger's earlier versions above the message's text, `content`, in the element at
    /// `out`, as Vencord puts them: whether they went in (else they go under the message).
    fn place_edits(&self, out: usize, edits: &Node, content: Option<&str>) -> bool {
        let (Some(content), Some(&image)) = (content, IMAGE.get()) else {
            return false;
        };
        if self.builders.styling.is_none() {
            return false;
        }
        let texts = [content, content.trim()];
        let Some(found) =
            header_name::find_text(&self.memory, image, out, &texts, content.len().max(1))
        else {
            edits_log(2, || {
                "message rows: edits: the message's text was not found in its row; the earlier versions go under it"
                    .into()
            });
            return false;
        };
        let kit = KitDraw {
            builders: &self.builders,
            key_base: ROW_KEYS,
        };
        // SAFETY: what `new` requires of the builders and of when this runs; `found` was found
        // in the element this render just made, and the drawn child is used once.
        let placed = unsafe {
            kit.draw(edits).map(|child| {
                header_name::place_above(&self.builders, &self.memory, found, &[child])
            })
        };
        match placed {
            Some(Ok(true)) => {
                edits_log(1, || {
                    format!(
                        "message rows: edits: above the message's text (depth {}, parent vt+{:#x} @{:#x}, string +{:#x})",
                        found.depth, found.parent_rva, found.offset, found.at
                    )
                });
                true
            }
            Some(Ok(false)) | None => false,
            Some(Err(e)) => {
                edits_log(4, || format!("message rows: edits: not placed ({e:?})"));
                false
            }
        }
    }

    /// ShikiCodeblocks' colours in the client's own code blocks, in the element at `out` (P.9);
    /// the blocks left for the card under the message.
    fn place_code(
        &self,
        out: usize,
        code: (Vec<CodeBlock>, Look),
    ) -> Option<(Vec<CodeBlock>, Look)> {
        let Some(&image) = IMAGE.get() else {
            return Some(code);
        };
        let (blocks, look) = code;
        let mut left = Vec::new();
        for block in blocks {
            let lines = highlight(&block.lang, &block.code);
            let texts = code_block::texts(&block.code);
            let texts: Vec<&str> = texts.iter().map(String::as_str).collect();
            let found = (lines.len() <= code_block::MAX_LINES_IN_BLOCK)
                .then(|| {
                    header_name::find_text(&self.memory, image, out, &texts, code_block::MAX_CODE)
                })
                .flatten();
            let Some(found) = found else {
                code_log(2, || {
                    "message rows: code: a code block's text was not found in its row; the card under the message is drawn"
                        .into()
                });
                left.push(block);
                continue;
            };
            // SAFETY: what `new` requires of the builders and of when this runs; `found` was
            // found in the element this render just made, and the drawn lines are used once.
            let placed = unsafe {
                code_block::draw(&self.builders, &lines, &look.palette)
                    .and_then(|with| code_block::replace(&self.builders, &self.memory, found, with))
            };
            match placed {
                Ok(true) => code_log(1, || {
                    format!(
                        "message rows: code: coloured in the client's block (depth {}, parent vt+{:#x} @{:#x}, string +{:#x})",
                        found.depth, found.parent_rva, found.offset, found.at
                    )
                }),
                Ok(false) => {
                    code_log(4, || {
                        "message rows: code: the block was found, but nothing could be styled"
                            .into()
                    });
                    left.push(block);
                }
                Err(e) => {
                    code_log(4, || format!("message rows: code: not placed ({e:?})"));
                    left.push(block);
                }
            }
        }
        (!left.is_empty()).then_some((left, look))
    }
}

/// The wrapper's style for [`row_ui::Around`]'s text colour; `None` without one (the overlay
/// style needs no wrapper: its tint is [`tint`]).
fn around_style(around: row_ui::Around) -> Option<Style> {
    let text = around.text.and_then(|t| t.rgb())?;
    Some(Style {
        text_color: Some(Hsla::rgb(text, 1.0)),
        ..Style::default()
    })
}

/// The tint painted over the row for [`row_ui::Around`]'s wash ([`Composed::tint`]).
fn tint(around: row_ui::Around) -> Option<Hsla> {
    let (tone, a) = around.wash?;
    Some(Hsla::rgb(tone.rgb()?, a))
}

impl<M: Memory + Send + Sync + 'static, S: RowSource> ViewHook for RowUiHook<M, S> {
    fn after(&self, call: &RenderCall) {
        let Some(id) = row_message(&self.memory, call.state) else {
            return;
        };
        let mark = self.source.mark(id);
        let translation = self.source.translation(id);
        let fake = self.source.fake_nitro(id);
        let rickroll = self.source.rickroll(id);
        let now_ms = clock::now() * 1000;
        let mut extras = self.source.extras(id, now_ms);
        // The pronouns go after the name in the header; once that worked, a row whose header
        // is not found (a message under another of the same author) gets no line either, as in
        // Vencord.
        let placed = self.place_header(id, call.out);
        if extras.pronouns.is_some() && (placed || HEADER_WORKS.load(Ordering::Relaxed)) {
            extras.pronouns = None;
        }
        extras.code = extras
            .code
            .take()
            .and_then(|code| self.place_code(call.out, code));
        let channel = self
            .source
            .channel(id)
            .or_else(|| mark.as_ref().map(|m| m.channel_id).filter(|&c| c != 0));
        let now = Instant::now();
        let (mut plan, moving) = {
            let mut inner = self.shared.lock();
            if let Some(entity) = frames::entity_of(&self.memory, call.cx) {
                inner.note_entity(id, entity);
            }
            let Inner {
                motions,
                actions,
                state,
                ..
            } = &mut *inner;
            let time = |iso: &str| clock::local_short(iso);
            let mut ctx = Ctx {
                motions,
                actions,
                now,
                tr: &self.strings,
                time: &time,
                clickable: self.builders.clicks.is_some(),
            };
            let row = Row {
                id,
                mark: mark.as_ref(),
                translation: translation.as_ref(),
                channel,
                fake: fake.as_ref(),
                rickroll: rickroll.as_ref(),
            };
            let mut plan = row_ui::plan(&row, &self.settings, state, &mut ctx);
            if !extras.is_empty() {
                let tr = &self.strings;
                row_extras::add(
                    &extras,
                    tr,
                    now,
                    now_ms,
                    clock::local_offset(),
                    ctx.motions,
                    &mut plan,
                );
            }
            (plan, motions.moving(now))
        };
        if plan.is_empty() {
            return;
        }
        if let Some(edits) = plan.edits.take()
            && !self.place_edits(call.out, &edits, plan.content.as_deref())
        {
            plan.below.insert(0, edits);
        }
        let kit = KitDraw {
            builders: &self.builders,
            key_base: ROW_KEYS,
        };
        // SAFETY (each draw): what `new` requires of the builders and of when this runs.
        let below: Vec<Child> = plan
            .below
            .iter()
            .filter_map(|node| unsafe { kit.draw(node) })
            .collect();
        let pinned: Vec<Child> = plan
            .pinned
            .iter()
            .filter_map(|node| unsafe { kit.draw(node) })
            .collect();
        let composed = Composed {
            around: plan.around.and_then(around_style),
            tint: plan.around.and_then(tint),
            indent: plan.indent,
            hide: plan.hide,
            group: (!pinned.is_empty() || plan.reveals).then_some(ROW_GROUP),
            above: &[],
            below: &below,
            pinned: (!pinned.is_empty()).then_some((&pinned[..], BUTTON_AT)),
        };
        // SAFETY: as above. A refusal leaves the row as the client drew it.
        let _ = unsafe { self.builders.compose(&self.memory, call.out, &composed) };
        if moving && let Some(frames) = self.frames {
            // SAFETY: the client's own functions, with this render's window and context.
            let _ = unsafe { frames.request(&self.memory, call.window, call.cx) };
        }
    }
}

/// What a row's click does.
pub struct RowClicks {
    shared: Arc<Shared>,
    /// Delivers the "Translate" menu entry's click for a message (channel, message); called on
    /// the UI thread, so it must hand the work to another thread.
    translate: Box<dyn Fn(u64, u64) + Send + Sync>,
    dismiss: Box<dyn Fn(u64) + Send + Sync>,
    /// Opens AntiRickroll's window for a message (channel, message); called on the UI thread,
    /// so it must hand the work to another thread.
    rickroll: Box<dyn Fn(u64, u64) + Send + Sync>,
}

impl RowClicks {
    pub fn new(
        shared: Arc<Shared>,
        translate: impl Fn(u64, u64) + Send + Sync + 'static,
        dismiss: impl Fn(u64) + Send + Sync + 'static,
    ) -> RowClicks {
        RowClicks {
            shared,
            translate: Box::new(translate),
            dismiss: Box::new(dismiss),
            rickroll: Box::new(|_, _| {}),
        }
    }

    /// Where the "Details" link under a rickroll goes (channel, message).
    pub fn with_rickroll(mut self, open: impl Fn(u64, u64) + Send + Sync + 'static) -> RowClicks {
        self.rickroll = Box::new(open);
        self
    }

    /// The click of `key` (less [`ROW_KEYS`]). Returns the view entity to notify, if the message
    /// was drawn.
    pub fn press(&self, key: usize) -> Option<u64> {
        let (action, entity) = {
            let mut inner = self.shared.lock();
            let action = inner.actions.get(key).cloned()?;
            match action {
                RowAction::History(id) => inner.state.toggle_history(id),
                RowAction::Reveal(id) => inner.state.toggle_revealed(id),
                RowAction::Dismiss(id) => inner.motions.forget("tr", id),
                RowAction::Translate { .. } | RowAction::Rickroll { .. } => {}
            }
            let id = match action {
                RowAction::History(id) | RowAction::Reveal(id) | RowAction::Dismiss(id) => id,
                RowAction::Translate { message, .. } | RowAction::Rickroll { message, .. } => {
                    message
                }
            };
            (action, inner.entities.get(&id).copied())
        };
        match action {
            RowAction::Dismiss(id) => (self.dismiss)(id),
            RowAction::Translate { message, channel } => (self.translate)(channel, message),
            RowAction::Rickroll { message, channel } => (self.rickroll)(channel, message),
            RowAction::History(_) | RowAction::Reveal(_) => {}
        }
        entity
    }

    /// Routes the row keys' clicks here: each acts, then notifies the row's view.
    pub fn route(self) -> bool {
        crate::hooks::click::route(ROW_KEYS, move |key, app| {
            if let Some(entity) = self.press(key) {
                // SAFETY: a click runs on the UI thread with the client's own app, outside a
                // draw.
                unsafe { frames::notify(app, entity) };
            }
        })
    }
}

/// Registers the row on [`View::MessageRow`].
///
/// # Safety
/// As [`RowUiHook::new`].
#[allow(clippy::too_many_arguments)]
pub unsafe fn add<M: Memory + Send + Sync + 'static, S: RowSource>(
    hooks: &mut ViewHooks,
    memory: M,
    builders: Builders,
    frames: Option<Frames>,
    strings: Localizer,
    settings: RowSettings,
    source: S,
    shared: Arc<Shared>,
) {
    // SAFETY: forwarded from the caller's contract.
    let hook =
        unsafe { RowUiHook::new(memory, builders, frames, strings, settings, source, shared) };
    hooks.add(View::MessageRow, hook);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hooks::element::stand_in;
    use crate::hooks::message_row::ROW_MESSAGE_ID;

    const STATE: usize = 0x5000;
    const CX: usize = 0x6000;
    const ID: u64 = 1_576_002_719_922_262_037;
    const ORIGINAL: [u64; 4] = [0x11, 0x22, 0x33, 0];

    #[derive(Default)]
    struct Words(HashMap<usize, u64>);

    impl Memory for Words {
        fn read(&self, addr: usize, buf: &mut [u8]) -> bool {
            buf.chunks_mut(8).enumerate().all(|(i, chunk)| {
                self.0.get(&(addr + i * 8)).is_some_and(|word| {
                    chunk.copy_from_slice(&word.to_le_bytes()[..chunk.len()]);
                    true
                })
            })
        }
    }

    struct Fixed(Option<Mark>, Option<MessageTranslation>, Option<u64>);
    impl RowSource for Fixed {
        fn mark(&self, id: u64) -> Option<Mark> {
            self.0.clone().filter(|_| id == ID)
        }
        fn translation(&self, id: u64) -> Option<MessageTranslation> {
            self.1.clone().filter(|_| id == ID)
        }
        fn channel(&self, id: u64) -> Option<u64> {
            self.2.filter(|_| id == ID)
        }
    }

    fn run(source: Fixed, shared: &Arc<Shared>) -> [u64; 4] {
        run_with(source, shared, RowSettings::default())
    }

    fn run_with(source: Fixed, shared: &Arc<Shared>, settings: RowSettings) -> [u64; 4] {
        let mut out = ORIGINAL;
        let at = (&raw mut out) as usize;
        let mut words = Words::default();
        words.0.insert(STATE + ROW_MESSAGE_ID, ID);
        words.0.insert(CX + 8, (5u64 << 32) | 42);
        for (i, word) in ORIGINAL.into_iter().enumerate() {
            words.0.insert(at + i * 8, word);
        }
        stand_in::take();
        // SAFETY: the stand-in builders over buffers of this test; no frames.
        let hook = unsafe {
            RowUiHook::new(
                words,
                stand_in::BUILDERS,
                None,
                Localizer::new("en"),
                settings,
                source,
                shared.clone(),
            )
        };
        hook.after(&RenderCall {
            view: View::MessageRow,
            out: at,
            state: STATE,
            window: 0,
            cx: CX,
        });
        out
    }

    fn written(calls: &[stand_in::Call]) -> Vec<String> {
        calls
            .iter()
            .filter_map(|call| match call {
                stand_in::Call::Text { text, .. } => Some(text.clone()),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn a_row_with_nothing_logged_or_translated_is_left_alone() {
        let shared = Shared::new(false);
        assert_eq!(run(Fixed(None, None, None), &shared), ORIGINAL);
        assert!(stand_in::take().is_empty());
    }

    /// Vencord's look (the owner's ruling on 2.0.101321, 2026-12-13): a deleted message keeps
    /// its place under a red tint painted over the row, with no "Deleted" line; the earlier
    /// versions of an edited one, where its text is not found in the row, go first under it, in
    /// the text column.
    #[test]
    fn a_deleted_row_is_tinted_over_and_edits_start_in_the_text_column() {
        use phoecord_plugins::message_logger::{Change, Version};
        let shared = Shared::new(false);
        let deleted = Mark {
            deleted: true,
            deleted_at: Some(1_796_207_460_000),
            channel_id: 9,
            ..Mark::default()
        };
        stand_in::take_raw();
        let out = run(Fixed(Some(deleted), None, None), &shared);
        assert_ne!(out, ORIGINAL);
        let text = written(&stand_in::take());
        assert!(
            text.iter().all(|t| !t.contains("Deleted")),
            "no line under it: {text:?}"
        );
        let tinted = stand_in::take_raw()
            .iter()
            .filter_map(|(style, _)| crate::hooks::style::stand_in::background_alpha(style))
            .any(|a| (a - row_ui::WASH).abs() < 1e-6);
        assert!(
            tinted,
            "a layer at Vencord's 15% (nothing moves without frames)"
        );
        let edited = Mark {
            channel_id: 9,
            changes: vec![Change {
                text: "helo".into(),
                removed: false,
                at: 1_796_205_600_000,
            }],
            current: Version {
                content: "hello".into(),
                at: None,
            },
            ..Mark::default()
        };
        let settings = RowSettings {
            text_column: 72.0,
            ..RowSettings::default()
        };
        run_with(Fixed(Some(edited), None, None), &shared, settings);
        assert_eq!(written(&stand_in::take())[0], "helo (edited)");
        assert!(
            stand_in::take_raw()
                .iter()
                .any(|(style, _)| crate::hooks::style::stand_in::padding_left(style) == Some(72.0)),
            "the lines start in the text column"
        );
    }

    #[test]
    fn the_overlay_is_a_tint_and_the_text_style_a_wrapper() {
        let overlay = row_ui::Around {
            text: None,
            wash: Some((row_ui::DELETED_RED, row_ui::WASH)),
        };
        assert!(around_style(overlay).is_none(), "no wrapper behind the row");
        assert_eq!(tint(overlay).map(|c| c.a), Some(row_ui::WASH));
        let text = row_ui::Around {
            text: Some(row_ui::DELETED_RED),
            wash: None,
        };
        assert!(around_style(text).and_then(|s| s.text_color).is_some());
        assert!(tint(text).is_none());
    }

    #[test]
    fn a_translated_row_gets_its_quote_and_a_dismiss_that_notifies_the_row() {
        let shared = Shared::new(false);
        let shown = MessageTranslation::Translated {
            text: "Hello".into(),
            source_language: "French".into(),
        };
        let out = run(Fixed(None, Some(shown), Some(9)), &shared);
        assert_ne!(out, ORIGINAL);
        assert_eq!(
            written(&stand_in::take()),
            ["Hello", "Translated from French", "Dismiss"]
        );
        let dismissed = Arc::new(Mutex::new(Vec::new()));
        let seen = dismissed.clone();
        let clicks = RowClicks::new(
            shared.clone(),
            |_, _| panic!("not a translate click"),
            move |id| seen.lock().unwrap().push(id),
        );
        let key = shared.lock().actions.key(&RowAction::Dismiss(ID));
        assert_eq!(clicks.press(key), Some((5u64 << 32) | 42));
        assert_eq!(*dismissed.lock().unwrap(), [ID]);
    }

    /// Memory of this test: the words of `Words`, and real buffers read as they are.
    struct Mixed {
        words: Words,
        buffers: Vec<(usize, usize)>,
    }

    impl Memory for Mixed {
        fn read(&self, addr: usize, buf: &mut [u8]) -> bool {
            let inside = self
                .buffers
                .iter()
                .any(|&(at, len)| addr >= at && addr + buf.len() <= at + len);
            if !inside {
                return self.words.read(addr, buf);
            }
            // SAFETY: the range lies inside one of this test's live buffers.
            unsafe {
                std::ptr::copy_nonoverlapping(addr as *const u8, buf.as_mut_ptr(), buf.len())
            };
            true
        }
    }

    struct Pronounced;
    impl RowSource for Pronounced {
        fn mark(&self, _: u64) -> Option<Mark> {
            None
        }
        fn translation(&self, _: u64) -> Option<MessageTranslation> {
            None
        }
        fn channel(&self, _: u64) -> Option<u64> {
            None
        }
        fn extras(&self, _: u64, _: i64) -> Extras {
            Extras {
                pronouns: Some("he/him".into()),
                ..Extras::default()
            }
        }
        fn header(&self, id: u64) -> Option<Header> {
            (id == ID).then(|| Header {
                pronouns: "he/him".into(),
                guild: 1,
                author: 7,
                names: vec!["Bobby".into()],
            })
        }
    }

    /// The image of these tests: one vtable each for a `div` and a text leaf, as `[drop, size,
    /// align]`. One for all of them, since [`set_image`] keeps the first it is given.
    static TEST_IMAGE: [u64; 16] = {
        let mut image = [0u64; 16];
        image[1] = 0x108;
        image[2] = 8;
        image[9] = 0x40;
        image[10] = 8;
        image
    };

    /// Sets [`TEST_IMAGE`] as the client's image; the vtables of a `div` and of a text leaf.
    fn test_image() -> (u64, u64) {
        let base = TEST_IMAGE.as_ptr() as usize;
        set_image(base, 16 * 8);
        (base as u64, base as u64 + 0x40)
    }

    #[test]
    fn pronouns_go_after_the_name_and_the_line_under_is_left_out() {
        let base = TEST_IMAGE.as_ptr() as usize;
        let (div_vt, leaf_vt) = test_image();
        // The row: a root `div` whose second inline child is the name's leaf.
        let mut leaf = [0u64; 8];
        let name = b"Bobby";
        let mut s = [0u8; 24];
        s[0] = name.len() as u8;
        s[1..6].copy_from_slice(name);
        for (i, w) in s.chunks(8).enumerate() {
            leaf[2 + i] = u64::from_le_bytes(w.try_into().unwrap());
        }
        let mut root = vec![0u64; 0x108 / 8];
        let leaf_words = [0x77, leaf.as_ptr() as u64, leaf_vt, 0];
        root[0xe0 / 8..0xe0 / 8 + 4].copy_from_slice(&leaf_words);
        let mut out = [0x77, root.as_ptr() as u64, div_vt, 0];
        let at = (&raw mut out) as usize;
        let mut words = Words::default();
        words.0.insert(STATE + ROW_MESSAGE_ID, ID);
        let memory = Mixed {
            words,
            buffers: vec![
                (base, 16 * 8),
                (leaf.as_ptr() as usize, 8 * 8),
                (root.as_ptr() as usize, 0x108),
                (at, 32),
            ],
        };
        stand_in::take();
        // SAFETY: the stand-in builders over buffers of this test; no frames.
        let hook = unsafe {
            RowUiHook::new(
                memory,
                stand_in::BUILDERS.with_styling(stand_in::STYLING),
                None,
                Localizer::new("en"),
                RowSettings::default(),
                Pronounced,
                Shared::new(false),
            )
        };
        hook.after(&RenderCall {
            view: View::MessageRow,
            out: at,
            state: STATE,
            window: 0,
            cx: CX,
        });
        let calls = stand_in::take();
        assert_eq!(written(&calls), ["• he/him"]);
        // The leaf went into a new `div`, which took its slot.
        assert!(
            calls
                .iter()
                .any(|c| matches!(c, stand_in::Call::Push { child, .. } if *child == leaf_words))
        );
        assert_ne!(root[0xe0 / 8..0xe0 / 8 + 4], leaf_words);
        // Nothing else to draw: the row itself is left as it was.
        assert_eq!(out, [0x77, root.as_ptr() as u64, div_vt, 0]);
        assert!(HEADER_WORKS.load(Ordering::Relaxed));
    }

    struct Coded;
    impl RowSource for Coded {
        fn mark(&self, _: u64) -> Option<Mark> {
            None
        }
        fn translation(&self, _: u64) -> Option<MessageTranslation> {
            None
        }
        fn channel(&self, _: u64) -> Option<u64> {
            None
        }
        fn extras(&self, _: u64, _: i64) -> Extras {
            Extras {
                code: Some((
                    vec![CodeBlock {
                        lang: "rust".into(),
                        code: "let a = 1;\n".into(),
                    }],
                    Look::default(),
                )),
                ..Extras::default()
            }
        }
    }

    #[test]
    fn a_code_block_is_coloured_in_the_clients_block_and_no_card_is_drawn() {
        let base = TEST_IMAGE.as_ptr() as usize;
        let (div_vt, leaf_vt) = test_image();
        // The block's leaf holds the code without its last line break.
        let mut leaf = [0u64; 8];
        let code = b"let a = 1;";
        let mut s = [0u8; 24];
        s[0] = code.len() as u8;
        s[1..1 + code.len()].copy_from_slice(code);
        for (i, w) in s.chunks(8).enumerate() {
            leaf[2 + i] = u64::from_le_bytes(w.try_into().unwrap());
        }
        let mut root = vec![0u64; 0x108 / 8];
        let leaf_words = [0x77, leaf.as_ptr() as u64, leaf_vt, 0];
        root[0xe0 / 8..0xe0 / 8 + 4].copy_from_slice(&leaf_words);
        let mut out = [0x77, root.as_ptr() as u64, div_vt, 0];
        let at = (&raw mut out) as usize;
        let mut words = Words::default();
        words.0.insert(STATE + ROW_MESSAGE_ID, ID);
        let memory = Mixed {
            words,
            buffers: vec![
                (base, 16 * 8),
                (leaf.as_ptr() as usize, 8 * 8),
                (root.as_ptr() as usize, 0x108),
                (at, 32),
            ],
        };
        stand_in::take();
        // SAFETY: the stand-in builders over buffers of this test; no frames.
        let hook = unsafe {
            RowUiHook::new(
                memory,
                stand_in::BUILDERS.with_styling(stand_in::STYLING),
                None,
                Localizer::new("en"),
                RowSettings::default(),
                Coded,
                Shared::new(false),
            )
        };
        hook.after(&RenderCall {
            view: View::MessageRow,
            out: at,
            state: STATE,
            window: 0,
            cx: CX,
        });
        let calls = stand_in::take();
        let text = written(&calls);
        assert!(text.contains(&"let".to_string()), "{text:?}");
        assert!(
            !text.contains(&"rust".to_string()),
            "no card with its language"
        );
        // The client's leaf went into a new `div`, and the slot now holds PhoeCord's column.
        assert!(
            calls
                .iter()
                .any(|c| matches!(c, stand_in::Call::Push { child, .. } if *child == leaf_words))
        );
        assert_ne!(root[0xe0 / 8..0xe0 / 8 + 4], leaf_words);
        // No card: the row itself is left as it was.
        assert_eq!(out, [0x77, root.as_ptr() as u64, div_vt, 0]);
    }

    #[test]
    fn a_history_click_opens_the_history_for_the_next_draw() {
        let shared = Shared::new(false);
        let clicks = RowClicks::new(shared.clone(), |_, _| (), |_| ());
        let key = shared.lock().actions.key(&RowAction::History(ID));
        assert_eq!(clicks.press(key), None, "never drawn: nothing to notify");
        assert!(shared.lock().state.open_history_contains(ID));
        assert_eq!(clicks.press(usize::MAX), None);
    }

    /// P.8: the "Details" link under a rickroll opens AntiRickroll's window for that message.
    #[test]
    fn a_rickroll_details_click_goes_to_the_plugin() {
        let shared = Shared::new(false);
        let opened = Arc::new(Mutex::new(Vec::new()));
        let seen = opened.clone();
        let clicks = RowClicks::new(
            shared.clone(),
            |_, _| panic!("not a translate click"),
            |_| panic!("not a dismiss click"),
        )
        .with_rickroll(move |channel, message| seen.lock().unwrap().push((channel, message)));
        let key = shared.lock().actions.key(&RowAction::Rickroll {
            message: ID,
            channel: 9,
        });
        clicks.press(key);
        assert_eq!(*opened.lock().unwrap(), [(9, ID)]);
    }
}
