//! MessageLogger's and Translate's message row (task 2.4.9), on the view-render wrap of 2.3.10:
//! after `RowView`'s render the row is composed as [`crate::ui::row_ui::plan`] says
//! ([`Builders::compose`]): the client's element in red or on a red wash, or folded away; the
//! history, the removed attachments and the translation under it, drawn with the UI kit
//! ([`super::kit_draw`]); a "Translate" button over its top right while it is hovered.
//!
//! While something on the row is still moving, the hook asks the client for one more frame of
//! that row ([`Frames::request`]). A click ([`RowClicks`]) reports a key from [`ROW_KEYS`] up; it
//! acts (dismisses, opens, translates) and notifies the row's view, whose entity the last draw
//! of that message noted, so the change shows at once.
//!
//! This replaces the 2.3.4 marks and the unstyled translation lines (`super::message_row`) when
//! the style functions are found: without them PhoeCord cannot colour, hide or pin anything, and
//! the loader keeps the older hooks. Not run on Phoenix (2.5.1).

use super::abi::Memory;
use super::element::{Builders, Child, Composed, Placement};
use super::frames::{self, Frames};
use super::kit_draw::KitDraw;
use super::message_row::row_message;
use super::style::{Hsla, Style};
use super::view_wrap::{RenderCall, ViewHook, ViewHooks};
use crate::found::View;
use crate::ui::actions::Actions;
use crate::ui::clock;
use crate::ui::motion::Motions;
use crate::ui::row_ui::{self, Ctx, ROW_GROUP, Row, RowAction, RowSettings, RowState};
use phoecord_i18n::Localizer;
use phoecord_plugins::fake_nitro_view::Transformed;
use phoecord_plugins::message_logger::Mark;
use phoecord_plugins::translate::MessageTranslation;
use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, Mutex, PoisonError};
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
}

/// The built-in plugins of this process.
pub struct Plugins;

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

/// The wrapper's style for [`row_ui::Around`].
fn around_style(around: row_ui::Around) -> Style {
    let wash = around
        .wash
        .and_then(|(tone, a)| tone.rgb().map(|rgb| Hsla::rgb(rgb, a)));
    Style {
        text_color: around
            .text
            .and_then(|t| t.rgb())
            .map(|rgb| Hsla::rgb(rgb, 1.0)),
        background: wash,
        radius: wash.map(|_| 4.0),
        ..Style::default()
    }
}

impl<M: Memory + Send + Sync + 'static, S: RowSource> ViewHook for RowUiHook<M, S> {
    fn after(&self, call: &RenderCall) {
        let Some(id) = row_message(&self.memory, call.state) else {
            return;
        };
        let mark = self.source.mark(id);
        let translation = self.source.translation(id);
        let fake = self.source.fake_nitro(id);
        let channel = self
            .source
            .channel(id)
            .or_else(|| mark.as_ref().map(|m| m.channel_id).filter(|&c| c != 0));
        let now = Instant::now();
        let (plan, moving) = {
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
            };
            let plan = row_ui::plan(&row, &self.settings, state, &mut ctx);
            (plan, motions.moving(now))
        };
        if plan.is_empty() {
            return;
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
            around: plan.around.map(around_style),
            hide: plan.hide,
            group: (!pinned.is_empty() || plan.reveals).then_some(ROW_GROUP),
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
        }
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
                RowAction::Translate { .. } => {}
            }
            let id = match action {
                RowAction::History(id) | RowAction::Reveal(id) | RowAction::Dismiss(id) => id,
                RowAction::Translate { message, .. } => message,
            };
            (action, inner.entities.get(&id).copied())
        };
        match action {
            RowAction::Dismiss(id) => (self.dismiss)(id),
            RowAction::Translate { message, channel } => (self.translate)(channel, message),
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
                RowSettings::default(),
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

    #[test]
    fn a_history_click_opens_the_history_for_the_next_draw() {
        let shared = Shared::new(false);
        let clicks = RowClicks::new(shared.clone(), |_, _| (), |_| ());
        let key = shared.lock().actions.key(&RowAction::History(ID));
        assert_eq!(clicks.press(key), None, "never drawn: nothing to notify");
        assert!(shared.lock().state.open_history_contains(ID));
        assert_eq!(clicks.press(usize::MAX), None);
    }
}
