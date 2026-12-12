//! The chat bar (tasks 2.4.11 and 2.3.15), on the view-render wrap of 2.3.10: a row of small
//! buttons over the chat input, left of the client's own buttons.
//!
//! Where: after the render of the client's button row (gift, GIF, stickers, emoji, apps;
//! [`View::ComposerButtons`], found structurally on Discord 2.0.x) the row is put in a `div` with
//! the bar pinned at its left edge ([`Builders::beside`]), so the bar follows the client's buttons:
//! on the input's first line when the text wraps, below a "Replying to" bar or an attachment row.
//! Where that render is not hooked (0.1.0.x, or its locator misses), the bar is pinned over
//! `ComposerView`'s element at [`placement`], counted from the composer's bottom: right with a
//! reply bar, over the text when it wraps. `ComposerView`'s render also gives the entity to redraw.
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
use crate::hooks::element::{Builders, Child, Composed, Placement};
use crate::hooks::hover_card::{self, Tip};
use crate::hooks::kit_draw::KitDraw;
use crate::hooks::menu_sink::MenuSink;
use crate::hooks::view_wrap::{RenderCall, ViewHook, ViewHooks};
use crate::ui::chat_buttons::{self, ChatButton};
use crate::ui::kit::{ICON_BUTTON, Node, Press, Tone};
use phoecord_core::MenuKind;
use phoecord_transport::menu::MenuClick;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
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

/// How long a click's flipped state is shown before the plugin's own is read again: longer than
/// [`REFRESH`], which brings the state of a plugin that runs in the proxy.
const SHOWN_FOR: Duration = Duration::from_secs(4);

/// The entity of the composer drawn last; 0 before.
static COMPOSER: AtomicU64 = AtomicU64::new(0);

/// Renders the chat bar's view again, after a button was switched on or off elsewhere: the
/// client keeps the composer as drawn until something in it changes.
///
/// # Safety
/// `app` is the client's `&mut App`, on its UI thread, and no draw is running.
pub unsafe fn redraw(app: usize) {
    let entity = COMPOSER.load(Ordering::Acquire);
    if entity != 0 && app != 0 {
        // SAFETY: the caller's contract; an id the client gave the composer's render.
        unsafe { crate::hooks::frames::notify(app, entity) };
    }
}

/// Translate's button as "Manage plugin UI elements" knows it.
const TRANSLATE: (&str, &str) = ("translate", "auto");

/// Pixels between the buttons.
const GAP: f32 = 6.0;

/// The bell's tooltip.
const TIP_WIDTH: f32 = 176.0;

/// HideComposerButtons left the gift button out: the buttons move into its slot.
pub static GIFT_HIDDEN: AtomicBool = AtomicBool::new(false);

/// One of the client's input buttons: the width of its slot.
const SLOT: f32 = 32.0;

/// Where the plugin buttons go when the client's button row is not hooked ([`ROW_WRAPPED`]): over
/// the chat input's right side, next to the client's own (gift, GIF, stickers, emoji, apps;
/// measured live on 0.1.0.2498, 2026-12-09). The row grows leftwards from here. Counted from the
/// composer's bottom edge: a "Replying to" bar (or an attachment row) grows the composer upwards,
/// and counted from the top the buttons sat on it; text of several lines still puts them over it.
pub fn placement(gift_hidden: bool) -> Placement {
    Placement {
        top: BOTTOM,
        right: 172.0 - if gift_hidden { SLOT } else { 0.0 },
        from_bottom: true,
        from_left: false,
    }
}

/// The buttons' bottom edge above the composer's (measured live on Stable 2.0.101321: the
/// client's own input buttons sit 14 px above it, with or without a "Replying to" bar).
const BOTTOM: f32 = 14.0;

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

/// SilentMessageToggle's plugin id: its button is an icon, as in Vencord.
const SILENT: &str = "silent_message_toggle";
/// FakeDeafen's plugin id: an icon too, filled red while on.
const DEAFEN: &str = "fake_deafen";
/// The client's own input icons' colour, and the red of a silent send.
const ICON_GREY: u32 = 0x00b5_bac1;
const ICON_RED: u32 = 0x00f2_3f43;

/// The `index`th plugin button (of the shown ones), in the state `on`.
pub fn plugin_button(index: usize, b: &Button, on: Option<bool>) -> Node {
    let press = Press {
        id: format!("chat-bar-{}-{}", b.plugin, b.entry),
        key: KEY_PLUGIN + index,
    };
    if b.plugin == DEAFEN {
        let surface = if on == Some(true) {
            crate::ui::kit::Surface::IconSwitch(Tone::Danger)
        } else {
            crate::ui::kit::Surface::IconButton
        };
        let glyph = Node::text("\u{1F576}", Tone::Text, crate::ui::kit::Size::Body);
        return Node::stack(crate::ui::kit::Axis::Row, 0.0, vec![glyph])
            .surface(surface)
            .press(press);
    }
    if b.plugin != SILENT {
        return Node::button(b.label.clone(), tone(on), press);
    }
    let silent = on == Some(true);
    let icon = Node::Icon {
        path: if silent {
            "icons/BellSlash.svg"
        } else {
            "icons/Bell.svg"
        },
        size: 18.0,
        color: if silent { ICON_RED } else { ICON_GREY },
        // Never the plugin's label: without the client's icons it is still a lone bell.
        text: if silent { "\u{1F515}" } else { "\u{1F514}" }.into(),
    };
    Node::stack(crate::ui::kit::Axis::Row, 0.0, vec![icon])
        .surface(crate::ui::kit::Surface::IconButton)
        .press(press)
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
            .take(MAX_BUTTONS)
            .map(|(i, b, on)| plugin_button(*i, b, *on)),
    );
    match children.len() {
        0 => None,
        1 => children.pop(),
        _ => Some(Node::row(GAP, children)),
    }
}

/// The plugin buttons among a sink's menu entries, in order. [`row`] shows [`MAX_BUTTONS`] of
/// those not switched off.
pub fn buttons_of(items: Vec<crate::hooks::menu_sink::Item>) -> Vec<Button> {
    items
        .into_iter()
        .filter(|i| MenuKind::from_name(&i.menu) == Some(MenuKind::ChatBar))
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

/// An icon button of the bar, drawn on its own with a tooltip.
pub struct Icon {
    pub node: Node,
    /// `None` for the bell, whose tooltips the hook holds.
    pub tip: Option<String>,
    pub on: bool,
}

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
        let Some(items) = sink.try_items() else {
            return;
        };
        let buttons = buttons_of(items);
        let translate = self.translate.as_ref().map(|_| ChatButton {
            id: chat_buttons::id(TRANSLATE.0, TRANSLATE.1),
            label: "🌐 Translate".into(),
        });
        chat_buttons::offer(
            translate
                .into_iter()
                .chain(buttons.iter().map(|b| ChatButton {
                    id: chat_buttons::id(&b.plugin, &b.entry),
                    label: b.label.clone(),
                }))
                .collect(),
        );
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
        row(self.translate_now(label), &self.buttons_now())
    }

    fn translate_now<'a>(&self, label: &'a str) -> Option<(bool, &'a str)> {
        self.translate
            .as_ref()
            .filter(|_| !chat_buttons::hidden(&chat_buttons::id(TRANSLATE.0, TRANSLATE.1)))
            .map(|t| ((t.on)(), label))
    }

    /// [`ChatBar::now`] with the icon buttons apart, as they stand next to the client's icons and
    /// have tooltips: each as `(plugin button, its label, on)`, then the row of the others.
    pub fn split(&self, label: &str) -> (Vec<Icon>, Option<Node>) {
        let (mut icons, rest): (Vec<_>, Vec<_>) = self
            .buttons_now()
            .into_iter()
            .partition(|(i, b, _)| (b.plugin == SILENT || b.plugin == DEAFEN) && *i < MAX_BUTTONS);
        // The bell stays nearest the client's icons.
        icons.sort_by_key(|(_, b, _)| b.plugin != SILENT);
        let icons = icons
            .into_iter()
            .map(|(i, b, on)| Icon {
                node: plugin_button(i, &b, on),
                // The bell's own label is not a tooltip; the hook has its two.
                tip: (b.plugin != SILENT).then_some(b.label),
                on: on == Some(true),
            })
            .collect();
        (icons, row(self.translate_now(label), &rest))
    }

    fn buttons_now(&self) -> Vec<(usize, Button, Option<bool>)> {
        match self.buttons.try_read() {
            Ok(list) => list
                .iter()
                .enumerate()
                .filter_map(|(i, b)| {
                    if chat_buttons::hidden(&chat_buttons::id(&b.plugin, &b.entry)) {
                        return None;
                    }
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
        }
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
            crate::log::Logger::from_env().log(&format!(
                "chat bar: click {} {}",
                button.plugin, button.entry
            ));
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
/// An element that goes first in the bar's row, left of its buttons (the character counter's
/// count), built anew each draw; `None` when there is nothing to show.
pub type Lead = Arc<dyn Fn() -> Option<Child> + Send + Sync>;

static LEAD: Mutex<Option<Lead>> = Mutex::new(None);

/// Set by the bar's row hook when the lead element went into its row: whoever made it need not
/// draw it (and clears the flag).
pub static LEAD_TAKEN: AtomicBool = AtomicBool::new(false);

/// Sets the element that goes first in the bar's row.
pub fn set_lead(lead: Lead) {
    if let Ok(mut slot) = LEAD.lock() {
        *slot = Some(lead);
    }
}

pub struct ChatBarHook<M> {
    memory: M,
    builders: Builders,
    bar: Arc<ChatBar>,
    label: String,
    /// The bell's tooltip while a send is not silent, and while it is.
    tips: [String; 2],
    /// The lead element of this hook, else [`set_lead`]'s.
    lead: Option<Lead>,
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
            tips: Default::default(),
            lead: None,
        }
    }

    /// With the element that goes first in the row ([`Lead`]).
    pub fn with_lead(mut self, lead: Lead) -> Self {
        self.lead = Some(lead);
        self
    }

    /// With the bell's tooltips: "enable" and "disable".
    pub fn with_tips(mut self, tips: [String; 2]) -> Self {
        self.tips = tips;
        self
    }

    /// The bar's elements from left to right: the row of the text buttons, then the icons with
    /// their tooltips, the bell last (nearest the client's icons).
    ///
    /// # Safety
    /// As [`ViewHook::after`] of this hook; each element is to be used once.
    unsafe fn elements(&self) -> Vec<Child> {
        let kit = KitDraw {
            builders: &self.builders,
            key_base: CHAT_BAR_KEYS,
        };
        let (icons, rest) = self.bar.split(&self.label);
        let mut elements = Vec::with_capacity(icons.len() + 1);
        // SAFETY: forwarded from the caller's contract.
        if let Some(element) = rest.and_then(|node| unsafe { kit.draw(&node) }) {
            elements.push(element);
        }
        for icon in icons.into_iter().rev() {
            // SAFETY: as above.
            let Some(element) = (unsafe { kit.draw(&icon.node) }) else {
                continue;
            };
            let tip = icon
                .tip
                .as_deref()
                .unwrap_or(&self.tips[usize::from(icon.on)]);
            // SAFETY: as above; the element is used once.
            elements.push(unsafe {
                hover_card::tipped(
                    &self.builders,
                    &self.memory,
                    element,
                    &Tip {
                        group: "phoecord-chat-bar-tip",
                        text: tip,
                        width: TIP_WIDTH,
                        top: -34.0,
                    },
                )
            });
        }
        elements
    }

    /// Pins the bar's elements over the composer at `at`, one by one from the right: the bell
    /// nearest the client's icons, the rest left of it. The fallback when the client's button
    /// row is not hooked ([`ROW_WRAPPED`]).
    ///
    /// # Safety
    /// As [`ViewHook::after`] of this hook.
    unsafe fn pin(&self, out: usize, at: Placement) {
        let mut at = at;
        // SAFETY: forwarded from the caller's contract.
        for element in unsafe { self.elements() }.into_iter().rev() {
            // SAFETY: as above; each element is used once.
            unsafe { self.pin_one(out, element, at) };
            at.right += ICON_BUTTON + GAP;
        }
    }

    /// Puts the bar's elements in a row just left of the client's button row at `out`, so they
    /// follow it: on the input's first line however many lines the text has, below a "Replying
    /// to" bar or an attachment row.
    ///
    /// # Safety
    /// As [`ViewHook::after`] of this hook, `out` being the button row's render's.
    unsafe fn beside(&self, out: usize) {
        // SAFETY: forwarded from the caller's contract.
        let mut elements = unsafe { self.elements() };
        // The counter's count goes first, in this row: a second row beside the client's would
        // lie over this one, both ending at the client row's left edge.
        let lead = self
            .lead
            .clone()
            .or_else(|| LEAD.lock().ok().and_then(|l| l.clone()))
            .and_then(|make| make());
        let led = lead.is_some();
        if let Some(lead) = lead {
            elements.insert(0, lead);
        }
        // SAFETY: as above. A refusal leaves the client's row as it drew it.
        let placed = unsafe { self.builders.beside(&self.memory, out, &elements, GAP) };
        if led && matches!(placed, Ok(true)) {
            LEAD_TAKEN.store(true, Ordering::Release);
        }
    }

    /// # Safety
    /// As [`ViewHook::after`] of this hook; `element` is used here only.
    unsafe fn pin_one(&self, out: usize, element: Child, at: Placement) {
        let children = [element];
        let composed = Composed {
            pinned: Some((&children, at)),
            ..Composed::default()
        };
        // SAFETY: the caller's contract. A refusal leaves the chat input as the client drew it.
        let _ = unsafe { self.builders.compose(&self.memory, out, &composed) };
    }
}

impl<M: Memory + Send + Sync + 'static> ViewHook for ChatBarHook<M> {
    fn after(&self, call: &RenderCall) {
        if self.builders.clicks.is_none() {
            return;
        }
        match call.view {
            // The row's render takes no app where a view's does: the composer's gives the entity.
            View::ComposerButtons => {
                // SAFETY: what `new` requires of the builders and of when this runs.
                unsafe { self.beside(call.out) };
            }
            _ => {
                if let Some(entity) = crate::hooks::frames::entity_of(&self.memory, call.cx) {
                    self.bar.entity.store(entity, Ordering::Release);
                    COMPOSER.store(entity, Ordering::Release);
                }
                if ROW_WRAPPED.load(Ordering::Acquire) {
                    return;
                }
                let at = placement(GIFT_HIDDEN.load(Ordering::Relaxed));
                // SAFETY: what `new` requires of the builders and of when this runs.
                unsafe { self.pin(call.out, at) };
            }
        }
    }
}

/// Set once the client's button row's render is wrapped ([`View::ComposerButtons`]): the bar
/// is then drawn beside that row, and no longer pinned over the composer.
pub static ROW_WRAPPED: AtomicBool = AtomicBool::new(false);

/// Registers the surface on [`View::Composer`] (the composer's entity, and the bar pinned over
/// it while the button row is not wrapped) and on [`View::ComposerButtons`] (the bar beside the
/// client's buttons). Whoever prepares the wraps sets [`ROW_WRAPPED`] when the second is on.
///
/// # Safety
/// As [`ChatBarHook::new`], for each of the two renders.
pub unsafe fn add<M: Memory + Clone + Send + Sync + 'static>(
    hooks: &mut ViewHooks,
    memory: M,
    builders: Builders,
    bar: Arc<ChatBar>,
    label: String,
    tips: [String; 2],
) {
    // SAFETY: forwarded from the caller's contract.
    let row = unsafe { ChatBarHook::new(memory.clone(), builders, bar.clone(), label.clone()) }
        .with_tips(tips.clone());
    // SAFETY: as above.
    let hook = unsafe { ChatBarHook::new(memory, builders, bar, label) }.with_tips(tips);
    hooks.add(View::Composer, hook);
    hooks.add(View::ComposerButtons, row);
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

    #[derive(Clone, Default)]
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
            icon: None,
        }
    }

    #[test]
    fn a_button_switched_off_leaves_the_row_and_the_rest_move_up() {
        let items = (0..=MAX_BUTTONS)
            .map(|i| item("hides", &format!("e{i}"), &format!("L{i}"), "chat_bar"))
            .collect();
        let (bar, _rx) = plugin_bar(items, Arc::default());
        let shows = |label: &str| format!("{:?}", bar.now("t")).contains(&format!("\"{label}\""));
        assert!(shows("L0") && !shows(&format!("L{MAX_BUTTONS}")));
        chat_buttons::hide([chat_buttons::id("hides", "e0")].into());
        assert!(!shows("L0") && shows(&format!("L{MAX_BUTTONS}")));
        // The silent bell, drawn apart, is switched off the same way. One test, as the list of
        // switched-off buttons is the process's own.
        let items = vec![item(SILENT, "toggle", "Silent", "chat_bar")];
        let (silent, _rx) = plugin_bar(items, Arc::default());
        assert_eq!(silent.split("t").0.len(), 1);
        chat_buttons::hide([chat_buttons::id(SILENT, "toggle")].into());
        assert!(silent.split("t").0.is_empty());
        let items = vec![item(DEAFEN, "toggle", "Deafen", "chat_bar")];
        let (deafen, _rx) = plugin_bar(items, Arc::default());
        assert_eq!(deafen.split("t").0.len(), 1);
        chat_buttons::hide(["fake_deafen/toggle".to_string()].into());
        assert!(deafen.split("t").0.is_empty());
        chat_buttons::hide(Default::default());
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
        draw_on(View::Composer, builders, bar)
    }

    fn draw_on(
        view: View,
        builders: Builders,
        bar: Arc<ChatBar>,
    ) -> ([u64; 4], Vec<stand_in::Call>) {
        draw_on_with(view, builders, bar, None)
    }

    fn draw_on_with(
        view: View,
        builders: Builders,
        bar: Arc<ChatBar>,
        lead: Option<Lead>,
    ) -> ([u64; 4], Vec<stand_in::Call>) {
        let mut out = ORIGINAL;
        let at = (&raw mut out) as usize;
        let mut words = Words::default();
        for (i, w) in ORIGINAL.into_iter().enumerate() {
            words.0.insert(at + i * 8, w);
        }
        stand_in::take();
        // SAFETY: the stand-in builders over buffers of this test.
        let mut hook = unsafe { ChatBarHook::new(words, builders, bar, "Translate".into()) };
        if let Some(lead) = lead {
            hook = hook.with_lead(lead);
        }
        hook.after(&RenderCall {
            view,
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
        // All of them: the row shows the first few of those not switched off.
        assert_eq!(buttons.len(), 11);
        let numbered: Vec<_> = buttons
            .iter()
            .cloned()
            .enumerate()
            .map(|(i, b)| (i, b, None))
            .collect();
        let Some(Node::Box(stack)) = row(None, &numbered) else {
            panic!("a row");
        };
        assert_eq!(stack.children.len(), MAX_BUTTONS);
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
    fn it_registers_on_the_composer_and_its_button_row_only() {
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
                Default::default(),
            )
        };
        assert_eq!(hooks.views(), [View::Composer, View::ComposerButtons]);
    }

    #[test]
    fn on_the_button_row_the_bar_sits_left_of_the_clients_buttons_bell_last() {
        let (bar, _clicks) = plugin_bar(
            vec![
                item(SILENT, "toggle", "Silent", "chat_bar"),
                item("other", "go", "Go", "chat_bar"),
            ],
            Arc::new(AtomicBool::new(false)),
        );
        stand_in::take_looks();
        let (out, calls) = draw_on(View::ComposerButtons, stand_in::BUILDERS, bar);
        assert_ne!(out, ORIGINAL, "the row was wrapped");
        let looks = stand_in::take_looks();
        let beside = looks
            .iter()
            .filter(|l| l.layout.right == (crate::hooks::element::RELATIVE, 1.0))
            .count();
        assert_eq!(
            beside, 1,
            "one row, its right edge on the client row's left one"
        );
        // The text button comes first, the bell last: nearest the client's icons.
        let order = texts(&calls);
        let go = order.iter().position(|t| t == "Go").expect("Go drawn");
        let bell = order
            .iter()
            .position(|t| t == "\u{1F514}")
            .expect("the bell");
        assert!(go < bell, "{order:?}");
        // The client's row is the root's first child, and it keeps its words.
        assert!(
            calls
                .iter()
                .any(|c| matches!(c, stand_in::Call::Push { child, .. } if *child == ORIGINAL)),
            "{calls:?}"
        );
    }

    #[test]
    fn a_lead_element_goes_first_in_the_same_row_left_of_the_bar() {
        let (bar, _clicks) = plugin_bar(
            vec![item("other", "go", "Go", "chat_bar")],
            Arc::new(AtomicBool::new(false)),
        );
        LEAD_TAKEN.store(false, Ordering::Release);
        stand_in::take_looks();
        let lead: Lead = Arc::new(|| Some(Child::Text("17/4000")));
        let (_, calls) = draw_on_with(View::ComposerButtons, stand_in::BUILDERS, bar, Some(lead));
        // The row's children, in the order they were pushed: the count's text first.
        // A text element: its tag and its length (7 bytes).
        let pushes: Vec<(usize, [u64; 4])> = calls
            .iter()
            .filter_map(|c| match c {
                stand_in::Call::Push { children, child } => Some((*children, *child)),
                _ => None,
            })
            .collect();
        let at = pushes
            .iter()
            .position(|(_, child)| child[0] == 126 && child[2] == 7)
            .expect("the count is a child");
        let row = pushes[at].0;
        let siblings = pushes.iter().filter(|(c, _)| *c == row).count();
        assert!(siblings >= 2, "the bar is in the same row: {pushes:?}");
        assert_eq!(
            pushes.iter().position(|(c, _)| *c == row),
            Some(at),
            "the count is the row's first child: {pushes:?}"
        );
        assert!(LEAD_TAKEN.swap(false, Ordering::AcqRel));
        let rows = stand_in::take_looks()
            .iter()
            .filter(|l| l.layout.right == (crate::hooks::element::RELATIVE, 1.0))
            .count();
        assert_eq!(rows, 1, "one row, not two over each other");
    }

    #[test]
    fn on_the_button_row_with_nothing_to_show_the_row_is_left_alone() {
        let (out, calls) = draw_on(
            View::ComposerButtons,
            stand_in::BUILDERS,
            ChatBar::new(None, None, no_states()),
        );
        assert_eq!(out, ORIGINAL);
        assert!(calls.is_empty());
    }

    #[test]
    fn the_fallback_placement_counts_from_the_composers_bottom() {
        let at = placement(false);
        assert!(at.from_bottom && !at.from_left);
        assert_eq!(placement(true).right, at.right - SLOT);
    }

    #[test]
    fn the_silent_toggle_is_a_bell_apart_without_its_label() {
        let (bar, _clicks) = plugin_bar(
            vec![
                item(SILENT, "toggle", "Silent", "chat_bar"),
                item("silent", "toggle", "Other", "chat_bar"),
            ],
            Arc::new(AtomicBool::new(false)),
        );
        let (bell, rest) = bar.split("Translate");
        let [
            Icon {
                node: bell,
                tip: None,
                on: false,
            },
        ] = &bell[..]
        else {
            panic!("the bell");
        };
        assert!(rest.is_some());
        let shown = format!("{bell:?}");
        assert!(shown.contains("icons/Bell.svg"), "{shown}");
        assert!(!shown.contains("Silent\""), "{shown}");
    }

    #[test]
    fn fake_deafen_is_an_icon_with_its_label_as_tooltip_red_only_while_on() {
        for on in [false, true] {
            let button = Button {
                plugin: DEAFEN.into(),
                entry: "toggle".into(),
                label: "Turn it".into(),
            };
            let shown = format!("{:?}", plugin_button(0, &button, Some(on)));
            assert!(!shown.contains("Turn it"), "{shown}");
            assert_eq!(shown.contains("Danger"), on, "{shown}");
        }
        let (bar, _clicks) = plugin_bar(
            vec![item(DEAFEN, "toggle", "Turn it", "chat_bar")],
            Arc::new(AtomicBool::new(false)),
        );
        let (icons, rest) = bar.split("Translate");
        assert_eq!(icons[0].tip.as_deref(), Some("Turn it"));
        assert!(rest.is_none(), "it is not in the row too");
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
