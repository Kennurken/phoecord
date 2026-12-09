//! The chat bar (tasks 2.4.11 and 2.3.15), on the view-render wrap of 2.3.10: after
//! `ComposerView`'s render, a row of small buttons is pinned over the chat input, left of the
//! client's own buttons.
//!
//! - Translate's button (2.4.11) shows whether `autoTranslate` is on (accent when on, muted when
//!   off) and a click flips it, as a right click on Vencord's button does. Vencord's left click
//!   opens the plugin's window; here the window is the channel menu's "Translate Settings"
//!   (2.4.10). The state is the built-in plugin's ([`Translations::auto_translate`]); a click
//!   shows the new state at once ([`Translations::expect_auto_translate`]) and delivers the
//!   plugin's channel menu entry `auto_translate` on another thread, which flips the plugin's
//!   `autoTranslate` itself, so the button, `/phoecord autotranslate` and the menu entry share one
//!   switch.
//! - Plugin buttons (2.3.15): the entries plugins declare with `MenuKind::ChatBar`
//!   (`menu = "chat_bar"` in a package's `plugin.toml`), at most [`MAX_BUTTONS`], in chain order,
//!   asked of the [`MenuSink`] every few seconds as the context menus do. A click delivers
//!   `UiEvent::ChatBarAction` to the declaring plugin on a thread of its own. A button whose state
//!   the loader can read (the [`States`] given to [`ChatBar::new`]) is accent when on and muted
//!   when off, and a click shows the flipped state until the plugin's own catches up; any other
//!   button is drawn in the text colour.
//!
//! What a plugin does with the click is its own; changing the draft before send goes through the
//! REST hook (`POST /channels/{id}/messages`), as SilentMessageToggle's flag does.
//!
//! Needs the style functions (to pin and colour) and the click functions; without either nothing
//! is drawn. Translate's button is checked live on 0.1.0.2208: it shows, a click flips
//! `autoTranslate` both ways and the plugin keeps it.
//!
//! [`Translations::auto_translate`]: phoecord_plugins::translate::Translations::auto_translate
//! [`Translations::expect_auto_translate`]: phoecord_plugins::translate::Translations::expect_auto_translate

use crate::found::View;
use crate::hooks::abi::Memory;
use crate::hooks::element::{Builders, Composed, Placement};
use crate::hooks::kit_draw::KitDraw;
use crate::hooks::menu_sink::MenuSink;
use crate::hooks::view_wrap::{RenderCall, ViewHook, ViewHooks};
use crate::ui::kit::{Node, Press, Tone};
use phoecord_core::MenuKind;
use phoecord_transport::menu::MenuClick;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError, RwLock};
use std::time::{Duration, Instant};

/// The click keys of the chat bar: past the modals'.
pub const CHAT_BAR_KEYS: usize = crate::hooks::click::ROUTED_KEYS + (3 << 20);

/// Translate's button's key (less [`CHAT_BAR_KEYS`]).
const KEY_AUTO: usize = 0;

/// The first plugin button's key (less [`CHAT_BAR_KEYS`]); the others follow.
const KEY_PLUGIN: usize = 1;

/// Plugin buttons shown at most: the chat input has room for few next to the client's own.
pub const MAX_BUTTONS: usize = 4;

/// How often the plugin buttons are asked for.
const REFRESH: Duration = Duration::from_secs(3);

/// How long a click's flipped state is shown before the plugin's own is read again.
const SHOWN_FOR: Duration = Duration::from_secs(2);

/// Pixels between the buttons.
const GAP: f32 = 6.0;

/// Over the chat input's right side, left of the client's buttons: a server channel has five
/// (gift, GIF, stickers, emoji, apps), a bot's DM two, and a button placed for the DM covered
/// the server's (measured live on 0.1.0.2208, 2026-12-03). The row grows leftwards from here.
pub const AT: Placement = Placement {
    top: 13.0,
    right: 212.0,
    from_bottom: false,
    from_left: false,
};

/// Translate's button for the state `on`, labelled `label`.
pub fn button(on: bool, label: &str) -> Node {
    Node::button(
        format!("🌐 {label}"),
        tone(Some(on)),
        Press {
            id: "chat-bar-auto-translate".into(),
            key: KEY_AUTO,
        },
    )
}

/// A button's tone: accent when on, muted when off, the text colour when the state is unknown.
fn tone(on: Option<bool>) -> Tone {
    match on {
        Some(true) => Tone::Accent,
        Some(false) => Tone::Muted,
        None => Tone::Text,
    }
}

/// One plugin button.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Button {
    /// The declaring plugin's id.
    pub plugin: String,
    /// Its entry id, as the click event's `entry`.
    pub entry: String,
    /// Its label, already in the user's language.
    pub label: String,
}

/// The `index`th plugin button (of the shown ones), in the state `on`.
pub fn plugin_button(index: usize, b: &Button, on: Option<bool>) -> Node {
    Node::button(
        b.label.clone(),
        tone(on),
        Press {
            id: format!("chat-bar-{}-{}", b.plugin, b.entry),
            key: KEY_PLUGIN + index,
        },
    )
}

/// The whole row: Translate's button (with its state and label) first, then the plugin buttons
/// with theirs, each with its index among the shown ones (a hidden button keeps its index, so the
/// keys stay put); `None` when there is nothing to show.
pub fn row(
    translate: Option<(bool, &str)>,
    buttons: &[(usize, Button, Option<bool>)],
) -> Option<Node> {
    let mut children: Vec<Node> = translate.map(|(on, l)| button(on, l)).into_iter().collect();
    children.extend(
        buttons
            .iter()
            .filter(|(i, _, _)| *i < MAX_BUTTONS)
            .map(|(i, b, on)| plugin_button(*i, b, *on)),
    );
    match children.len() {
        0 => None,
        1 => children.pop(),
        _ => Some(Node::row(GAP, children)),
    }
}

/// The plugin buttons among a sink's menu entries, in order, at most [`MAX_BUTTONS`].
pub fn buttons_of(items: Vec<crate::hooks::menu_sink::Item>) -> Vec<Button> {
    items
        .into_iter()
        .filter(|i| MenuKind::from_name(&i.menu) == Some(MenuKind::ChatBar))
        .take(MAX_BUTTONS)
        .map(|i| Button {
            plugin: i.plugin,
            entry: i.entry,
            label: i.label,
        })
        .collect()
}

/// Translate's switch.
pub struct Translate {
    /// Whether `autoTranslate` is on.
    pub on: Box<dyn Fn() -> bool + Send + Sync>,
    /// Shows the new state and has the plugin flip it; called on the UI thread, so the plugin's
    /// part must go to another thread.
    pub flip: Box<dyn Fn(bool) + Send + Sync>,
}

/// The state of a plugin button the loader can read: `(plugin, entry)` to on or off, `None` for
/// a button without one. Called on the UI thread for every draw, so it must not block.
pub type States = Box<dyn Fn(&str, &str) -> Option<bool> + Send + Sync>;

/// The text of a plugin button the loader can read: `(plugin, entry)` to `None` for its own label,
/// `Some(None)` to hide it, `Some(Some(text))` for that text (QuickReply's "↩ name", 2.3.15).
/// Called on the UI thread for every draw, so it must not block.
pub type Texts = Box<dyn Fn(&str, &str) -> Option<Option<String>> + Send + Sync>;

/// A click's flipped state, shown until the plugin's own catches up.
#[derive(Clone, Copy, Debug)]
struct Shown {
    key: usize,
    on: bool,
    at: Instant,
}

/// What the bar reads and does.
pub struct ChatBar {
    translate: Option<Translate>,
    sink: Option<Arc<dyn MenuSink>>,
    states: States,
    texts: Texts,
    /// The plugin buttons shown, from the last refresh.
    buttons: RwLock<Vec<Button>>,
    shown: Mutex<Option<Shown>>,
    /// The composer's entity, to redraw it after a click (`0` until it is drawn).
    entity: AtomicU64,
}

impl ChatBar {
    /// A bar with Translate's button (when `translate` is set) and the plugin buttons of `sink`
    /// (when set; call [`ChatBar::refresh`] or [`ChatBar::start`] to fill them).
    pub fn new(
        translate: Option<Translate>,
        sink: Option<Arc<dyn MenuSink>>,
        states: States,
    ) -> Arc<ChatBar> {
        ChatBar::with_texts(translate, sink, states, Box::new(|_, _| None))
    }

    /// As [`ChatBar::new`], with the texts of the buttons that change theirs.
    pub fn with_texts(
        translate: Option<Translate>,
        sink: Option<Arc<dyn MenuSink>>,
        states: States,
        texts: Texts,
    ) -> Arc<ChatBar> {
        Arc::new(ChatBar {
            translate,
            sink,
            states,
            texts,
            buttons: RwLock::new(Vec::new()),
            shown: Mutex::new(None),
            entity: AtomicU64::new(0),
        })
    }

    /// Asks the sink for the plugin buttons. May block (IPC): never on the UI thread.
    pub fn refresh(&self) {
        let Some(sink) = &self.sink else { return };
        let buttons = buttons_of(sink.items());
        *self.buttons.write().unwrap_or_else(PoisonError::into_inner) = buttons;
    }

    /// Refreshes the plugin buttons now and every few seconds, on a thread of its own; `false`
    /// when it cannot start (the bar then has Translate's button only).
    pub fn start(self: &Arc<ChatBar>) -> bool {
        if self.sink.is_none() {
            return true;
        }
        let bar = self.clone();
        std::thread::Builder::new()
            .name("phoecord-chat-bar".into())
            .spawn(move || {
                loop {
                    bar.refresh();
                    std::thread::sleep(REFRESH);
                }
            })
            .is_ok()
    }

    /// The state the button of `key` shows: a recent click's, else the plugin's.
    fn state(&self, key: usize, read: Option<bool>) -> Option<bool> {
        let read = read?;
        let shown = *self.shown.lock().unwrap_or_else(PoisonError::into_inner);
        match shown {
            Some(s) if s.key == key && s.at.elapsed() < SHOWN_FOR => Some(s.on),
            _ => Some(read),
        }
    }

    /// The row as it should look now; `None` when there is nothing to show. A frame never waits
    /// for a refresh: with the list being replaced, it shows no plugin buttons.
    pub fn now(&self, label: &str) -> Option<Node> {
        let translate = self.translate.as_ref().map(|t| ((t.on)(), label));
        let buttons: Vec<(usize, Button, Option<bool>)> = match self.buttons.try_read() {
            Ok(list) => list
                .iter()
                .enumerate()
                .filter_map(|(i, b)| {
                    let mut b = b.clone();
                    match (self.texts)(&b.plugin, &b.entry) {
                        Some(None) => return None,
                        Some(Some(text)) => b.label = text,
                        None => {}
                    }
                    let on = self.state(KEY_PLUGIN + i, (self.states)(&b.plugin, &b.entry));
                    Some((i, b, on))
                })
                .collect(),
            Err(_) => Vec::new(),
        };
        row(translate, &buttons)
    }

    /// The click of `key` (less [`CHAT_BAR_KEYS`]); the entity to notify.
    pub fn press(&self, key: usize) -> Option<u64> {
        if key == KEY_AUTO {
            let t = self.translate.as_ref()?;
            (t.flip)(!(t.on)());
        } else {
            let index = key.checked_sub(KEY_PLUGIN)?;
            let button = self
                .buttons
                .read()
                .unwrap_or_else(PoisonError::into_inner)
                .get(index)?
                .clone();
            let sink = self.sink.clone()?;
            if let Some(on) = self.state(key, (self.states)(&button.plugin, &button.entry)) {
                *self.shown.lock().unwrap_or_else(PoisonError::into_inner) = Some(Shown {
                    key,
                    on: !on,
                    at: Instant::now(),
                });
            }
            // The plugin may take its time (kv store, IPC): never on the UI thread.
            let _ = std::thread::Builder::new()
                .name("phoecord-chat-bar-click".into())
                .spawn(move || sink.click(&button.plugin, &button.entry, MenuClick::ChatBar));
        }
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
            // The plugin may open a window from its own thread or from the proxy.
            // SAFETY: as above.
            unsafe { crate::hooks::modal::watch(0) };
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
        let Some(node) = self.bar.now(&self.label) else {
            return;
        };
        let kit = KitDraw {
            builders: &self.builders,
            key_base: CHAT_BAR_KEYS,
        };
        // SAFETY: what `new` requires of the builders and of when this runs.
        let Some(pinned) = (unsafe { kit.draw(&node) }) else {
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
    use crate::hooks::menu_sink::Item;
    use std::collections::HashMap;
    use std::sync::atomic::AtomicBool;
    use std::sync::mpsc;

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

    /// Hands out fixed entries and reports each click.
    struct Sink {
        items: Vec<Item>,
        clicks: Mutex<mpsc::Sender<(String, String, MenuClick)>>,
    }
    impl MenuSink for Sink {
        fn items(&self) -> Vec<Item> {
            self.items.clone()
        }
        fn click(&self, plugin: &str, entry: &str, click: MenuClick) {
            let _ = self
                .clicks
                .lock()
                .unwrap()
                .send((plugin.into(), entry.into(), click));
        }
    }

    fn item(plugin: &str, entry: &str, label: &str, menu: &str) -> Item {
        Item {
            plugin: plugin.into(),
            entry: entry.into(),
            label: label.into(),
            menu: menu.into(),
        }
    }

    fn switch() -> (Arc<AtomicBool>, Translate) {
        let state = Arc::new(AtomicBool::new(false));
        let (read, write) = (state.clone(), state.clone());
        let t = Translate {
            on: Box::new(move || read.load(Ordering::SeqCst)),
            flip: Box::new(move |on| write.store(on, Ordering::SeqCst)),
        };
        (state, t)
    }

    fn no_states() -> States {
        Box::new(|_, _| None)
    }

    /// A bar over a sink with `items`, its plugin state read from `silent` for
    /// `("silent", "toggle")`; the clicks come out of the receiver.
    fn plugin_bar(
        items: Vec<Item>,
        silent: Arc<AtomicBool>,
    ) -> (Arc<ChatBar>, mpsc::Receiver<(String, String, MenuClick)>) {
        let (tx, rx) = mpsc::channel();
        let sink: Arc<dyn MenuSink> = Arc::new(Sink {
            items,
            clicks: Mutex::new(tx),
        });
        let states: States = Box::new(move |p, e| {
            (p == "silent" && e == "toggle").then(|| silent.load(Ordering::SeqCst))
        });
        let bar = ChatBar::new(None, Some(sink), states);
        bar.refresh();
        (bar, rx)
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

    fn texts(calls: &[stand_in::Call]) -> Vec<String> {
        calls
            .iter()
            .filter_map(|c| match c {
                stand_in::Call::Text { text, .. } => Some(text.clone()),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn the_button_shows_the_state_by_its_tone() {
        assert_ne!(button(true, "Translate"), button(false, "Translate"));
        assert_eq!(button(true, "Translate").texts(), ["🌐 Translate"]);
        assert_eq!(button(false, "x").presses()[0].key, KEY_AUTO);
        assert_eq!(tone(Some(true)), Tone::Accent);
        assert_eq!(tone(Some(false)), Tone::Muted);
        assert_eq!(tone(None), Tone::Text);
    }

    #[test]
    fn a_click_flips_the_switch_and_other_keys_do_nothing() {
        let (state, t) = switch();
        let bar = ChatBar::new(Some(t), None, no_states());
        assert_eq!(bar.press(KEY_AUTO), None, "no composer drawn yet");
        assert!(state.load(Ordering::SeqCst));
        bar.entity.store(7 << 32, Ordering::SeqCst);
        assert_eq!(bar.press(KEY_AUTO), Some(7 << 32));
        assert!(!state.load(Ordering::SeqCst));
        assert_eq!(bar.press(KEY_PLUGIN), None, "no plugin buttons");
        assert!(!state.load(Ordering::SeqCst));
    }

    #[test]
    fn only_chat_bar_entries_become_buttons_and_only_a_few() {
        let mut items = vec![
            item("a", "copy", "Copy", "message"),
            item("silent", "toggle", "🔕 Silent", "chat_bar"),
            item("b", "x", "X", "user"),
        ];
        items.extend((0..10).map(|i| item("many", &i.to_string(), "M", "chat_bar")));
        let buttons = buttons_of(items);
        assert_eq!(buttons.len(), MAX_BUTTONS);
        assert_eq!(
            buttons[0],
            Button {
                plugin: "silent".into(),
                entry: "toggle".into(),
                label: "🔕 Silent".into(),
            }
        );
        assert!(buttons[1..].iter().all(|b| b.plugin == "many"));
    }

    #[test]
    fn the_row_puts_translate_first_and_keys_the_plugin_buttons_in_order() {
        assert_eq!(row(None, &[]), None);
        let b = |e: &str| Button {
            plugin: "p".into(),
            entry: e.into(),
            label: e.to_uppercase(),
        };
        let one = row(None, &[(0, b("x"), None)]).unwrap();
        assert_eq!(one.texts(), ["X"], "a single button is not wrapped");
        let all = row(
            Some((true, "Translate")),
            &[(0, b("x"), Some(true)), (1, b("y"), None)],
        )
        .unwrap();
        assert_eq!(all.texts(), ["🌐 Translate", "X", "Y"]);
        let keys: Vec<usize> = all.presses().iter().map(|p| p.key).collect();
        assert_eq!(keys, [KEY_AUTO, KEY_PLUGIN, KEY_PLUGIN + 1]);
        // A hidden first button: the second keeps its key.
        let second = row(None, &[(1, b("y"), None)]).unwrap();
        let keys: Vec<usize> = second.presses().iter().map(|p| p.key).collect();
        assert_eq!(keys, [KEY_PLUGIN + 1]);
    }

    #[test]
    fn a_button_can_be_hidden_or_relabelled_by_its_text() {
        let (tx, _rx) = mpsc::channel();
        let sink: Arc<dyn MenuSink> = Arc::new(Sink {
            items: vec![
                item("reply", "cancel", "Cancel", "chat_bar"),
                item("other", "go", "Go", "chat_bar"),
            ],
            clicks: Mutex::new(tx),
        });
        let shown = Arc::new(Mutex::new(None::<String>));
        let read = shown.clone();
        let texts: Texts =
            Box::new(move |p, _| (p == "reply").then(|| read.lock().unwrap().clone()));
        let bar = ChatBar::with_texts(None, Some(sink), no_states(), texts);
        bar.refresh();
        assert_eq!(bar.now("T").unwrap().texts(), ["Go"], "hidden");
        let keys: Vec<usize> = bar
            .now("T")
            .unwrap()
            .presses()
            .iter()
            .map(|p| p.key)
            .collect();
        assert_eq!(keys, [KEY_PLUGIN + 1], "Go keeps its key");
        *shown.lock().unwrap() = Some("↩ ann".into());
        assert_eq!(bar.now("T").unwrap().texts(), ["↩ ann", "Go"]);
    }

    #[test]
    fn a_plugin_click_goes_to_its_plugin_and_shows_the_flip_at_once() {
        let silent = Arc::new(AtomicBool::new(false));
        let (bar, clicks) = plugin_bar(
            vec![
                item("silent", "toggle", "🔕 Silent", "chat_bar"),
                item("other", "go", "Go", "chat_bar"),
            ],
            silent.clone(),
        );
        let before = bar.now("Translate").unwrap();
        assert_eq!(before.texts(), ["🔕 Silent", "Go"], "no Translate button");
        assert_eq!(bar.state(KEY_PLUGIN, Some(false)), Some(false));

        bar.entity.store(9, Ordering::SeqCst);
        assert_eq!(bar.press(KEY_PLUGIN), Some(9));
        let got = clicks.recv_timeout(Duration::from_secs(5)).unwrap();
        assert_eq!(got, ("silent".into(), "toggle".into(), MenuClick::ChatBar));
        // The plugin has not flipped its state yet: the button shows the flip anyway.
        assert_eq!(bar.state(KEY_PLUGIN, Some(false)), Some(true));
        assert_ne!(bar.now("Translate").unwrap(), before);

        // A button without a readable state is clicked through and keeps the text colour.
        assert_eq!(bar.press(KEY_PLUGIN + 1), Some(9));
        let got = clicks.recv_timeout(Duration::from_secs(5)).unwrap();
        assert_eq!(got, ("other".into(), "go".into(), MenuClick::ChatBar));
        assert_eq!(bar.state(KEY_PLUGIN + 1, None), None);
        // A key past the buttons does nothing.
        assert_eq!(bar.press(KEY_PLUGIN + 2), None);
        assert!(clicks.recv_timeout(Duration::from_millis(100)).is_err());
    }

    #[test]
    fn it_registers_on_the_composer_only() {
        let mut hooks = ViewHooks::new();
        let (_, t) = switch();
        let bar = ChatBar::new(Some(t), None, no_states());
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
    fn the_buttons_are_pinned_over_the_chat_input() {
        let (_, t) = switch();
        let bar = ChatBar::new(Some(t), None, no_states());
        let (out, calls) = draw(stand_in::BUILDERS, bar);
        assert_ne!(out, ORIGINAL, "the chat input was composed");
        assert_eq!(texts(&calls), ["🌐 Translate"]);

        let (bar, _clicks) = plugin_bar(
            vec![item("silent", "toggle", "🔕 Silent", "chat_bar")],
            Arc::new(AtomicBool::new(true)),
        );
        let (out, calls) = draw(stand_in::BUILDERS, bar);
        assert_ne!(out, ORIGINAL);
        assert_eq!(texts(&calls), ["🔕 Silent"]);
    }

    #[test]
    fn with_nothing_to_show_or_without_clicks_the_chat_input_is_left_alone() {
        let (out, calls) = draw(stand_in::BUILDERS, ChatBar::new(None, None, no_states()));
        assert_eq!(out, ORIGINAL);
        assert!(calls.is_empty());

        let (_, t) = switch();
        let builders = Builders {
            clicks: None,
            ..stand_in::BUILDERS
        };
        let (out, calls) = draw(builders, ChatBar::new(Some(t), None, no_states()));
        assert_eq!(out, ORIGINAL);
        assert!(calls.is_empty());
    }
}
