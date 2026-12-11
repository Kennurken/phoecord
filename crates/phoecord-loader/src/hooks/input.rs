//! The client's text field on PhoeCord's pages (task 2.3.24): the state of a field, Mana's
//! `FieldState` (built on the client's rich-text state), drawn by the hosted search bar, from the
//! static pass on Phoenix `0.1.0.2208` and the first live runs (private recon note
//! `gpui-primitives-2.3.24-2026-12-01.md`). On `0.1.0.2208` it is the search bar, magnifier and
//! all; on `0.1.0.2498` it is Mana's plain `TextInput`. Both read their entity as a
//! `FieldState`; handing them anything else is the panic of the first three runs
//! ("cannot read mana_gpui::field_state::FieldState while it is already being updated" also means
//! "is another type").
//!
//! The state lives between draws, so the page keeps [`Fields`] and draws each field by a key.
//! [`Inputs::draw`]:
//!
//! 1. makes the state the first time with the client's own `cx.new` of an empty field;
//! 2. reads the text (`Entity::read`, then `FieldState::value`, the text it last committed) and,
//!    when it is not what the last draw saw, calls `on_change`. A keystroke redraws the window,
//!    so this is the change event;
//! 3. builds a new element over the state and turns it into an `AnyElement`.
//!
//! **The value:** on `0.1.0.2498` a new state is given it through `FieldState`'s
//! `pending_value`, which `TextInput` applies when it draws (`phoecord-sigs`' `text_fields`),
//! and the placeholder is the element's own. Until the state has been read with some text, an
//! empty read is not a change: the value may not be applied yet. On `0.1.0.2208` a new field is
//! empty. A value the caller changes on its own (a reset, an import) makes a new state. Old states are never released (releasing an entity is not located), which is why
//! [`Fields`] makes at most [`STATES`] of them.
//!
//! **Not run on Phoenix with a `FieldState`.** Not confirmed: that the state can be made during
//! a draw, that the text follows each keystroke, and that the field takes the focus.
//!
//! Locators: [`crate::found::ElementInput`].

use crate::hooks::abi::Memory;
use std::collections::HashMap;
use std::sync::atomic::{AtomicUsize, Ordering, fence};

/// The most bytes of element any checked build's constructor writes: the buffer's size
/// (`TextInput` on 2.0.101321 and 2.0.101329).
const BAR_MAX: usize = 0x310;
/// `TextInput`'s size (0.1.0.2498). Its constructor takes the same two arguments as the search
/// bar's, and it has no id to set.
const TEXT_INPUT_LEN: usize = 0x2f8;
/// In a `TextInput`: its placeholder, an `Option<SharedString>` (0.1.0.2498).
const PLACEHOLDER: usize = 0x1e0;
/// In a `FieldState`: `pending_value`, an `Option<SharedString>` (0.1.0.2498).
const PENDING_VALUE: usize = 0x40;
/// The search bar's size on 0.1.0.2208, the one build whose field is not a `TextInput`.
const SEARCH_BAR_LEN: usize = 0xe8;

/// Size of the search bar the client's constructor writes, per build: its last store is at
/// `+0xe0` (a byte) on 0.1.0.2208, whose `into_any` copies `0xe8` bytes of it, and at `+0xe8` on
/// 0.1.0.2498, whose `into_any` copies `0xf0` (2.4.21, read from both). `BAR_ID` and the other
/// words PhoeCord reads sit at the same offsets on both. Any other build: the `TextInput` size
/// decoded from its code ([`structural_text_field`]; 0x310 on 2.0.101321 and 2.0.101329), else
/// `None`.
pub fn bar_len_for_build(file_version: Option<&str>) -> Option<usize> {
    match file_version? {
        "0.1.0.2208" => Some(SEARCH_BAR_LEN),
        "0.1.0.2498" => Some(TEXT_INPUT_LEN),
        _ => structural_text_field().map(|field| field.bar_len),
    }
}

/// The text field decoded from the running build's code (2.0.x Stable and Canary), when it fits
/// the buffer and its placeholder fits in it.
fn structural_text_field() -> Option<phoecord_sigs::table::TextField> {
    let field = *crate::structural::layouts()?.text_field.as_ref().ok()?;
    (field.bar_len <= BAR_MAX
        && field.placeholder + 24 <= field.bar_len
        && field.pending_value < 0x100)
        .then_some(field)
}

/// `(placeholder, pending_value)` of a `TextInput` of `bar_len` bytes: 0.1.0.2498's, or the ones
/// decoded for the running build when its size is that. `None` for the search bar.
fn text_input_offsets(bar_len: usize) -> Option<(usize, usize)> {
    if bar_len == TEXT_INPUT_LEN {
        return Some((PLACEHOLDER, PENDING_VALUE));
    }
    structural_text_field()
        .filter(|field| field.bar_len == bar_len)
        .map(|field| (field.placeholder, field.pending_value))
}
/// In the bar: its `Option<ElementId>`, `0xff` for `None`. The client names the bar of its own
/// settings search; the name is `ElementId::Name`, tag 2, with its `SharedString` at 8.
const BAR_ID: usize = 0x28;
const NAME: u8 = 2;
/// The most input states one [`Fields`] makes; none is ever released.
pub const STATES: usize = 256;
/// The longest text a field is given or read, in bytes.
pub const TEXT_LIMIT: usize = 16 * 1024;

/// The forms of a `SharedString`, by its first byte: up to [`INLINE`] it is the length of the
/// text that follows, then these two.
const INLINE: u8 = 0x17;
const STATIC: u8 = 0x18;
const HEAP: u8 = 0x19;
/// Before the text of a heap string: the two counts of its `Arc`.
const COUNTS: usize = 16;

/// `(out_entity, app, window)`.
pub type NewFn = unsafe extern "C-unwind" fn(usize, usize, usize);
/// `(out, entity)`, and `(out, bar)` for the element.
pub type Two = unsafe extern "C-unwind" fn(usize, usize);
/// `(entity, app)`, the state.
pub type ReadFn = unsafe extern "C-unwind" fn(usize, usize) -> usize;
/// The client's `__rust_dealloc(ptr, size, align)`.
pub type Dealloc = unsafe extern "C-unwind" fn(usize, usize, usize);

/// An `Entity`: its id, its map and its type id.
#[repr(C, align(16))]
#[derive(Clone, Copy)]
struct Entity([usize; 4]);

#[repr(C, align(16))]
struct Bar([u8; BAR_MAX]);

#[repr(C, align(16))]
struct Any([usize; 4]);

#[repr(C, align(8))]
struct Shared([u8; 24]);

fn address<T>(slot: &mut T) -> usize {
    (&raw mut *slot) as usize
}

/// The client's functions a text field is built and read with.
#[derive(Clone, Copy)]
pub struct Inputs {
    /// Makes an input state holding a value.
    pub new: NewFn,
    /// A search bar over a state.
    pub bar: Two,
    /// Turns the bar into an `AnyElement`.
    pub into_any: Two,
    /// The state behind an entity.
    pub read: ReadFn,
    /// A state's text, as a `SharedString`.
    pub value: Two,
    /// Frees a long text's `Arc`.
    pub dealloc: Dealloc,
    /// How many bytes `bar` writes on this build ([`bar_len_for_build`]), at most [`BAR_MAX`].
    pub bar_len: usize,
}

/// The draw a field is part of.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Draw {
    /// `&mut App`: the first word of a render's `&mut Context`.
    pub app: usize,
    /// `&mut Window`.
    pub window: usize,
}

struct Field {
    entity: Entity,
    window: usize,
    /// The text the last draw read.
    text: String,
    /// The value the last draw was given.
    given: String,
    /// The state was given a value and has not been read with any text since.
    awaiting: bool,
}

/// The states of a page's fields, by the page's own keys. Used on the client's UI thread only.
#[derive(Default)]
pub struct Fields {
    fields: HashMap<usize, Field>,
    made: usize,
}

impl Inputs {
    /// The functions at these addresses.
    ///
    /// # Safety
    /// Each address must be the entry of that client function in this process, as
    /// [`crate::found::ElementInput`] located it.
    #[cfg(target_pointer_width = "64")]
    pub unsafe fn at(
        new: usize,
        bar: usize,
        into_any: usize,
        read: usize,
        value: usize,
        dealloc: usize,
        bar_len: usize,
    ) -> Inputs {
        // SAFETY: forwarded from the caller's contract; a function pointer is one address.
        let two = |at: usize| unsafe { std::mem::transmute::<usize, Two>(at) };
        // SAFETY: as above.
        unsafe {
            Inputs {
                new: std::mem::transmute::<usize, NewFn>(new),
                bar: two(bar),
                into_any: two(into_any),
                read: std::mem::transmute::<usize, ReadFn>(read),
                value: two(value),
                dealloc: std::mem::transmute::<usize, Dealloc>(dealloc),
                bar_len,
            }
        }
    }

    /// Whether a new field holds the value it is given (and takes a placeholder).
    pub fn holds_value(&self) -> bool {
        text_input_offsets(self.bar_len).is_some()
    }

    /// The field `key` as an `AnyElement`, holding `value` when it is new and
    /// [`Inputs::holds_value`], with `placeholder` shown while it is empty. `on_change` is told
    /// the text when it is not what the last draw saw. `value` is what the caller keeps: give back
    /// what `on_change` said, as it said it, or the unchanged old value to refuse it. Any other
    /// value replaces the field's text (and its cursor).
    ///
    /// `None`, with nothing drawn, when the value or the text is over [`TEXT_LIMIT`], the text
    /// does not read as a string, or [`STATES`] states have been made.
    ///
    /// # Safety
    /// The functions are the client's own; `at` is of the draw now running on the client's UI
    /// thread, and `fields` has been used with this client only. The element is used once, in
    /// this draw.
    #[allow(clippy::too_many_arguments)]
    pub unsafe fn draw(
        &self,
        mem: &dyn Memory,
        fields: &mut Fields,
        at: Draw,
        key: usize,
        value: &str,
        placeholder: &str,
        on_change: impl FnOnce(&str),
    ) -> Option<[usize; 4]> {
        if value.len() > TEXT_LIMIT || at.app == 0 || at.window == 0 || self.bar_len > BAR_MAX {
            return None;
        }
        let stale = fields.fields.get(&key).is_none_or(|field| {
            field.window != at.window || (value != field.given && value != field.text)
        });
        if stale {
            if fields.made >= STATES {
                return None;
            }
            let mut entity = Entity([0; 4]);
            // SAFETY: the caller's contract.
            unsafe { (self.new)(address(&mut entity), at.app, at.window) };
            fields.made += 1;
            // SAFETY: as above; the entity has just been made.
            let mut text = unsafe { self.text(mem, &entity, at.app) }?;
            let awaiting = self.holds_value() && !value.is_empty();
            if awaiting {
                // SAFETY: as above; the new state has no pending value to drop.
                unsafe { self.set_value(&entity, at.app, value) }?;
                value.clone_into(&mut text);
            }
            fields.fields.insert(
                key,
                Field {
                    entity,
                    window: at.window,
                    // What a new field holds is no change by the user.
                    text,
                    given: value.to_string(),
                    awaiting,
                },
            );
        }
        let field = fields.fields.get_mut(&key)?;
        if !stale {
            // SAFETY: as above; the field's entity is held for good.
            let text = unsafe { self.text(mem, &field.entity, at.app) }?;
            value.clone_into(&mut field.given);
            // An empty read before the value is applied is not the user clearing it.
            if !(field.awaiting && text.is_empty()) {
                field.awaiting = false;
            }
            if !field.awaiting && text != field.text {
                field.text = text;
                on_change(&field.text);
            }
        }
        let id = crate::hooks::element::intern(&format!("phoecord-input-{key}"))?;
        let mut bar = Bar([0; BAR_MAX]);
        let mut element = Any([0; 4]);
        // SAFETY: the caller's contract. The bar takes its own handle of the entity, and is
        // consumed once. Its id is unset (`0xff`) and owns nothing, so it may be written over
        // with a name that is `'static`.
        unsafe {
            (self.bar)(address(&mut bar), address(&mut { field.entity }));
            // The search bar is named, as the client names its own; `TextInput` is not.
            let offsets = text_input_offsets(self.bar_len);
            if offsets.is_none() {
                if bar.0[BAR_ID] != 0xff {
                    return None;
                }
                bar.0[BAR_ID] = NAME;
                bar.0
                    .as_mut_ptr()
                    .add(BAR_ID + 8)
                    .cast::<crate::hooks::element::SharedString>()
                    .write(crate::hooks::element::SharedString::of(id));
            }
            if let Some((at, _)) = offsets
                && !placeholder.is_empty()
                && bar.0[at] == 0xff
                && let Some(text) = crate::hooks::element::intern(placeholder)
            {
                bar.0
                    .as_mut_ptr()
                    .add(at)
                    .cast::<crate::hooks::element::SharedString>()
                    .write_unaligned(crate::hooks::element::SharedString::of(text));
            }
            (self.into_any)(address(&mut element), address(&mut bar));
        }
        Some(element.0)
    }

    /// Gives the new state `entity` the text `value`, which `TextInput` applies when it draws.
    ///
    /// # Safety
    /// As [`Inputs::draw`], on a build where [`Inputs::holds_value`]; `entity` was just made.
    unsafe fn set_value(&self, entity: &Entity, app: usize, value: &str) -> Option<()> {
        let (_, pending) = text_input_offsets(self.bar_len)?;
        let mut entity = *entity;
        // SAFETY: the caller's contract.
        let state = unsafe { (self.read)(address(&mut entity), app) };
        if state == 0 {
            return None;
        }
        // The client keeps the pointer, so the text is never freed; [`STATES`] bounds how many.
        let text: &'static str = Box::leak(Box::from(value));
        // SAFETY: the state is a live `FieldState` whose `pending_value` is `None` while new,
        // which owns nothing.
        unsafe {
            ((state + pending) as *mut crate::hooks::element::SharedString)
                .write_unaligned(crate::hooks::element::SharedString::of(text));
        }
        Some(())
    }

    /// The text of the state `entity`.
    ///
    /// # Safety
    /// As [`Inputs::draw`]; `entity` is one the constructor wrote and nothing released.
    unsafe fn text(&self, mem: &dyn Memory, entity: &Entity, app: usize) -> Option<String> {
        let mut entity = *entity;
        let mut shared = Shared([0; 24]);
        // SAFETY: the caller's contract; the string is written into 24 bytes.
        unsafe {
            let state = (self.read)(address(&mut entity), app);
            if state == 0 {
                return None;
            }
            (self.value)(address(&mut shared), state);
        }
        let word =
            |at: usize| usize::from_le_bytes(shared.0[at..at + 8].try_into().unwrap_or_default());
        let form = shared.0[0];
        let bytes = match form {
            0..=INLINE => shared.0[1..1 + usize::from(form)].to_vec(),
            STATIC | HEAP => {
                let (mut from, len) = (word(8), word(16));
                if len > TEXT_LIMIT {
                    return None;
                }
                if form == HEAP {
                    from = from.checked_add(COUNTS)?;
                }
                let mut bytes = vec![0; len];
                if len > 0 && !mem.read(from, &mut bytes) {
                    return None;
                }
                bytes
            }
            _ => return None,
        };
        if form == HEAP {
            // SAFETY: the string is ours to drop: a heap form holds one count of its `Arc`,
            // and its text has just been read.
            unsafe { self.release(word(8), word(16)) };
        }
        String::from_utf8(bytes).ok()
    }

    /// Drops one `Arc<str>`.
    ///
    /// # Safety
    /// `arc` is the allocation of an `Arc<str>` of `len` bytes from the client's allocator, and
    /// the caller owns one of its counts.
    unsafe fn release(&self, arc: usize, len: usize) {
        // SAFETY: the caller's contract; an `Arc`'s two counts are its first two words.
        unsafe {
            let strong = &*(arc as *const AtomicUsize);
            if strong.fetch_sub(1, Ordering::Release) != 1 {
                return;
            }
            fence(Ordering::Acquire);
            let weak = &*((arc + 8) as *const AtomicUsize);
            if weak.fetch_sub(1, Ordering::Release) == 1 {
                fence(Ordering::Acquire);
                (self.dealloc)(arc, (COUNTS + len).next_multiple_of(8), 8);
            }
        }
    }
}

/// How far into `ComposerView` the composer's text field is looked for.
const COMPOSER_SCAN: usize = 0x1000;

/// The composer's own text field (P.29, CharacterCounter): its entity found inside `ComposerView`
/// by what every `FieldState` entity shares, and its text read as [`Inputs::draw`] reads its own.
///
/// An `Entity` is four words: an id, and what all entities of one type in one app share (the
/// entity map and the type id). The first read makes one reference field with the client's own
/// constructor, and the view's first [`COMPOSER_SCAN`] bytes are searched for four words that
/// agree with it in three and differ in one (the id). A match is a `FieldState` entity of the
/// same app, whatever else is stored there. Exactly one must be found; none or several turn the
/// reader off with a reason, since reading an entity of another type would abort the client.
#[derive(Default)]
pub struct ComposerField {
    reference: Option<Entity>,
    /// The offset of the entity in the view, once found.
    at: Option<usize>,
}

impl ComposerField {
    /// The offset found; `None` before it is.
    pub fn offset(&self) -> Option<usize> {
        self.at
    }

    /// The draft in the composer whose view is at `view`, during that view's render.
    /// `Ok(None)` when nothing can be read this time (the entity is gone).
    ///
    /// # Safety
    /// As [`Inputs::draw`]; `view` is the render's `&mut self`, and `app` and `window` are the
    /// render's own.
    pub unsafe fn read(
        &mut self,
        inputs: &Inputs,
        mem: &dyn Memory,
        view: usize,
        app: usize,
        window: usize,
    ) -> Result<Option<String>, String> {
        if app == 0 || window == 0 {
            return Err("no app or window in the render".to_owned());
        }
        let agrees = |words: &[usize; 4], with: &Entity| {
            let same = words.iter().zip(with.0).filter(|(a, b)| **a == *b).count();
            same == 3 && words.iter().zip(with.0).any(|(a, b)| *a != b && *a != 0)
        };
        let reference = match self.reference {
            Some(r) => r,
            None => {
                let mut entity = Entity([0; 4]);
                // SAFETY: the caller's contract.
                unsafe { (inputs.new)(address(&mut entity), app, window) };
                self.reference = Some(entity);
                entity
            }
        };
        let read_at = |at: usize| -> Option<[usize; 4]> {
            Some([
                mem.word(view + at)?,
                mem.word(view + at + 8)?,
                mem.word(view + at + 16)?,
                mem.word(view + at + 24)?,
            ])
        };
        let at = match self.at {
            Some(at) => at,
            None => {
                let found: Vec<usize> = (0..COMPOSER_SCAN)
                    .step_by(8)
                    .filter(|at| read_at(*at).is_some_and(|w| agrees(&w, &reference)))
                    .collect();
                match found[..] {
                    [at] => {
                        self.at = Some(at);
                        at
                    }
                    [] => {
                        return Err(format!(
                            "no text field entity in the first {COMPOSER_SCAN:#x} bytes of the composer view"
                        ));
                    }
                    _ => {
                        return Err(format!(
                            "several text field entities in the composer view, at {found:x?}"
                        ));
                    }
                }
            }
        };
        let Some(words) = read_at(at).filter(|w| agrees(w, &reference)) else {
            return Ok(None);
        };
        // SAFETY: the caller's contract; the entity agrees with a field this client made.
        Ok(unsafe { inputs.text(mem, &Entity(words), app) })
    }
}

#[cfg(test)]
pub(crate) mod stand_in {
    //! A client with input states: [`type_into`] is the user.

    use super::*;
    use std::cell::{Cell, RefCell};

    thread_local! {
        /// The text of each state made, by its id less one.
        pub static STATES_MADE: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
        /// The size of each heap string freed.
        pub static FREED: RefCell<Vec<usize>> = const { RefCell::new(Vec::new()) };
        /// Makes `value` hand out a string form PhoeCord does not know.
        pub static OTHER_STRING: Cell<bool> = const { Cell::new(false) };
    }

    pub fn type_into(state: usize, text: &str) {
        STATES_MADE.with(|s| s.borrow_mut()[state] = text.to_string());
    }

    pub fn made() -> Vec<String> {
        STATES_MADE.with(|s| s.borrow().clone())
    }

    unsafe extern "C-unwind" fn new(out: usize, app: usize, window: usize) {
        assert_eq!(app, 0xA99);
        let id = STATES_MADE.with(|s| {
            s.borrow_mut().push(String::new());
            s.borrow().len()
        });
        // SAFETY: the code under test passes four words for the entity.
        unsafe { (out as *mut [usize; 4]).write([id, window, 0x1D, 0x2D]) };
    }

    unsafe extern "C-unwind" fn read(entity: usize, app: usize) -> usize {
        assert_eq!(app, 0xA99);
        // SAFETY: an entity `new` wrote.
        unsafe { (entity as *const usize).read() }
    }

    unsafe extern "C-unwind" fn value(out: usize, state: usize) {
        let text = STATES_MADE.with(|s| s.borrow()[state - 1].clone());
        let mut bytes = [0u8; 24];
        if OTHER_STRING.get() {
            bytes[0] = 0x1a;
        } else if text.len() <= usize::from(INLINE) {
            bytes[0] = text.len() as u8;
            bytes[1..1 + text.len()].copy_from_slice(text.as_bytes());
        } else {
            // An `Arc<str>`: strong 1, weak 1, the text. Never really freed.
            let mut arc = vec![0u64; (COUNTS + text.len()).div_ceil(8)];
            (arc[0], arc[1]) = (1, 1);
            // SAFETY: the vector has room for the text behind the counts.
            unsafe {
                std::ptr::copy_nonoverlapping(
                    text.as_ptr(),
                    arc.as_mut_ptr().cast::<u8>().add(COUNTS),
                    text.len(),
                );
            }
            let arc = Box::leak(arc.into_boxed_slice()).as_ptr() as usize;
            bytes[0] = HEAP;
            bytes[8..16].copy_from_slice(&arc.to_le_bytes());
            bytes[16..24].copy_from_slice(&text.len().to_le_bytes());
        }
        // SAFETY: the code under test passes 24 bytes.
        unsafe { (out as *mut [u8; 24]).write(bytes) };
    }

    unsafe extern "C-unwind" fn bar(out: usize, entity: usize) {
        // SAFETY: an entity `new` wrote, and a slot of `BAR_MAX` bytes.
        unsafe {
            (out as *mut u8).write_bytes(0, BAR_MAX);
            (out as *mut usize).write((entity as *const usize).read());
            (out as *mut u8).add(BAR_ID).write(0xff);
        }
    }

    unsafe extern "C-unwind" fn into_any(out: usize, bar: usize) {
        // SAFETY: a bar `bar` wrote, and four words.
        unsafe {
            let state = (bar as *const usize).read();
            assert_eq!(*(bar as *const u8).add(BAR_ID), NAME, "the bar is named");
            let text = *((bar + BAR_ID + 16) as *const usize);
            let len = *((bar + BAR_ID + 24) as *const usize);
            let id = std::slice::from_raw_parts(text as *const u8, len);
            assert_eq!(id, b"phoecord-input-1");
            (out as *mut [usize; 4]).write([0x1B, state, 0x3B, 0]);
        }
    }

    unsafe extern "C-unwind" fn dealloc(_: usize, size: usize, align: usize) {
        assert_eq!(align, 8);
        FREED.with(|f| f.borrow_mut().push(size));
    }

    pub const INPUTS: Inputs = Inputs {
        new,
        bar,
        into_any,
        read,
        value,
        dealloc,
        bar_len: 0xe8,
    };

    /// Reads any address: the stand-ins' strings.
    pub struct All;

    impl Memory for All {
        fn read(&self, addr: usize, buf: &mut [u8]) -> bool {
            // SAFETY: the tests read only the leaked strings of `value`.
            unsafe {
                std::ptr::copy_nonoverlapping(addr as *const u8, buf.as_mut_ptr(), buf.len())
            };
            true
        }
    }
}

#[cfg(test)]
mod tests {
    use super::stand_in::{All, FREED, INPUTS, OTHER_STRING, made, type_into};
    use super::*;

    const AT: Draw = Draw {
        app: 0xA99,
        window: 0x11,
    };

    /// One draw of field 1: the element's state number and what `on_change` was told.
    fn draw(fields: &mut Fields, at: Draw, value: &str) -> (Option<usize>, Option<String>) {
        let mut told = None;
        // SAFETY: the functions are the stand-ins.
        let element = unsafe {
            INPUTS.draw(&All, fields, at, 1, value, "", |text| {
                told = Some(text.to_string());
            })
        };
        (element.map(|e| e[1]), told)
    }

    #[test]
    fn a_field_is_made_once_with_its_value_and_reports_what_is_typed() {
        let mut fields = Fields::default();
        assert_eq!(draw(&mut fields, AT, "abc"), (Some(1), None));
        assert_eq!(draw(&mut fields, AT, "abc"), (Some(1), None));
        type_into(0, "abcd");
        assert_eq!(
            draw(&mut fields, AT, "abc"),
            (Some(1), Some("abcd".to_string()))
        );
        // The caller took it, or refused it: neither is a new field or a new change.
        assert_eq!(draw(&mut fields, AT, "abcd"), (Some(1), None));
        type_into(0, "abcdx");
        assert_eq!(draw(&mut fields, AT, "abcd").1.as_deref(), Some("abcdx"));
        assert_eq!(draw(&mut fields, AT, "abcd"), (Some(1), None));
        assert_eq!(made(), ["abcdx"]);
        assert_eq!(draw(&mut fields, AT, "abcdx"), (Some(1), None));
    }

    #[test]
    fn a_value_the_caller_changes_or_another_window_makes_a_new_state() {
        let mut fields = Fields::default();
        draw(&mut fields, AT, "one");
        assert_eq!(draw(&mut fields, AT, "reset"), (Some(2), None));
        let other = Draw { window: 0x22, ..AT };
        assert_eq!(draw(&mut fields, other, "reset"), (Some(3), None));
        assert_eq!(made(), ["", "", ""], "a new field is empty");
    }

    #[test]
    fn a_long_text_is_read_from_its_arc_which_is_then_freed() {
        let mut fields = Fields::default();
        let long = "ф".repeat(20);
        draw(&mut fields, AT, "");
        type_into(0, &long);
        assert_eq!(draw(&mut fields, AT, "").1, Some(long));
        // Two counts and 40 bytes; the inline reads free nothing.
        assert_eq!(FREED.with(|f| f.borrow().clone()), [56]);
    }

    #[test]
    fn an_unknown_string_a_text_too_long_or_too_many_states_draw_nothing() {
        let mut fields = Fields::default();
        OTHER_STRING.set(true);
        assert_eq!(draw(&mut fields, AT, "a"), (None, None));
        OTHER_STRING.set(false);
        let too_long = "a".repeat(TEXT_LIMIT + 1);
        assert_eq!(draw(&mut fields, AT, &too_long), (None, None));
        assert_eq!(draw(&mut fields, Draw { app: 0, ..AT }, "a"), (None, None));
        for i in fields.made..STATES {
            assert!(draw(&mut fields, AT, &i.to_string()).0.is_some(), "{i}");
        }
        assert_eq!(draw(&mut fields, AT, "one more"), (None, None));
    }

    #[test]
    fn the_search_bar_is_sized_per_build_and_never_over_the_buffer() {
        assert_eq!(bar_len_for_build(Some("0.1.0.2208")), Some(0xe8));
        assert_eq!(bar_len_for_build(Some("0.1.0.2498")), Some(0x2f8));
        assert_eq!(bar_len_for_build(Some("0.1.0.9999")), None);
        assert_eq!(bar_len_for_build(None), None);
        const { assert!(TEXT_INPUT_LEN <= BAR_MAX) };
        // A build whose bar is larger than the buffer draws nothing rather than overflow it.
        let mut fields = Fields::default();
        let too_big = Inputs {
            bar_len: BAR_MAX + 8,
            ..INPUTS
        };
        // SAFETY: the stand-ins are the "client"; a draw with this build's `AT`.
        let drawn = unsafe { too_big.draw(&All, &mut fields, AT, 1, "", "", |_| ()) };
        assert!(drawn.is_none());
    }

    mod text_input {
        use super::*;
        use std::cell::RefCell;

        thread_local! {
            /// Each state: room for a `FieldState` up to past `pending_value`.
            static STATES_2498: RefCell<Vec<&'static mut [u64; 16]>> = RefCell::default();
            static COMMITTED: RefCell<String> = RefCell::default();
            static SHOWN: RefCell<String> = RefCell::default();
        }

        unsafe extern "C-unwind" fn read(_: usize, _: usize) -> usize {
            let state: &'static mut [u64; 16] = Box::leak(Box::new([u64::MAX; 16]));
            STATES_2498.with(|s| {
                let mut s = s.borrow_mut();
                if s.is_empty() {
                    s.push(state);
                }
                s[0].as_ptr() as usize
            })
        }

        unsafe extern "C-unwind" fn value(out: usize, _: usize) {
            let text = COMMITTED.with(|c| c.borrow().clone());
            let mut bytes = [0u8; 24];
            bytes[0] = text.len() as u8;
            bytes[1..1 + text.len()].copy_from_slice(text.as_bytes());
            // SAFETY: the code under test passes 24 bytes.
            unsafe { (out as *mut [u8; 24]).write(bytes) };
        }

        unsafe extern "C-unwind" fn bar(out: usize, _: usize) {
            // SAFETY: a slot of `BAR_MAX` bytes.
            unsafe { (out as *mut u8).write_bytes(0xff, BAR_MAX) };
        }

        unsafe extern "C-unwind" fn into_any(out: usize, bar: usize) {
            // SAFETY: a bar `bar` wrote, four words, and a `'static` placeholder if set.
            unsafe {
                if *((bar + PLACEHOLDER) as *const u8) == 0x18 {
                    let text = ((bar + PLACEHOLDER + 8) as *const usize).read_unaligned();
                    let len = ((bar + PLACEHOLDER + 16) as *const usize).read_unaligned();
                    let text = std::slice::from_raw_parts(text as *const u8, len);
                    SHOWN.with(|s| *s.borrow_mut() = String::from_utf8_lossy(text).into_owned());
                }
                (out as *mut [usize; 4]).write([0x1B, 1, 0x3B, 0]);
            }
        }

        fn pending() -> String {
            STATES_2498.with(|s| {
                let at = s.borrow()[0].as_ptr() as usize + PENDING_VALUE;
                // SAFETY: the string `set_value` wrote.
                unsafe {
                    let text = ((at + 8) as *const usize).read();
                    let len = ((at + 16) as *const usize).read();
                    let text = std::slice::from_raw_parts(text as *const u8, len);
                    String::from_utf8_lossy(text).into_owned()
                }
            })
        }

        #[test]
        fn a_new_field_is_given_its_value_and_an_early_empty_read_changes_nothing() {
            let inputs = Inputs {
                read,
                value,
                bar,
                into_any,
                bar_len: TEXT_INPUT_LEN,
                ..INPUTS
            };
            let mut fields = Fields::default();
            let mut draw = |value: &str, placeholder: &str| {
                let mut told = None;
                // SAFETY: the stand-ins.
                let drawn = unsafe {
                    inputs.draw(&All, &mut fields, AT, 1, value, placeholder, |text| {
                        told = Some(text.to_string());
                    })
                };
                assert!(drawn.is_some());
                told
            };
            assert_eq!(draw("abc", "(empty)"), None);
            assert_eq!(pending(), "abc");
            assert_eq!(SHOWN.with(|s| s.borrow().clone()), "(empty)");
            assert_eq!(draw("abc", ""), None, "not applied yet: not cleared");
            COMMITTED.with(|c| *c.borrow_mut() = "abc".into());
            assert_eq!(draw("abc", ""), None);
            COMMITTED.with(|c| c.borrow_mut().clear());
            assert_eq!(draw("abc", ""), Some(String::new()), "the user cleared it");
        }
    }
}
