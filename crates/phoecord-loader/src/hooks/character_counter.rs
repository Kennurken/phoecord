//! CharacterCounter (task P.29; Vencord: CharacterCounter): after `ComposerView`'s render, a small
//! muted "152/2000" pinned over the render's root at the chat input's bottom right
//! ([`Builders::overlay`]), coloured as the count nears the limit.
//!
//! The text is the composer's own field, found by [`ComposerField`] (an entity inside the view,
//! checked against a field this client made) and read as the loader's own text fields are. The
//! limit is the tier's ([`phoecord_plugins::character_counter::limit_for`]).
//!
//! The count is drawn as pieces of fixed strings (one per digit and the slash) in a flex row,
//! like the call timer's time, because a text element's string is never freed. Each render asks
//! for the next one a third of a second on ([`Frames::request_in`]), so the count follows typing
//! even when the client does not redraw the composer for every key. Without the style layout the
//! pieces would stack, so then nothing is drawn.
//!
//! Off for the rest of the run, with its reason in the log, when a target is missing: the
//! builders, the text field's functions, or an entity in `ComposerView` that can be told from the
//! rest (the first render of a composer says which).

use crate::hooks::abi::Memory;
use crate::hooks::composer_probe::{ComposerDump, ComposerProbe, ComposerTargeted};
use crate::hooks::element::{Block, Builders, Child, ElementError, Placement, holds_element};
use crate::hooks::frames::{Frames, has_come, now_ms};
use crate::hooks::guard::LogFn;
use crate::hooks::input::{ComposerField, Inputs};
use crate::hooks::input_handler::HandlerReader;
use crate::hooks::style::{Align, Direction, Edges, Hsla, Length, Style};
use crate::hooks::view_wrap::{RenderCall, ViewHook};
use phoecord_plugins::character_counter::{Counter, Tone};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// How soon the composer is asked to render again.
const REFRESH: Duration = Duration::from_millis(300);

/// Where the count is pinned over the composer when the client's button row is not hooked (the
/// row draws it otherwise): left of the client's first button, vertically centred on the row. The
/// client's own buttons are 32 px slots whose bottom edge is 14 px above the composer's, the first
/// 172 px from the right (the gift button's slot is not there when it is hidden); the text is
/// about 12 px high. Measured live on Stable 2.0.101321 (see `chat_bar::placement`).
fn at() -> Placement {
    let gift_hidden = crate::hooks::chat_bar::GIFT_HIDDEN.load(Ordering::Relaxed);
    Placement {
        top: 14.0 + (32.0 - 12.0) / 2.0,
        right: 172.0 + 8.0 - if gift_hidden { 32.0 } else { 0.0 },
        from_bottom: true,
        from_left: false,
    }
}

static DIGITS: [&str; 10] = ["0", "1", "2", "3", "4", "5", "6", "7", "8", "9"];

/// The pieces of "`count`/`limit`".
pub fn pieces(count: usize, limit: usize) -> Vec<&'static str> {
    let digits = |n| {
        Counter::digits(n)
            .into_iter()
            .map(|d| DIGITS[usize::from(d)])
    };
    digits(count)
        .chain(std::iter::once("/"))
        .chain(digits(limit))
        .collect()
}

/// The colours: Discord's muted grey, yellow, orange and red.
fn colour(tone: Tone) -> Hsla {
    Hsla::rgb(
        match tone {
            Tone::Muted => 0x949ba4,
            Tone::Yellow => 0xf0b232,
            Tone::Orange => 0xf57a31,
            Tone::Red => 0xf23f42,
        },
        1.0,
    )
}

fn row_style(tone: Tone) -> Style {
    Style {
        flex: Some(Direction::Row),
        align: Some(Align::Center),
        height: Some(Length::Px(16.0)),
        text_size: Some(12.0),
        text_color: Some(colour(tone)),
        ..Style::default()
    }
}

/// What the count in the client's button row shows (count, limit, tone); `None`: nothing.
static SHOWN: Mutex<Option<(usize, usize, Tone)>> = Mutex::new(None);
/// When the button row's render last ran ([`now_ms`], 0 never): while it does, the count is drawn
/// there, left of the buttons and as high as they are, and not pinned over the composer.
static ROW_SEEN: AtomicU32 = AtomicU32::new(0);
/// How long after its last render the button row still counts as drawing the count.
const ROW_STALE_MS: u32 = 2000;

fn row_active() -> bool {
    let seen = ROW_SEEN.load(Ordering::Acquire);
    seen != 0 && !has_come(now_ms(), seen.wrapping_add(ROW_STALE_MS))
}

/// Sets what the row shows; whether that is not what it showed.
fn show(value: Option<(usize, usize, Tone)>) -> bool {
    match SHOWN.lock() {
        Ok(mut shown) => std::mem::replace(&mut *shown, value) != value,
        Err(_) => false,
    }
}

/// The composer's entity, from its last render: what a changed draft notifies (the button row is
/// drawn inside the composer's render, and sees what the composer's hook worked out in the
/// render before).
static COMPOSER_ENTITY: AtomicU64 = AtomicU64::new(0);

/// The count's block in the button row: the same pieces, with a gap before the buttons.
fn row_style_in_row(tone: Tone) -> Style {
    Style {
        margin: Some(Edges {
            right: 8.0,
            ..Edges::default()
        }),
        ..row_style(tone)
    }
}

/// The count's element for the chat bar's row ([`crate::hooks::chat_bar::set_lead`]): built anew
/// each draw from [`SHOWN`], `None` when there is nothing to show.
pub fn lead(builders: Builders) -> crate::hooks::chat_bar::Lead {
    std::sync::Arc::new(move || {
        let (count, limit, tone) = SHOWN.lock().ok().and_then(|s| *s)?;
        let children: Vec<Child> = pieces(count, limit).into_iter().map(Child::Text).collect();
        let block = Block {
            style: Style {
                shrink: Some(0.0),
                ..row_style(tone)
            },
            children: &children,
            ..Block::default()
        };
        // SAFETY: called by the chat bar's hook right after the button row's render, on the
        // client's UI thread; the block is used once, in its row.
        match unsafe { builders.block(&block) } {
            Ok(built) if built.styled => Some(built.element),
            _ => None,
        }
    })
}

/// The count in the client's button row ([`View::ComposerButtons`]), drawn left of the buttons
/// (and of the chat bar), as high as they are, what the composer's hook last worked out
/// ([`SHOWN`]). It is drawn inside the composer's render, so the composer's hook and the draft
/// fetch ask for the renders that bring it up to date.
pub struct CounterRow<M> {
    memory: M,
    builders: Builders,
    log: LogFn,
    drawn: AtomicBool,
}

impl<M: Memory + Send + Sync + 'static> CounterRow<M> {
    /// # Safety
    /// `builders` and `frames` are the client's own, and the hook goes on the button row's render
    /// only.
    pub unsafe fn new(memory: M, builders: Builders, log: LogFn) -> Self {
        CounterRow {
            memory,
            builders,
            log,
            drawn: AtomicBool::new(false),
        }
    }
}

impl<M: Memory + Send + Sync + 'static> ViewHook for CounterRow<M> {
    fn after(&self, call: &RenderCall) {
        ROW_SEEN.store(now_ms().max(1), Ordering::Release);
        // The chat bar's hook (which runs first) put the count at the head of its own row.
        if crate::hooks::chat_bar::LEAD_TAKEN.swap(false, Ordering::AcqRel) {
            return;
        }
        let shown = SHOWN.lock().ok().and_then(|s| *s);
        let Some((count, limit, tone)) = shown else {
            return;
        };
        if !holds_element(&self.memory, call.out) {
            return;
        }
        let children: Vec<Child> = pieces(count, limit).into_iter().map(Child::Text).collect();
        let block = Block {
            style: row_style_in_row(tone),
            children: &children,
            ..Block::default()
        };
        // SAFETY: the contract of `new`: this runs right after the button row's render, on the
        // client's UI thread; the block is used once, right here.
        let drawn = unsafe {
            match self.builders.block(&block) {
                Ok(built) if built.styled => {
                    self.builders
                        .beside(&self.memory, call.out, &[built.element], 0.0)
                }
                Ok(_) => return,
                Err(e) => Err(e),
            }
        };
        match drawn {
            Ok(true) => {
                if !self.drawn.swap(true, Ordering::AcqRel) {
                    (self.log)("character counter: drawn in the button row (left of the buttons)");
                }
            }
            Ok(false) => {}
            Err(e) => {
                if !self.drawn.swap(true, Ordering::AcqRel) {
                    (self.log)(&format!(
                        "character counter: nothing added to the button row: {e:?}"
                    ));
                }
            }
        }
    }
}

/// The draft read through the editor's input handler. The call updates the editor's entity, so
/// it is made between frames ([`spawn_fetch`]), never in the composer's render (a keystroke can
/// redraw the composer from inside the editor's own update, and updating a leased entity aborts
/// the client): the render only learns the composer's entities ([`Fetcher::prepare`]) and takes
/// the last text fetched ([`Fetcher::take_result`]).
pub struct Fetcher {
    reader: Mutex<Option<HandlerReader>>,
    /// The last draft fetched, and the reason the reader gave up.
    text: Mutex<Option<String>>,
    failed: Mutex<Option<String>>,
    /// When the render last learned the entities, and the fetch last ran ([`now_ms`], 0 never).
    prepared: AtomicU32,
    fetched: AtomicU32,
}

/// How often the entities are learned from the render, and the draft fetched.
const PREPARE_EVERY: u32 = 1000;
const FETCH_EVERY: u32 = 250;

impl Fetcher {
    fn new(reader: Option<HandlerReader>) -> Self {
        Fetcher {
            reader: Mutex::new(reader),
            text: Mutex::new(None),
            failed: Mutex::new(None),
            prepared: AtomicU32::new(0),
            fetched: AtomicU32::new(0),
        }
    }

    fn reader_on(&self) -> bool {
        self.reader.lock().is_ok_and(|r| r.is_some())
    }

    fn describe(&self) -> String {
        self.reader
            .lock()
            .ok()
            .and_then(|r| r.as_ref().map(|r| r.describe()))
            .unwrap_or_default()
    }

    /// # Safety
    /// As [`HandlerReader::prepare`].
    unsafe fn prepare(
        &self,
        inputs: &Inputs,
        mem: &dyn Memory,
        at: (usize, usize, usize),
        log: &LogFn,
    ) {
        let now = now_ms();
        let last = self.prepared.load(Ordering::Acquire);
        if last != 0 && !has_come(now, last.wrapping_add(PREPARE_EVERY)) {
            return;
        }
        self.prepared.store(now.max(1), Ordering::Release);
        if let Ok(mut reader) = self.reader.lock()
            && let Some(reader) = reader.as_mut()
        {
            // SAFETY: the caller's contract.
            unsafe { reader.prepare(inputs, mem, at, log) };
        }
    }

    /// The last draft fetched, or why the reader gave up.
    fn take_result(&self) -> Result<Option<String>, String> {
        if let Some(why) = self.failed.lock().ok().and_then(|f| f.clone()) {
            return Err(why);
        }
        Ok(self.text.lock().ok().and_then(|t| t.clone()))
    }
}

/// Registers the fetch on the watch chain ([`crate::hooks::frames::add_task`]): after a frame, at
/// most every [`FETCH_EVERY`] ms, outside any draw.
///
/// # Safety
/// `inputs` and `memory` are the running client's own.
pub unsafe fn spawn_fetch<M: Memory + Send + Sync + 'static>(
    fetcher: Arc<Fetcher>,
    inputs: Inputs,
    memory: M,
    log: LogFn,
) {
    let ran = std::sync::atomic::AtomicBool::new(false);
    let gave = std::sync::atomic::AtomicBool::new(false);
    crate::hooks::frames::add_task(move |app, window| {
        if !ran.swap(true, Ordering::AcqRel) {
            log("character counter: the draft fetch runs between frames");
        }
        let now = now_ms();
        let last = fetcher.fetched.load(Ordering::Acquire);
        if last != 0 && !has_come(now, last.wrapping_add(FETCH_EVERY)) {
            return;
        }
        fetcher.fetched.store(now.max(1), Ordering::Release);
        let Ok(mut guard) = fetcher.reader.try_lock() else {
            return;
        };
        let Some(reader) = guard.as_mut() else {
            if !gave.swap(true, Ordering::AcqRel) {
                log("character counter: the draft fetch has no reader (no image)");
            }
            return;
        };
        // SAFETY: the watch chain runs after a frame on the client's UI thread with its own app
        // and window; `inputs` are the client's own.
        match unsafe { reader.fetch(&inputs, &memory, (app, window), &log) } {
            Ok(Some(text)) => {
                let changed = fetcher
                    .text
                    .lock()
                    .is_ok_and(|mut t| t.replace(text.clone()).as_deref() != Some(text.as_str()));
                // A changed draft draws the composer again at once, outside any draw, whether or
                // not the composer's own refresh is running.
                let entity = COMPOSER_ENTITY.load(Ordering::Acquire);
                if changed && entity != 0 {
                    // SAFETY: the watch chain runs after a frame on the client's UI thread with
                    // its app; the id is the one the composer's render was given.
                    unsafe { crate::hooks::frames::notify(app, entity) };
                }
            }
            Ok(None) => {}
            Err(why) => {
                if let Ok(mut f) = fetcher.failed.lock() {
                    *f = Some(why);
                }
            }
        }
    });
}

impl<M> CharacterCounterHook<M> {
    /// The fetcher of the draft, to register with [`spawn_fetch`].
    pub fn fetcher(&self) -> Arc<Fetcher> {
        self.handler.clone()
    }
}

/// What the hook reads: whether `colorEffects` is on and the account's tier.
pub struct Settings {
    pub effects: bool,
    pub tier: Box<dyn Fn() -> Option<i64> + Send + Sync>,
    /// Whether the plugin is still on (switched off on the settings page mid-run).
    pub enabled: Box<dyn Fn() -> bool + Send + Sync>,
}

/// The surface.
pub struct CharacterCounterHook<M> {
    memory: M,
    builders: Builders,
    frames: Option<Frames>,
    inputs: Inputs,
    field: Mutex<ComposerField>,
    /// `PHOECORD_DEBUG_COMPOSER`'s probe, when asked for.
    probe: Mutex<Option<ComposerProbe>>,
    /// `PHOECORD_DEBUG_COMPOSER`'s dump of the rich text state, when asked for.
    dump: Mutex<Option<ComposerDump>>,
    /// `PHOECORD_DEBUG_COMPOSER`'s targeted dump of the paths the marker was seen at.
    targeted: Mutex<Option<ComposerTargeted>>,
    /// The draft through the editor's input handler (`PHOECORD_INPUT_HANDLER`), when asked for.
    handler: Arc<Fetcher>,
    /// The text the last draw drew was read through the handler.
    via_handler: AtomicBool,
    settings: Settings,
    log: LogFn,
    off: AtomicBool,
    drawn: AtomicBool,
    /// Renders seen, and the log lines about reading, so a quiet run still says where it is.
    renders: AtomicU32,
    asked_in_vain: AtomicBool,
    reads: AtomicU32,
    /// When the next frame is due ([`now_ms`]); 0 when none is pending.
    due: AtomicU32,
}

impl<M: Memory + Send + Sync + 'static> CharacterCounterHook<M> {
    /// # Safety
    /// `builders` (with text, styling and layout), `inputs` and `frames` must be the client's own
    /// functions, and the hook registered only on `ComposerView`'s render in that client.
    pub unsafe fn new(
        memory: M,
        builders: Builders,
        frames: Option<Frames>,
        inputs: Inputs,
        settings: Settings,
        log: LogFn,
    ) -> Self {
        let frames_on = frames.is_some();
        let hook = CharacterCounterHook {
            memory,
            builders,
            frames,
            inputs,
            field: Mutex::default(),
            probe: Mutex::new(ComposerProbe::from_env()),
            dump: Mutex::new(ComposerDump::from_env()),
            targeted: Mutex::new(ComposerTargeted::from_env()),
            // The stand-in client of the tests has no image to read a handler from.
            handler: Arc::new(Fetcher::new(if cfg!(test) {
                None
            } else {
                HandlerReader::from_env()
            })),
            via_handler: AtomicBool::new(false),
            settings,
            log,
            off: AtomicBool::new(false),
            drawn: AtomicBool::new(false),
            renders: AtomicU32::new(0),
            asked_in_vain: AtomicBool::new(false),
            reads: AtomicU32::new(0),
            due: AtomicU32::new(0),
        };
        (hook.log)(&format!(
            "character counter: on, waiting for the composer (frame requests: {})",
            if frames_on { "on" } else { "off" }
        ));
        hook
    }

    fn turn_off(&self, why: &str) {
        let _ = show(None);
        if !self.off.swap(true, Ordering::AcqRel) {
            (self.log)(&format!("character counter: off ({why})"));
        }
    }

    fn ask_for_next_frame(&self, call: &RenderCall, every: Duration) {
        let Some(frames) = &self.frames else {
            return;
        };
        let now = now_ms();
        let due = self.due.load(Ordering::Acquire);
        if due != 0 && !has_come(now, due) {
            return;
        }
        let deadline = now.wrapping_add(every.as_millis() as u32).max(1);
        // SAFETY: the window and context of the render that is running now.
        match unsafe { frames.request_in(&self.memory, call.window, call.cx, every) } {
            Ok(_) => self.due.store(deadline, Ordering::Release),
            Err(e) => {
                if !self.asked_in_vain.swap(true, Ordering::AcqRel) {
                    (self.log)(&format!(
                        "character counter: the next frame could not be asked for ({e:?}); \
                         the count moves only when the composer is drawn"
                    ));
                }
            }
        }
    }
}

impl<M: Memory + Send + Sync + 'static> ViewHook for CharacterCounterHook<M> {
    fn after(&self, call: &RenderCall) {
        if let Ok(mut targeted) = self.targeted.lock()
            && let Some(targeted) = targeted.as_mut()
            && let Some(app) = self.memory.word(call.cx)
        {
            self.ask_for_next_frame(call, crate::hooks::composer_probe::EVERY);
            // SAFETY: as for the probe below.
            unsafe {
                targeted.run(
                    &self.inputs,
                    &self.memory,
                    (call.state, app, call.window),
                    &self.log,
                );
            }
        }
        if let Ok(mut dump) = self.dump.lock()
            && let Some(dump) = dump.as_mut()
            && let Some(app) = self.memory.word(call.cx)
        {
            self.ask_for_next_frame(call, crate::hooks::composer_probe::EVERY);
            // SAFETY: as for the probe below.
            unsafe {
                dump.run(
                    &self.inputs,
                    &self.memory,
                    (call.state, app, call.window),
                    &self.log,
                );
            }
        }
        if let Ok(mut probe) = self.probe.lock()
            && let Some(probe) = probe.as_mut()
            && let Some(app) = self.memory.word(call.cx)
        {
            // Typing re-renders only the editor's entity, so the composer asks for its own render.
            self.ask_for_next_frame(call, crate::hooks::composer_probe::EVERY);
            // SAFETY: `new`'s contract: this runs right after `ComposerView`'s render, with that
            // render's arguments, and `inputs` are the client's own.
            unsafe {
                probe.run(
                    &self.inputs,
                    &self.memory,
                    (call.state, app, call.window),
                    &self.log,
                );
            }
        }
        if self.off.load(Ordering::Acquire) || !(self.settings.enabled)() {
            let _ = show(None);
            return;
        }
        self.ask_for_next_frame(call, REFRESH);
        if let Some(entity) = crate::hooks::frames::entity_of(&self.memory, call.cx) {
            COMPOSER_ENTITY.store(entity, Ordering::Release);
        }
        // The render's `&mut Context` starts with the `&mut App`.
        let Some(app) = self.memory.word(call.cx) else {
            return self.turn_off("the render's context is not readable");
        };
        let renders = self.renders.fetch_add(1, Ordering::AcqRel) + 1;
        if renders == 1 {
            (self.log)("character counter: first composer render");
        }
        let (text, status) = {
            let mut field = self.field.lock().unwrap_or_else(|e| e.into_inner());
            // SAFETY: `new`'s contract: the functions are the client's own, and this runs right
            // after `ComposerView`'s render, on the UI thread, with that render's arguments.
            let read =
                unsafe { field.read(&self.inputs, &self.memory, call.state, app, call.window) };
            let status = format!(
                "{} (renders {renders}, misses {}, text pointer and length {:x?})",
                field
                    .describe()
                    .unwrap_or_else(|| "no field found yet".to_owned()),
                field.misses(),
                field.words()
            );
            (read, status)
        };
        if renders == 20 && self.handler.reader_on() && !crate::hooks::frames::watching(now_ms()) {
            (self.log)(
                "character counter: the frame watch is not running, the draft is not fetched",
            );
        }
        let handled = self.handler.reader_on().then(|| {
            // SAFETY: as for the field's read above; reads only.
            unsafe {
                self.handler.prepare(
                    &self.inputs,
                    &self.memory,
                    (call.state, app, call.window),
                    &self.log,
                )
            };
            self.handler.take_result()
        });
        let text = match handled {
            Some(Err(why)) => return self.turn_off(&why),
            Some(Ok(Some(text))) => {
                self.via_handler.store(true, Ordering::Release);
                Ok(Some(text))
            }
            // Nothing fetched yet: the draft is read between frames. The field reader is not
            // used while the handler is (it finds several text fields in this composer).
            Some(Ok(None)) => Ok(None),
            None => text,
        };
        let text = match text {
            Ok(Some(text)) => text,
            Ok(None) => {
                // A few lines, not one a render: where it stands while the composer is empty.
                if matches!(renders, 2 | 5 | 20 | 100) {
                    (self.log)(&format!("character counter: nothing to read yet: {status}"));
                }
                return;
            }
            Err(why) => return self.turn_off(&why),
        };
        if !text.is_empty() && self.reads.fetch_add(1, Ordering::AcqRel) == 0 {
            (self.log)(&format!(
                "character counter: first read, {} bytes: {status}",
                text.len()
            ));
        }
        if text.is_empty() && matches!(renders, 5 | 20 | 100) {
            (self.log)(&format!("character counter: empty draft: {status}"));
        }
        let Some(counter) = Counter::of(&text, (self.settings.tier)(), self.settings.effects)
        else {
            let _ = show(None);
            return;
        };
        // The button row draws the count, left of the buttons, while its render runs.
        if row_active() {
            let changed = show(Some((counter.count, counter.limit, counter.tone)));
            // The row was drawn inside this render, with the count of the render before: one
            // more render shows the new one.
            if changed && let Some(frames) = &self.frames {
                // SAFETY: the window and context of the render that is running now.
                let _ = unsafe { frames.request(&self.memory, call.window, call.cx) };
            }
            if !self.drawn.swap(true, Ordering::AcqRel) {
                (self.log)("character counter: drawn (in the button row)");
            }
            return;
        }
        show(None);
        // Checked before anything is built: an element made for nothing would never be dropped.
        if !holds_element(&self.memory, call.out) {
            return self.turn_off("the render's output is not an element");
        }
        let children: Vec<Child> = pieces(counter.count, counter.limit)
            .into_iter()
            .map(Child::Text)
            .collect();
        let block = Block {
            style: row_style(counter.tone),
            children: &children,
            ..Block::default()
        };
        // SAFETY: as above; the row is used once, right here.
        let drawn = unsafe {
            match self.builders.block(&block) {
                Ok(built) if built.styled => {
                    self.builders
                        .overlay(&self.memory, call.out, &[built.element], at())
                }
                Ok(_) => return self.turn_off("the style layout is not in this client"),
                Err(e) => Err::<bool, ElementError>(e),
            }
        };
        match drawn {
            Ok(true) => {
                if !self.drawn.swap(true, Ordering::AcqRel) {
                    let at = if self.via_handler.load(Ordering::Acquire) {
                        format!("input handler: {}", self.handler.describe())
                    } else {
                        let at = self.field.lock().ok().and_then(|f| f.describe());
                        format!("composer text field at {}", at.unwrap_or_default())
                    };
                    (self.log)(&format!("character counter: drawn ({at})"));
                }
            }
            Ok(false) => self.turn_off("the counter cannot be pinned in this client"),
            Err(e) => self.turn_off(&format!("nothing added: {e:?}")),
        }
    }
}

#[cfg(test)]
// Two tests run on Windows only (see below); their helpers are unused elsewhere.
#[cfg_attr(not(windows), allow(dead_code, unused_imports))]
mod tests {
    use super::*;
    use crate::found::View;
    use crate::hooks::element::stand_in;
    use crate::hooks::input::stand_in::{All, INPUTS, type_into};
    use std::sync::{Arc, Mutex};

    /// An 8-word view followed by the page [`Edge`] makes unreadable, so nothing else the test
    /// allocates (the app, the fields) can land in that range and read as unreadable too (it did,
    /// now and then, on Linux CI).
    #[repr(C)]
    struct View8 {
        view: [usize; 8],
        past: [usize; 0x200],
    }

    impl std::ops::Deref for View8 {
        type Target = [usize; 8];
        fn deref(&self) -> &[usize; 8] {
            &self.view
        }
    }

    /// Two fields exist before the hook makes its reference (state 3); the composer's entity
    /// is the first of them, at word 3 of an 8-word view.
    fn view_and_app() -> (Box<View8>, Box<[usize; 1]>) {
        for _ in 0..2 {
            let mut entity = [0usize; 4];
            // SAFETY: the stand-in constructor writes four words.
            unsafe { (INPUTS.new)((&raw mut entity) as usize, 0xA99, 0x11) };
        }
        (
            Box::new(View8 {
                view: [1, 2, 0, 1, 0x11, 0x1D, 0x2D, 0],
                past: [0; 0x200],
            }),
            Box::new([0xA99usize]),
        )
    }

    /// The lines about drawing and turning off, without the ones saying where reading stands.
    fn quiet(lines: &Arc<Mutex<Vec<String>>>) -> Vec<String> {
        lines
            .lock()
            .unwrap()
            .iter()
            .filter(|l| {
                ![
                    "waiting for the composer",
                    "first composer render",
                    "first read",
                    "nothing to read yet",
                    "empty draft",
                ]
                .iter()
                .any(|p| l.contains(p))
            })
            .cloned()
            .collect()
    }

    #[test]
    fn the_hook_says_it_is_on_and_what_it_reads_even_when_nothing_is_drawn() {
        let (view, app) = view_and_app();
        let (v, cx) = (view.as_ptr() as usize, app.as_ptr() as usize);
        let mut out = [0x11u64, 0x22, 0x33, 0];
        let (hook, lines) = hook(stand_in::BUILDERS, Some(2), &view);
        assert!(lines.lock().unwrap()[0].starts_with("character counter: on, waiting"));
        type_into(0, "hello");
        hook.after(&call(v, cx, (&raw mut out) as usize));
        let all = lines.lock().unwrap().join("\n");
        assert!(all.contains("first composer render"), "{all}");
        assert!(all.contains("first read, 5 bytes"), "{all}");
    }

    fn call(view: usize, cx: usize, out: usize) -> RenderCall {
        RenderCall {
            view: View::Composer,
            out,
            state: view,
            window: 0x11,
            cx,
        }
    }

    fn texts() -> Vec<String> {
        stand_in::take()
            .into_iter()
            .filter_map(|c| match c {
                stand_in::Call::Text { text, .. } => Some(text),
                _ => None,
            })
            .collect()
    }

    /// Reads the stand-ins' memory, but fails past the end of the test's view, as a page
    /// boundary would, so the scan sees nothing there.
    struct Edge(std::ops::Range<usize>);

    impl Memory for Edge {
        fn read(&self, addr: usize, buf: &mut [u8]) -> bool {
            !self.0.contains(&addr) && All.read(addr, buf)
        }
    }

    fn hook(
        builders: Builders,
        tier: Option<i64>,
        view: &[usize; 8],
    ) -> (CharacterCounterHook<Edge>, Arc<Mutex<Vec<String>>>) {
        let lines = Arc::new(Mutex::new(Vec::new()));
        let sink = lines.clone();
        let log: LogFn = Arc::new(move |line: &str| sink.lock().unwrap().push(line.into()));
        let settings = Settings {
            effects: true,
            tier: Box::new(move || tier),
            enabled: Box::new(|| true),
        };
        let end = view.as_ptr() as usize + 64;
        // SAFETY: stand-ins; nothing is registered in a client.
        let hook = unsafe {
            CharacterCounterHook::new(
                Edge(end..end + 0x1000),
                builders,
                None,
                INPUTS,
                settings,
                log,
            )
        };
        (hook, lines)
    }

    // The stand-in context is read through the Windows memory check; on Linux the loader's
    // readability check refuses stack stand-ins (CI ubuntu), and the hook only runs on Windows today.
    #[cfg(windows)]
    #[test]
    fn typed_text_is_drawn_as_digit_pieces_and_nothing_when_empty() {
        let (view, app) = view_and_app();
        let (v, cx) = (view.as_ptr() as usize, app.as_ptr() as usize);
        let mut out = [0x11u64, 0x22, 0x33, 0];
        let at = (&raw mut out) as usize;
        let (hook, lines) = hook(stand_in::BUILDERS, Some(2), &view);
        stand_in::take();
        hook.after(&call(v, cx, at));
        assert!(texts().is_empty(), "an empty composer draws nothing");
        assert_eq!(out, [0x11, 0x22, 0x33, 0]);
        type_into(0, "hello");
        hook.after(&call(v, cx, at));
        let got = texts();
        assert_eq!(got, ["5", "/", "4", "0", "0", "0"], "{:?}", quiet(&lines));
        assert_ne!(out, [0x11, 0x22, 0x33, 0]);
        let lines = quiet(&lines);
        assert_eq!(lines.len(), 1);
        assert!(
            lines[0].contains("drawn (composer text field at +0x18)"),
            "{lines:?}"
        );
    }

    #[test]
    fn a_view_without_the_entity_turns_the_surface_off_with_its_reason() {
        let (_, app) = view_and_app();
        let view = [1usize, 2, 3, 4, 5, 6, 7, 8];
        let mut out = [0x11u64, 0x22, 0x33, 0];
        let at = (&raw mut out) as usize;
        let (hook, lines) = hook(stand_in::BUILDERS, None, &view);
        let c = call(view.as_ptr() as usize, app.as_ptr() as usize, at);
        stand_in::take();
        for _ in 0..5 {
            hook.after(&c);
        }
        assert!(stand_in::take().is_empty());
        let lines = quiet(&lines);
        assert_eq!(lines.len(), 1);
        assert!(
            lines[0].starts_with("character counter: off (no text field entity"),
            "{lines:?}"
        );
    }

    #[test]
    fn two_candidate_entities_are_never_guessed_between() {
        let (_, app) = view_and_app();
        let view = [1usize, 0x11, 0x1D, 0x2D, 2, 0x11, 0x1D, 0x2D];
        let mut out = [0x11u64, 0x22, 0x33, 0];
        let (hook, lines) = hook(stand_in::BUILDERS, None, &view);
        hook.after(&call(
            view.as_ptr() as usize,
            app.as_ptr() as usize,
            (&raw mut out) as usize,
        ));
        assert!(quiet(&lines)[0].contains("several text field entities"));
    }

    #[test]
    fn pieces_spell_count_and_limit() {
        assert_eq!(pieces(152, 2000), ["1", "5", "2", "/", "2", "0", "0", "0"]);
        assert_eq!(pieces(4, 4000), ["4", "/", "4", "0", "0", "0"]);
    }

    // The stand-in context is read through the Windows memory check; on Linux the loader's
    // readability check refuses stack stand-ins (CI ubuntu), and the hook only runs on Windows today.
    #[cfg(windows)]
    #[test]
    fn without_the_style_layout_nothing_is_drawn() {
        let (view, app) = view_and_app();
        let plain = Builders {
            layout: false,
            ..stand_in::BUILDERS
        };
        let mut out = [0x11u64, 0x22, 0x33, 0];
        let (hook, lines) = hook(plain, None, &view);
        type_into(0, "x");
        hook.after(&call(
            view.as_ptr() as usize,
            app.as_ptr() as usize,
            (&raw mut out) as usize,
        ));
        assert_eq!(out, [0x11, 0x22, 0x33, 0]);
        assert!(
            quiet(&lines)[0].contains("style layout"),
            "{:?}",
            quiet(&lines)
        );
    }
}
