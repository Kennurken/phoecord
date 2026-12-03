//! Translate's chat bar button (task 2.4.11), on the view-render wrap of 2.3.10: after
//! `ComposerView`'s render, a small "Translate" button is pinned over the chat input, left of the
//! client's own buttons. It shows whether `autoTranslate` is on (accent when on, muted when off)
//! and a click flips it, as a right click on Vencord's button does. Vencord's left click opens
//! the plugin's window; here the window is the channel menu's "Translate Settings" (2.4.10).
//!
//! The state is the built-in plugin's ([`Translations::auto_translate`]); a click shows the new
//! state at once ([`Translations::expect_auto_translate`]) and delivers the plugin's channel menu
//! entry `auto_translate` on another thread, which flips the plugin's `autoTranslate` itself, so
//! the button, `/phoecord autotranslate` and the menu entry share one switch.
//!
//! Needs the style functions (to pin and colour) and the click functions; without either nothing
//! is drawn. Checked live on 0.1.0.2208: the button shows, a click flips `autoTranslate` both ways
//! and the plugin keeps it.
//!
//! [`Translations::auto_translate`]: phoecord_plugins::translate::Translations::auto_translate
//! [`Translations::expect_auto_translate`]: phoecord_plugins::translate::Translations::expect_auto_translate

use crate::found::View;
use crate::hooks::abi::Memory;
use crate::hooks::element::{Builders, Composed, Placement};
use crate::hooks::kit_draw::KitDraw;
use crate::hooks::view_wrap::{RenderCall, ViewHook, ViewHooks};
use crate::ui::kit::{Node, Press, Tone};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

/// The click keys of the chat bar: past the modals'.
pub const CHAT_BAR_KEYS: usize = crate::hooks::click::ROUTED_KEYS + (3 << 20);

/// The button's key (less [`CHAT_BAR_KEYS`]).
const KEY_AUTO: usize = 0;

/// Over the chat input's right side, left of the client's buttons: a server channel has five
/// (gift, GIF, stickers, emoji, apps), a bot's DM two, and a button placed for the DM covered
/// the server's (measured live on 0.1.0.2208, 2026-12-03).
pub const AT: Placement = Placement {
    top: 13.0,
    right: 212.0,
    from_bottom: false,
    from_left: false,
};

/// The button for the state `on`, labelled `label`.
pub fn button(on: bool, label: &str) -> Node {
    let tone = if on { Tone::Accent } else { Tone::Muted };
    Node::button(
        format!("🌐 {label}"),
        tone,
        Press {
            id: "chat-bar-auto-translate".into(),
            key: KEY_AUTO,
        },
    )
}

/// What the button reads and does.
pub struct ChatBar {
    /// Whether `autoTranslate` is on.
    on: Box<dyn Fn() -> bool + Send + Sync>,
    /// Shows the new state and has the plugin flip it; called on the UI thread, so the plugin's
    /// part must go to another thread.
    flip: Box<dyn Fn(bool) + Send + Sync>,
    /// The composer's entity, to redraw it after a click (`0` until it is drawn).
    entity: AtomicU64,
}

impl ChatBar {
    pub fn new(
        on: impl Fn() -> bool + Send + Sync + 'static,
        flip: impl Fn(bool) + Send + Sync + 'static,
    ) -> Arc<ChatBar> {
        Arc::new(ChatBar {
            on: Box::new(on),
            flip: Box::new(flip),
            entity: AtomicU64::new(0),
        })
    }

    /// The click of `key` (less [`CHAT_BAR_KEYS`]); the entity to notify.
    pub fn press(&self, key: usize) -> Option<u64> {
        if key != KEY_AUTO {
            return None;
        }
        (self.flip)(!(self.on)());
        let entity = self.entity.load(Ordering::Acquire);
        (entity != 0).then_some(entity)
    }

    /// Routes the chat bar's clicks here.
    pub fn route(self: &Arc<ChatBar>) -> bool {
        let bar = self.clone();
        crate::hooks::click::route(CHAT_BAR_KEYS, move |key, app| {
            if let Some(entity) = bar.press(key) {
                // SAFETY: a click runs on the UI thread with the client's own app, outside a
                // draw.
                unsafe { crate::hooks::frames::notify(app, entity) };
            }
        })
    }
}

/// The chat bar surface.
pub struct ChatBarHook<M> {
    memory: M,
    builders: Builders,
    bar: Arc<ChatBar>,
    label: String,
}

impl<M: Memory + Send + Sync + 'static> ChatBarHook<M> {
    /// # Safety
    /// `builders` must be the client's own functions (or stand-ins with their effects), and the
    /// hook's `after` may run only right after `ComposerView`'s render, on the thread that drew
    /// it, with the [`RenderCall`] of that render.
    pub unsafe fn new(memory: M, builders: Builders, bar: Arc<ChatBar>, label: String) -> Self {
        ChatBarHook {
            memory,
            builders,
            bar,
            label,
        }
    }
}

impl<M: Memory + Send + Sync + 'static> ViewHook for ChatBarHook<M> {
    fn after(&self, call: &RenderCall) {
        if self.builders.clicks.is_none() {
            return;
        }
        if let Some(entity) = crate::hooks::frames::entity_of(&self.memory, call.cx) {
            self.bar.entity.store(entity, Ordering::Release);
        }
        let kit = KitDraw {
            builders: &self.builders,
            key_base: CHAT_BAR_KEYS,
        };
        // SAFETY: what `new` requires of the builders and of when this runs.
        let Some(pinned) = (unsafe { kit.draw(&button((self.bar.on)(), &self.label)) }) else {
            return;
        };
        let children = [pinned];
        let composed = Composed {
            pinned: Some((&children, AT)),
            ..Composed::default()
        };
        // SAFETY: as above. A refusal leaves the chat input as the client drew it.
        let _ = unsafe { self.builders.compose(&self.memory, call.out, &composed) };
    }
}

/// Registers the surface on [`View::Composer`].
///
/// # Safety
/// As [`ChatBarHook::new`].
pub unsafe fn add<M: Memory + Send + Sync + 'static>(
    hooks: &mut ViewHooks,
    memory: M,
    builders: Builders,
    bar: Arc<ChatBar>,
    label: String,
) {
    // SAFETY: forwarded from the caller's contract.
    let hook = unsafe { ChatBarHook::new(memory, builders, bar, label) };
    hooks.add(View::Composer, hook);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hooks::element::stand_in;
    use std::collections::HashMap;
    use std::sync::atomic::AtomicBool;

    const ORIGINAL: [u64; 4] = [0x11, 0x22, 0x33, 0];

    #[derive(Default)]
    struct Words(HashMap<usize, u64>);
    impl Memory for Words {
        fn read(&self, addr: usize, buf: &mut [u8]) -> bool {
            buf.chunks_mut(8).enumerate().all(|(i, chunk)| {
                self.0.get(&(addr + i * 8)).is_some_and(|w| {
                    chunk.copy_from_slice(&w.to_le_bytes()[..chunk.len()]);
                    true
                })
            })
        }
    }

    fn switch() -> (Arc<AtomicBool>, Arc<ChatBar>) {
        let state = Arc::new(AtomicBool::new(false));
        let (read, write) = (state.clone(), state.clone());
        let bar = ChatBar::new(
            move || read.load(Ordering::SeqCst),
            move |on| write.store(on, Ordering::SeqCst),
        );
        (state, bar)
    }

    fn draw(builders: Builders, bar: Arc<ChatBar>) -> ([u64; 4], Vec<stand_in::Call>) {
        let mut out = ORIGINAL;
        let at = (&raw mut out) as usize;
        let mut words = Words::default();
        for (i, w) in ORIGINAL.into_iter().enumerate() {
            words.0.insert(at + i * 8, w);
        }
        stand_in::take();
        // SAFETY: the stand-in builders over buffers of this test.
        let hook = unsafe { ChatBarHook::new(words, builders, bar, "Translate".into()) };
        hook.after(&RenderCall {
            view: View::Composer,
            out: at,
            state: 0x4000,
            window: 0,
            cx: 0,
        });
        (out, stand_in::take())
    }

    #[test]
    fn the_button_shows_the_state_by_its_tone() {
        assert_ne!(button(true, "Translate"), button(false, "Translate"));
        assert_eq!(button(true, "Translate").texts(), ["🌐 Translate"]);
        assert_eq!(button(false, "x").presses()[0].key, KEY_AUTO);
    }

    #[test]
    fn a_click_flips_the_switch_and_other_keys_do_nothing() {
        let (state, bar) = switch();
        assert_eq!(bar.press(KEY_AUTO), None, "no composer drawn yet");
        assert!(state.load(Ordering::SeqCst));
        bar.entity.store(7 << 32, Ordering::SeqCst);
        assert_eq!(bar.press(KEY_AUTO), Some(7 << 32));
        assert!(!state.load(Ordering::SeqCst));
        assert_eq!(bar.press(KEY_AUTO + 1), None);
        assert!(!state.load(Ordering::SeqCst));
    }

    #[test]
    fn it_registers_on_the_composer_only() {
        let mut hooks = ViewHooks::new();
        let (_, bar) = switch();
        // SAFETY: stand-in builders, nothing runs the hook.
        unsafe {
            add(
                &mut hooks,
                Words::default(),
                stand_in::BUILDERS,
                bar,
                "Translate".into(),
            )
        };
        assert_eq!(hooks.views(), [View::Composer]);
    }

    #[test]
    fn the_button_is_pinned_over_the_chat_input() {
        let (_, bar) = switch();
        let (out, calls) = draw(stand_in::BUILDERS, bar);
        assert_ne!(out, ORIGINAL, "the chat input was composed");
        let texts: Vec<_> = calls
            .iter()
            .filter_map(|c| match c {
                stand_in::Call::Text { text, .. } => Some(text.clone()),
                _ => None,
            })
            .collect();
        assert_eq!(texts, ["🌐 Translate"]);
    }

    #[test]
    fn without_clicks_the_chat_input_is_left_alone() {
        let (_, bar) = switch();
        let builders = Builders {
            clicks: None,
            ..stand_in::BUILDERS
        };
        let (out, calls) = draw(builders, bar);
        assert_eq!(out, ORIGINAL);
        assert!(calls.is_empty());
    }
}
