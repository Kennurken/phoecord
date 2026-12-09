//! The theme from the client's start (task 2.4.20): a detour on `App::set_global::<ManaTheme>`,
//! which the client calls when it installs its theme at startup and on every theme change, and a
//! flush on the UI thread for everything that happens between those calls.
//!
//! [`crate::hooks::theme`] painted the palette after `App::global::<ManaTheme>()` returned, but the
//! client asks for that global only when its theme changes, so a theme set before launch showed
//! only after the first switch. Here the client's `ManaTheme` value is replaced as it is installed:
//!
//! 1. `SemanticColors::get_mut` is tested on a scratch table of the size read from the binary
//!    ([`Tokens::new`]): a known token must land on one aligned slot inside it, an unknown one
//!    must come back null, a write must touch that slot only. The token → slot mapping then comes
//!    from the running client itself, never from a list of another build ([`Tokens::resolve`]).
//! 2. When the client installs a theme, [`Engine::on_set_global`] keeps an owned copy of it with
//!    its `Arc`s counted once more ([`Base`]), copies its colour table, writes the loaded theme's
//!    colours into that copy and installs a clone of the client's value whose colour reference is
//!    tag 0 (a plain reference) to that table. The table lives in one of [`RING`] buffers that are
//!    never freed, and a new install always gets another buffer than the last one, so GPUI's
//!    `PartialEq` sees a change and the views draw again.
//! 3. The hook goes in after the client already installed its startup theme (the worker hooks
//!    after about a second). [`Engine::flush`] runs on the UI thread at the start of the client's
//!    overlay render, where its `&mut App` is at hand: with no copy yet it reads the installed
//!    global through `App::global::<ManaTheme>`, then installs the themed value and runs the two
//!    functions the client itself runs after a theme switch (its component theme, its per-window
//!    copies). The live reload of `theme.toml` goes the same way.
//!
//! Every offset and size comes from the client's code (`phoecord_sigs::locate::mana_theme`);
//! [`Shape::check`] refuses a layout that does not fit, and a value of a shape the hook does not
//! know is passed through as the client made it. Nothing is written at a guessed offset: anything
//! that does not decode turns off this hook only.
//!
//! The design and parts of the code are adapted from EUPL-1.2 code (its licence text is in
//! `LICENSES/`), reused under its GPL-3.0 compatibility clause.

use crate::theme::Theme;
use crate::theme::tint::{self, Tint};
use crate::theme::tokens::token_names;
use phoecord_sigs::locate::mana_theme::{ManaTheme, ManaThemeLayout};
use std::collections::BTreeMap;

/// Id in the loader log (the same as the palette hook it replaces).
pub const ID: &str = "theme";

/// How many colour tables are handed to the client, round robin.
pub const RING: usize = 8;

/// A token every Phoenix build has, for [`Tokens::new`]'s test.
const PROBE: &str = "background-base-low";
/// A name no build has.
const NOT_A_TOKEN: &str = "phoecord-not-a-palette-token";

/// `SemanticColors::get_mut(&mut self, name: &str) -> Option<&mut u32>`.
pub type GetMut = unsafe extern "C" fn(*mut u8, *const u8, usize) -> *mut u32;

/// An 8-byte aligned byte buffer of any length: a `ManaTheme` or a colour table.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Buf {
    words: Vec<u64>,
    len: usize,
}

impl Buf {
    pub fn filled(len: usize, fill: u8) -> Buf {
        Buf {
            words: vec![u64::from_ne_bytes([fill; 8]); len.div_ceil(8)],
            len,
        }
    }

    pub fn from_bytes(bytes: &[u8]) -> Buf {
        let mut buf = Buf::filled(bytes.len(), 0);
        buf.bytes_mut().copy_from_slice(bytes);
        buf
    }

    pub fn len(&self) -> usize {
        self.len
    }

    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    pub fn bytes(&self) -> &[u8] {
        // SAFETY: `words` holds at least `len` initialised bytes.
        unsafe { std::slice::from_raw_parts(self.words.as_ptr().cast(), self.len) }
    }

    pub fn bytes_mut(&mut self) -> &mut [u8] {
        // SAFETY: as in `bytes`, borrowed mutably.
        unsafe { std::slice::from_raw_parts_mut(self.words.as_mut_ptr().cast(), self.len) }
    }

    pub fn as_mut_ptr(&mut self) -> *mut u8 {
        self.words.as_mut_ptr().cast()
    }

    pub fn word(&self, at: usize) -> Option<u64> {
        let b = self.bytes().get(at..at.checked_add(8)?)?;
        Some(u64::from_le_bytes(b.try_into().ok()?))
    }

    pub fn set_word(&mut self, at: usize, value: u64) {
        if let Some(b) = self.bytes_mut().get_mut(at..at.saturating_add(8)) {
            b.copy_from_slice(&value.to_le_bytes());
        }
    }

    pub fn u32_at(&self, at: usize) -> Option<u32> {
        let b = self.bytes().get(at..at.checked_add(4)?)?;
        Some(u32::from_le_bytes(b.try_into().ok()?))
    }

    fn set_u32(&mut self, at: usize, value: u32) -> bool {
        match self.bytes_mut().get_mut(at..at.saturating_add(4)) {
            Some(b) => {
                b.copy_from_slice(&value.to_le_bytes());
                true
            }
            None => false,
        }
    }
}

/// `ManaTheme`'s size, its colour table's size and its field offsets, as read from the binary.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Shape {
    pub size: usize,
    pub colors_size: usize,
    pub layout: ManaThemeLayout,
}

impl Shape {
    pub fn of(found: &ManaTheme) -> Shape {
        Shape {
            size: found.size,
            colors_size: found.colors_size,
            layout: found.layout,
        }
    }

    /// Every offset inside the value (a tag and a pointer for each reference), sizes in the
    /// range the locator itself accepts, `Arc` payload offsets past the two counts.
    pub fn check(&self) -> Result<(), String> {
        let l = &self.layout;
        let fits = |at: usize, width: usize| at.checked_add(width).is_some_and(|e| e <= self.size);
        let ok = (0x30..=0x200).contains(&self.size)
            && self.size.is_multiple_of(8)
            && (0x400..=0x10_000).contains(&self.colors_size)
            && self.colors_size.is_multiple_of(8)
            && fits(l.theme_ref, 16)
            && fits(l.colors_ref, 16)
            && fits(l.pre_filter, 16)
            && fits(l.gradient_tag, 1)
            && fits(l.base_theme, 1)
            && l.theme_ref.is_multiple_of(8)
            && l.colors_ref.is_multiple_of(8)
            && l.pre_filter.is_multiple_of(8)
            && [l.theme_ref, l.colors_ref, l.pre_filter].iter().all(|&a| {
                [l.theme_ref, l.colors_ref, l.pre_filter]
                    .iter()
                    .filter(|&&b| b.abs_diff(a) < 16)
                    .count()
                    == 1
            })
            && (l.gradient_tag < l.colors_ref || l.gradient_tag >= l.colors_ref + 16)
            && (l.gradient_tag < l.pre_filter || l.gradient_tag >= l.pre_filter + 16)
            && (l.gradient_tag < l.theme_ref || l.gradient_tag >= l.theme_ref + 16)
            && (0x10..0x200).contains(&l.arc_theme_colors)
            && (0x10..0x200).contains(&l.arc_colors_data);
        if ok {
            Ok(())
        } else {
            Err(format!(
                "the decoded layout does not fit (size {:#x}, colours {:#x}, {:x?})",
                self.size, self.colors_size, self.layout
            ))
        }
    }
}

/// The client's `get_mut`, tested, and the size of the table it indexes.
#[derive(Clone, Copy, Debug)]
pub struct Tokens {
    get_mut: GetMut,
    colors_size: usize,
}

/// What a theme sets, as slots of this build's colour table.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Palette {
    /// `(byte offset, 0xRRGGBBAA)`, by offset.
    slots: Vec<(usize, u32)>,
    /// Names of the theme this build's table has no slot for (skipped).
    pub unknown: Vec<String>,
    /// ClientTheme (2.4.15): the colour, the slot of [`tint::BASE_TOKEN`] and the slot of every
    /// palette token, by offset. The client's own greys are recoloured before [`Self::slots`].
    tint: Option<TintSlots>,
}

/// What [`Palette::paint`] needs to recolour the client's greys.
#[derive(Clone, Debug, PartialEq, Eq)]
struct TintSlots {
    tint: Tint,
    base: usize,
    all: Vec<usize>,
}

impl Palette {
    pub fn len(&self) -> usize {
        self.slots.len()
    }

    pub fn is_empty(&self) -> bool {
        self.slots.is_empty()
    }

    /// Recolours the client's greys from the ClientTheme colour, then writes every slot into
    /// `table`; returns how many colours changed or landed.
    fn paint(&self, table: &mut Buf) -> usize {
        let tinted = self.tint.as_ref().map_or(0, |t| t.paint(table));
        tinted
            + self
                .slots
                .iter()
                .filter(|&&(at, value)| table.set_u32(at, value))
                .count()
    }

    /// Whether ClientTheme's colour is part of this palette.
    pub fn tinted(&self) -> bool {
        self.tint.is_some()
    }
}

impl TintSlots {
    /// The client's own colours of every token (the table holds them before anything is
    /// written), recoloured against the client's own base; 0 when the base is not a grey.
    fn paint(&self, table: &mut Buf) -> usize {
        let Some(base) = table.u32_at(self.base) else {
            return 0;
        };
        let mut colours: Vec<u32> = self.all.iter().filter_map(|&at| table.u32_at(at)).collect();
        if colours.len() != self.all.len()
            || tint::tint_all(&mut colours, self.tint, base).is_none()
        {
            return 0;
        }
        self.all
            .iter()
            .zip(colours)
            .filter(|&(&at, value)| table.u32_at(at) != Some(value) && table.set_u32(at, value))
            .count()
    }
}

impl Tokens {
    /// Tests `get_mut` on a scratch table of `colors_size` bytes (see the module docs).
    ///
    /// # Safety
    /// `get_mut` is the client's `SemanticColors::get_mut` located in this process, or a
    /// function with its signature.
    pub unsafe fn new(get_mut: GetMut, colors_size: usize) -> Result<Tokens, String> {
        const FILL: u8 = 0x5a;
        const SENTINEL: u32 = 0xdead_beef;
        if !(0x400..=0x10_000).contains(&colors_size) {
            return Err(format!("colour table of {colors_size:#x} bytes"));
        }
        let tokens = Tokens {
            get_mut,
            colors_size,
        };
        let mut table = Buf::filled(colors_size, FILL);
        let at = tokens
            .offset_in(&mut table, PROBE)
            .ok_or_else(|| format!("get_mut has no slot for {PROBE} inside the table"))?;
        if tokens.offset_in(&mut table, NOT_A_TOKEN).is_some() {
            return Err("get_mut found a slot for a name that is no token".into());
        }
        if !table.bytes().iter().all(|&b| b == FILL) {
            return Err("get_mut wrote into the table".into());
        }
        table.set_u32(at, SENTINEL);
        let bytes = table.bytes();
        if bytes[..at]
            .iter()
            .chain(&bytes[at + 4..])
            .any(|&b| b != FILL)
            || table.u32_at(at) != Some(SENTINEL)
        {
            return Err("the slot get_mut returned is not one 4-byte colour".into());
        }
        Ok(tokens)
    }

    pub fn colors_size(&self) -> usize {
        self.colors_size
    }

    /// The offset of `name`'s colour in a table at `table`, when the client has such a token and
    /// it lands on one aligned slot inside the table.
    fn offset_in(&self, table: &mut Buf, name: &str) -> Option<usize> {
        let start = table.as_mut_ptr() as usize;
        // SAFETY: the contract of `new`; `table` is `colors_size` bytes of our own, and `name`
        // is valid for `name.len()` bytes. What comes back is only compared, never followed.
        let slot = unsafe { (self.get_mut)(table.as_mut_ptr(), name.as_ptr(), name.len()) };
        let at = (slot as usize).checked_sub(start)?;
        (at.is_multiple_of(4) && at.checked_add(4)? <= table.len()).then_some(at)
    }

    /// The slot of every colour `theme` sets; a name this build has no slot for is skipped.
    pub fn resolve(&self, theme: &Theme) -> Palette {
        let mut scratch = Buf::filled(self.colors_size, 0);
        let mut slots = BTreeMap::new();
        let mut unknown = Vec::new();
        for (name, colour) in &theme.colors {
            match self.offset_in(&mut scratch, name) {
                Some(at) => {
                    slots.insert(at, colour.to_packed_rgba());
                }
                None => unknown.push(name.clone()),
            }
        }
        let tint = theme.tint.and_then(|tint| {
            let base = self.offset_in(&mut scratch, tint::BASE_TOKEN)?;
            let mut all: Vec<usize> = token_names()
                .iter()
                .filter_map(|name| self.offset_in(&mut scratch, name))
                .collect();
            all.sort_unstable();
            all.dedup();
            Some(TintSlots { tint, base, all })
        });
        Palette {
            slots: slots.into_iter().collect(),
            unknown,
            tint,
        }
    }
}

/// What the engine asks of the client. On Windows these are the client's own functions; the
/// tests stand them in over plain buffers.
pub trait Client {
    /// Fills `buf` from the client's memory at `addr`; `false` when unreadable.
    fn read(&self, addr: usize, buf: &mut [u8]) -> bool;
    /// The strong count of the `ArcInner` at `arc`, when it reads as a live one.
    fn strong(&self, arc: usize) -> Option<usize>;
    /// Counts one more strong reference to the `ArcInner` at `arc`.
    ///
    /// # Safety
    /// [`Client::strong`] read `arc` as a live `ArcInner`.
    unsafe fn bump(&self, arc: usize);
    /// `drop_in_place::<ManaTheme>` on a value of ours.
    ///
    /// # Safety
    /// `theme` is a `ManaTheme` this engine owns, whose references it counted.
    unsafe fn drop_theme(&self, theme: *mut u8);
    /// `App::set_global::<ManaTheme>(app, value)`, which moves `value` out.
    ///
    /// # Safety
    /// `app` is the client's `&mut App` on its UI thread; `theme` a `ManaTheme` the caller owns.
    unsafe fn set_global(&self, app: usize, theme: *mut u8);
    /// What the client runs after a theme switch: its component theme, then its window copies.
    ///
    /// # Safety
    /// As [`Client::set_global`].
    unsafe fn sync(&self, app: usize);
    /// `App::global::<ManaTheme>(app)`: the installed value.
    ///
    /// # Safety
    /// As [`Client::set_global`], and the client has installed its theme.
    unsafe fn global(&self, app: usize) -> usize;
}

/// The client's own theme, kept to theme it again: its value (with its own counts of the
/// references it holds, the colour reference pointed at a table of ours and no gradient) and the
/// colour table it came with.
struct Base {
    raw: Buf,
    colors: Buf,
    gradient: u8,
    /// The client's colour table when it was a plain reference (tag 0): given back as it was.
    static_colors: Option<usize>,
}

/// What [`Engine::on_set_global`] did.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Installed {
    /// The client's value went in as it was (no theme, or it is ours already).
    Passed,
    /// A themed value went in instead, with this many colours.
    Themed(usize),
    /// The client's own colours went back in (the theme was emptied).
    Restored,
    /// The value is not of a shape the hook knows: passed through, the copy dropped.
    Unknown(String),
}

/// What [`Engine::flush`] did.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Flushed {
    /// Nothing waited.
    Idle,
    /// Nothing to change.
    Unchanged,
    Themed(usize),
    Restored,
    /// The installed global could not be read: nothing was installed.
    Refused(String),
}

/// The hook's state: the theme, the client's own theme, the tables handed out.
pub struct Engine {
    shape: Shape,
    palette: Palette,
    base: Option<Base>,
    /// The colour table a kept copy points at; never handed to the client's views.
    dummy: Box<[u64]>,
    ring: Vec<Box<[u64]>>,
    next: usize,
    /// The installed global is a themed one of ours.
    themed: bool,
    pending: bool,
}

impl Engine {
    /// An engine for a client of `shape` (checked by [`Shape::check`] first). A palette that
    /// sets something waits for the next [`Engine::flush`].
    pub fn new(shape: Shape, palette: Palette) -> Engine {
        Engine {
            pending: !palette.is_empty(),
            dummy: vec![0u64; shape.colors_size.div_ceil(8)].into_boxed_slice(),
            shape,
            palette,
            base: None,
            ring: Vec::new(),
            next: 0,
            themed: false,
        }
    }

    /// Swaps the theme; the next [`Engine::flush`] installs it.
    pub fn set_palette(&mut self, palette: Palette) {
        self.palette = palette;
        self.pending = true;
    }

    pub fn pending(&self) -> bool {
        self.pending
    }

    pub fn palette(&self) -> &Palette {
        &self.palette
    }

    fn dummy_ptr(&self) -> usize {
        self.dummy.as_ptr() as usize
    }

    /// Whether `raw`'s colour reference is a table of ours: the client cloned an installed value
    /// of ours to change something else in it.
    fn is_own(&self, raw: &Buf) -> bool {
        let at = self.shape.layout.colors_ref;
        raw.word(at) == Some(0)
            && raw.word(at + 8).is_some_and(|p| {
                p as usize == self.dummy_ptr()
                    || self.ring.iter().any(|s| s.as_ptr() as usize == p as usize)
            })
    }

    /// The `ArcInner`s `raw` holds a strong reference to, besides its colours: its theme
    /// (tag 1) and its pre-filter colours (tag 1 or 2).
    fn arcs(&self, raw: &Buf, pre_filter: bool) -> Vec<usize> {
        let l = &self.shape.layout;
        let mut arcs = Vec::new();
        if raw.word(l.theme_ref) == Some(1) {
            arcs.extend(raw.word(l.theme_ref + 8).map(|p| p as usize));
        }
        if pre_filter && matches!(raw.word(l.pre_filter), Some(1 | 2)) {
            arcs.extend(raw.word(l.pre_filter + 8).map(|p| p as usize));
        }
        arcs.retain(|&p| p != 0);
        arcs
    }

    /// Counts one more reference to each of `raw`'s `Arc`s, once all of them read as live.
    fn count(&self, c: &impl Client, raw: &Buf, pre_filter: bool) -> Result<(), String> {
        let arcs = self.arcs(raw, pre_filter);
        if let Some(bad) = arcs
            .iter()
            .find(|&&a| !c.strong(a).is_some_and(|n| (1..1 << 40).contains(&n)))
        {
            return Err(format!("the Arc at {bad:#x} does not read as a live one"));
        }
        for a in arcs {
            // SAFETY: `strong` read it as a live `ArcInner` just now.
            unsafe { c.bump(a) };
        }
        Ok(())
    }

    /// Reads the client's value at `at`: its bytes and its colour table.
    fn read_value(&self, c: &impl Client, at: usize) -> Result<(Buf, Buf), String> {
        let l = &self.shape.layout;
        let mut raw = Buf::filled(self.shape.size, 0);
        if !c.read(at, raw.bytes_mut()) {
            return Err(format!("the value at {at:#x} is unreadable"));
        }
        match (raw.word(l.theme_ref), raw.word(l.theme_ref + 8)) {
            (Some(0), _) => {}
            (Some(1), Some(p)) if p != 0 => {}
            (tag, _) => return Err(format!("theme reference tag {tag:?}")),
        }
        let tag = raw.word(l.colors_ref).unwrap_or(u64::MAX);
        let ptr = raw.word(l.colors_ref + 8).unwrap_or(0) as usize;
        let data = match tag {
            _ if ptr == 0 => None,
            0 => Some(ptr),
            1 => ptr.checked_add(l.arc_theme_colors),
            2 => ptr.checked_add(l.arc_colors_data),
            _ => None,
        }
        .ok_or_else(|| format!("colour reference tag {tag} at {ptr:#x}"))?;
        let mut colors = Buf::filled(self.shape.colors_size, 0);
        if !c.read(data, colors.bytes_mut()) {
            return Err(format!("the colour table at {data:#x} is unreadable"));
        }
        Ok((raw, colors))
    }

    /// An owned copy of `raw` with its references counted, its colours pointed at the dummy
    /// table and no gradient.
    fn snapshot(&self, c: &impl Client, raw: &Buf) -> Result<Buf, String> {
        self.count(c, raw, true)?;
        let l = &self.shape.layout;
        let mut copy = raw.clone();
        copy.set_word(l.colors_ref, 0);
        copy.set_word(l.colors_ref + 8, self.dummy_ptr() as u64);
        copy.bytes_mut()[l.gradient_tag] = l.gradient_none;
        Ok(copy)
    }

    /// Copies `table` into the next ring buffer; returns its address.
    fn publish(&mut self, table: &Buf) -> usize {
        let words = table.words.len();
        let i = self.next;
        self.next = (i + 1) % RING;
        if i >= self.ring.len() {
            self.ring.push(vec![0u64; words].into_boxed_slice());
        }
        let slot = &mut self.ring[i];
        slot[..words].copy_from_slice(&table.words);
        slot.as_ptr() as usize
    }

    /// A clone of the kept value with `colors` as a plain reference and no pre-filter.
    fn themed_value(&mut self, c: &impl Client, colors: &Buf) -> Result<Buf, String> {
        let raw = self.base.as_ref().map(|b| b.raw.clone()).ok_or("no copy")?;
        self.count(c, &raw, false)?;
        let table = self.publish(colors);
        let l = self.shape.layout;
        let mut value = raw;
        value.set_word(l.colors_ref, 0);
        value.set_word(l.colors_ref + 8, table as u64);
        value.set_word(l.pre_filter, u64::MAX);
        value.set_word(l.pre_filter + 8, 0);
        Ok(value)
    }

    /// A clone of the kept value as the client made it: its pre-filter, its gradient, its colour
    /// table (the original one when it was a plain reference, else a copy of it).
    fn restored_value(&mut self, c: &impl Client) -> Result<Buf, String> {
        let (raw, colors, gradient, static_colors) = match &self.base {
            Some(b) => (b.raw.clone(), b.colors.clone(), b.gradient, b.static_colors),
            None => return Err("no copy".into()),
        };
        self.count(c, &raw, true)?;
        let table = static_colors.unwrap_or_else(|| self.publish(&colors));
        let l = self.shape.layout;
        let mut value = raw;
        value.set_word(l.colors_ref, 0);
        value.set_word(l.colors_ref + 8, table as u64);
        value.bytes_mut()[l.gradient_tag] = gradient;
        Ok(value)
    }

    /// Keeps a copy of the client's value `raw` (colours `colors`) as the base, unless it is a
    /// clone of an installed value of ours: then the kept colours stay and only the rest of the
    /// value is taken. Returns the copy it replaces, to be dropped.
    fn keep(
        &mut self,
        c: &impl Client,
        raw: &Buf,
        colors: Buf,
        own: bool,
    ) -> Result<Option<Buf>, String> {
        let l = self.shape.layout;
        let mut copy = self.snapshot(c, raw)?;
        if own && let Some(base) = self.base.as_mut() {
            // A clone of ours has no pre-filter: the client's own one moves over.
            if copy.word(l.pre_filter) == Some(u64::MAX) {
                let kept = base.raw.bytes()[l.pre_filter..l.pre_filter + 16].to_vec();
                copy.bytes_mut()[l.pre_filter..l.pre_filter + 16].copy_from_slice(&kept);
                base.raw.set_word(l.pre_filter, u64::MAX);
                base.raw.set_word(l.pre_filter + 8, 0);
            }
            return Ok(Some(std::mem::replace(&mut base.raw, copy)));
        }
        let static_colors = (raw.word(l.colors_ref) == Some(0))
            .then(|| raw.word(l.colors_ref + 8).unwrap_or(0) as usize)
            .filter(|&p| p != 0);
        let old = self.base.replace(Base {
            raw: copy,
            colors,
            gradient: raw.bytes()[l.gradient_tag],
            static_colors,
        });
        Ok(old.map(|b| b.raw))
    }

    fn drop_old(c: &impl Client, old: Option<Buf>) {
        if let Some(mut old) = old {
            // SAFETY: a copy of ours whose references were counted when it was made.
            unsafe { c.drop_theme(old.as_mut_ptr()) };
        }
    }

    /// The client installs `incoming` (a `ManaTheme` it owns, moved into the call). Installs it,
    /// or a themed clone of it and drops it. `incoming` is always consumed exactly once.
    ///
    /// # Safety
    /// `app` and `incoming` are the arguments of the client's own call, on its UI thread, and
    /// `c.set_global` is the original function.
    pub unsafe fn on_set_global(
        &mut self,
        c: &impl Client,
        app: usize,
        incoming: usize,
    ) -> Installed {
        let forward = || {
            // SAFETY: the caller's contract: the client's own value, passed on unchanged.
            unsafe { c.set_global(app, incoming as *mut u8) }
        };
        let (raw, colors) = match self.read_value(c, incoming) {
            Ok(v) => v,
            Err(why) => {
                let old = self.base.take().map(|b| b.raw);
                self.themed = false;
                Self::drop_old(c, old);
                forward();
                return Installed::Unknown(why);
            }
        };
        let own = self.is_own(&raw);
        let old = match self.keep(c, &raw, colors, own) {
            Ok(old) => old,
            Err(why) => {
                forward();
                return Installed::Unknown(why);
            }
        };
        Self::drop_old(c, old);
        self.pending = false;
        let mut table = self
            .base
            .as_ref()
            .map(|b| b.colors.clone())
            .unwrap_or_else(|| Buf::filled(0, 0));
        let hits = self.palette.paint(&mut table);
        let value = if hits > 0 {
            self.themed_value(c, &table)
                .map(|v| (v, Installed::Themed(hits)))
        } else if own {
            self.restored_value(c).map(|v| (v, Installed::Restored))
        } else {
            self.themed = false;
            forward();
            return Installed::Passed;
        };
        match value {
            Ok((mut value, done)) => {
                self.themed = hits > 0;
                // SAFETY: the client's value is not passed on, so it is dropped here, once; ours
                // goes in instead (the caller's contract).
                unsafe {
                    c.drop_theme(incoming as *mut u8);
                    c.set_global(app, value.as_mut_ptr());
                }
                done
            }
            Err(why) => {
                forward();
                Installed::Unknown(why)
            }
        }
    }

    /// Installs the theme that waits, on the client's UI thread with its `&mut App`. Without a
    /// copy of the client's own theme yet (the hook went in after the client installed it), the
    /// installed one is read first.
    ///
    /// # Safety
    /// `app` is the client's `&mut App` on its UI thread, the client has installed its theme,
    /// and `c` calls the client's original functions.
    pub unsafe fn flush(&mut self, c: &impl Client, app: usize) -> Flushed {
        if !self.pending {
            return Flushed::Idle;
        }
        self.pending = false;
        if self.base.is_none() {
            // SAFETY: the caller's contract.
            let at = unsafe { c.global(app) };
            if at == 0 {
                return Flushed::Refused("no installed theme".into());
            }
            let kept = self
                .read_value(c, at)
                .and_then(|(raw, colors)| self.keep(c, &raw, colors, false));
            match kept {
                Ok(old) => Self::drop_old(c, old),
                Err(why) => return Flushed::Refused(why),
            }
        }
        let mut table = self
            .base
            .as_ref()
            .map(|b| b.colors.clone())
            .unwrap_or_else(|| Buf::filled(0, 0));
        let hits = self.palette.paint(&mut table);
        if hits == 0 && !self.themed {
            return Flushed::Unchanged;
        }
        let value = if hits > 0 {
            self.themed_value(c, &table)
                .map(|v| (v, Flushed::Themed(hits)))
        } else {
            self.restored_value(c).map(|v| (v, Flushed::Restored))
        };
        match value {
            Ok((mut value, done)) => {
                self.themed = hits > 0;
                // SAFETY: the caller's contract; `value` is ours, its references counted.
                unsafe {
                    c.set_global(app, value.as_mut_ptr());
                    c.sync(app);
                }
                done
            }
            Err(why) => Flushed::Refused(why),
        }
    }
}

#[cfg(all(windows, target_arch = "x86_64"))]
pub use install::{Targets, prepare, set_theme};

#[cfg(all(windows, target_arch = "x86_64"))]
mod install {
    use super::{Client, Engine, Flushed, ID, Installed, Shape, Tokens};
    use crate::hook::{HookError, HookSet};
    use crate::hooks::abi::Memory;
    use crate::hooks::detour::ProcessMemory;
    use crate::hooks::guard::LogFn;
    use crate::theme::Theme;
    use std::cell::Cell;
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
    use std::sync::{Mutex, OnceLock, PoisonError};

    type SetGlobal = unsafe extern "C-unwind" fn(usize, usize);
    type Global = unsafe extern "C-unwind" fn(usize) -> usize;
    type SyncTheme = unsafe extern "C-unwind" fn(usize);
    type SyncPool = unsafe extern "C-unwind" fn(usize, usize) -> bool;
    type DropTheme = unsafe extern "C-unwind" fn(*mut u8);
    /// The overlay render with room for its five arguments and one more; the rest are passed on
    /// as they came (a callee ignores what it does not take).
    type Overlay = unsafe extern "C-unwind" fn(usize, usize, usize, usize, usize, usize) -> usize;

    /// How many installs are logged before the log goes quiet; a theme switch always logs.
    const LOGGED: usize = 16;

    /// The client's functions and the overlay render's arity, as addresses in this process.
    #[derive(Clone, Copy, Debug)]
    pub struct Targets {
        pub set_global: usize,
        pub global: usize,
        pub sync_theme: usize,
        pub sync_pool: usize,
        pub drop_in_place: usize,
        pub get_mut: usize,
        /// `(address, arguments counting the return slot)`; `None`: the theme changes only when
        /// the client installs its own.
        pub overlay: Option<(usize, usize)>,
    }

    struct Live {
        global: Global,
        sync_theme: SyncTheme,
        sync_pool: SyncPool,
        drop_theme: DropTheme,
        /// Set when the client's value was handed to `set_global` or dropped.
        consumed: Cell<bool>,
    }

    impl Client for Live {
        fn read(&self, addr: usize, buf: &mut [u8]) -> bool {
            ProcessMemory.read(addr, buf)
        }

        fn strong(&self, arc: usize) -> Option<usize> {
            ProcessMemory.word(arc)
        }

        unsafe fn bump(&self, arc: usize) {
            // SAFETY: the trait's contract: a live `ArcInner`, whose first word is its strong
            // count, updated atomically as `Arc::clone` does.
            unsafe { (*(arc as *const AtomicUsize)).fetch_add(1, Ordering::Relaxed) };
        }

        unsafe fn drop_theme(&self, theme: *mut u8) {
            // SAFETY: the trait's contract; the client's own drop glue for its type.
            unsafe { (self.drop_theme)(theme) };
        }

        unsafe fn set_global(&self, app: usize, theme: *mut u8) {
            self.consumed.set(true);
            let original = ORIGINAL.load(Ordering::Acquire);
            // SAFETY: the trampoline of the client's `set_global`, stored before the detour
            // went on; the trait's contract for the arguments.
            unsafe {
                let original: SetGlobal = std::mem::transmute(original);
                original(app, theme as usize);
            }
        }

        unsafe fn sync(&self, app: usize) {
            // SAFETY: the trait's contract; what the client's own theme switches call right after
            // `set_global`, a null first argument as in all of them.
            unsafe {
                (self.sync_theme)(app);
                (self.sync_pool)(0, app);
            }
        }

        unsafe fn global(&self, app: usize) -> usize {
            // SAFETY: the trait's contract: `App::global::<ManaTheme>(&App)`, read on 0.1.0.2498
            // as taking only the app and returning the value's address.
            unsafe { (self.global)(app) }
        }
    }

    struct State {
        engine: Mutex<Engine>,
        tokens: Tokens,
        live: Live,
        log: LogFn,
        /// The overlay render's arity (0: not hooked).
        overlay_args: usize,
        off: AtomicBool,
        logged: AtomicUsize,
    }

    // SAFETY: `Live` holds function pointers and a `Cell` touched only inside the engine's lock.
    unsafe impl Sync for State {}
    // SAFETY: as above.
    unsafe impl Send for State {}

    static STATE: OnceLock<State> = OnceLock::new();
    static ORIGINAL: AtomicUsize = AtomicUsize::new(0);
    static OVERLAY: AtomicUsize = AtomicUsize::new(0);
    /// A theme waits for the UI thread: the overlay render checks this one load.
    static PENDING: AtomicBool = AtomicBool::new(false);

    thread_local! {
        static INSIDE: Cell<bool> = const { Cell::new(false) };
    }

    /// Checks the shape and `get_mut`, then prepares the detours (active once the set is
    /// installed). Works once per process. Returns how many of `theme`'s colours this build has
    /// no slot for.
    ///
    /// # Safety
    /// Every address in `targets` is the client function the structural locators found in this
    /// process, `shape` read from the same build.
    pub unsafe fn prepare(
        set: &mut HookSet,
        targets: Targets,
        shape: Shape,
        theme: &Theme,
        log: LogFn,
    ) -> Result<Vec<String>, HookError> {
        shape.check().map_err(HookError::Detour)?;
        if let Some((_, args)) = targets.overlay
            && !(3..=6).contains(&args)
        {
            return Err(HookError::Detour(format!(
                "overlay render of {args} arguments"
            )));
        }
        // SAFETY: the caller's contract: the located `get_mut`; it is only tested on our buffer.
        let get_mut = unsafe { std::mem::transmute::<usize, super::GetMut>(targets.get_mut) };
        // A wrong function may fault or unwind in its test: neither reaches the client.
        let tokens =
            std::panic::catch_unwind(|| unsafe { Tokens::new(get_mut, shape.colors_size) })
                .unwrap_or_else(|_| Err("get_mut panicked".into()))
                .map_err(|e| HookError::Detour(format!("get_mut refused its test: {e}")))?;
        let palette = tokens.resolve(theme);
        let unknown = palette.unknown.clone();
        PENDING.store(!palette.is_empty(), Ordering::Release);
        // SAFETY: the caller's contract: each is that function of the client.
        let live = unsafe {
            Live {
                global: std::mem::transmute::<usize, Global>(targets.global),
                sync_theme: std::mem::transmute::<usize, SyncTheme>(targets.sync_theme),
                sync_pool: std::mem::transmute::<usize, SyncPool>(targets.sync_pool),
                drop_theme: std::mem::transmute::<usize, DropTheme>(targets.drop_in_place),
                consumed: Cell::new(false),
            }
        };
        let state = State {
            engine: Mutex::new(Engine::new(shape, palette)),
            tokens,
            live,
            log,
            overlay_args: targets.overlay.map_or(0, |(_, n)| n),
            off: AtomicBool::new(false),
            logged: AtomicUsize::new(0),
        };
        if STATE.set(state).is_err() {
            return Err(HookError::Detour(
                "the theme detour is already prepared".into(),
            ));
        }
        // SAFETY: the caller's contract; `set_global_entry` passes the client's value on, or a
        // value of the same type, exactly once.
        let hook = unsafe {
            set.add(
                targets.set_global as *const (),
                set_global_entry as SetGlobal as *const (),
            )
        }?;
        ORIGINAL.store(hook.original() as usize, Ordering::Release);
        if let Some((at, _)) = targets.overlay {
            // SAFETY: the caller's contract; `overlay_entry` passes every argument on.
            let hook = unsafe { set.add(at as *const (), overlay_entry as Overlay as *const ()) }?;
            OVERLAY.store(hook.original() as usize, Ordering::Release);
        }
        Ok(unknown)
    }

    /// Swaps the theme (the live reload): installed at the next overlay render, or when the
    /// client next installs its own. `None` before [`prepare`]; else the names this build has
    /// no slot for.
    pub fn set_theme(theme: &Theme) -> Option<Vec<String>> {
        let state = STATE.get()?;
        let palette = state.tokens.resolve(theme);
        let unknown = palette.unknown.clone();
        state
            .engine
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .set_palette(palette);
        state.logged.store(0, Ordering::Relaxed);
        PENDING.store(true, Ordering::Release);
        Some(unknown)
    }

    fn note(state: &State, line: &str) {
        let seen = state.logged.fetch_add(1, Ordering::Relaxed);
        if seen < LOGGED {
            (state.log)(&format!("{ID}: {line}"));
        } else if seen == LOGGED {
            (state.log)(&format!("{ID}: further installs are not logged"));
        }
    }

    fn turn_off(state: &State, why: &str) {
        if !state.off.swap(true, Ordering::Relaxed) {
            (state.log)(&format!(
                "{ID}: off ({why}); the client keeps its own colours"
            ));
        }
    }

    unsafe extern "C-unwind" fn set_global_entry(app: usize, incoming: usize) {
        let original = ORIGINAL.load(Ordering::Acquire);
        let pass = || {
            // SAFETY: the trampoline, stored before the detour went on; the client's arguments.
            unsafe {
                let original: SetGlobal = std::mem::transmute(original);
                original(app, incoming);
            }
        };
        let Some(state) = STATE.get() else {
            return pass();
        };
        if incoming == 0 || state.off.load(Ordering::Relaxed) || INSIDE.with(Cell::get) {
            return pass();
        }
        INSIDE.with(|i| i.set(true));
        let mut engine = state.engine.lock().unwrap_or_else(PoisonError::into_inner);
        state.live.consumed.set(false);
        let done = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            // SAFETY: the client's own call, on its UI thread; `live` calls the original.
            unsafe { engine.on_set_global(&state.live, app, incoming) }
        }));
        let consumed = state.live.consumed.get();
        PENDING.store(engine.pending(), Ordering::Release);
        drop(engine);
        INSIDE.with(|i| i.set(false));
        match done {
            Ok(Installed::Passed) => {}
            Ok(Installed::Themed(n)) => note(
                state,
                &format!("the client installed its theme: {n} colours themed"),
            ),
            Ok(Installed::Restored) => note(state, "the client's own colours are back"),
            Ok(Installed::Unknown(why)) => {
                note(state, &format!("a theme value left as it was ({why})"))
            }
            Err(_) => {
                turn_off(state, "panicked while the client installed its theme");
                if !consumed {
                    pass();
                }
            }
        }
    }

    unsafe extern "C-unwind" fn overlay_entry(
        a0: usize,
        a1: usize,
        a2: usize,
        a3: usize,
        a4: usize,
        a5: usize,
    ) -> usize {
        if PENDING.load(Ordering::Acquire)
            && let Some(state) = STATE.get()
        {
            flush(state, [a0, a1, a2, a3, a4, a5]);
        }
        // SAFETY: the trampoline, stored before the detour went on; every argument passed on.
        unsafe {
            let original: Overlay = std::mem::transmute(OVERLAY.load(Ordering::Acquire));
            original(a0, a1, a2, a3, a4, a5)
        }
    }

    /// Installs the waiting theme with the `&mut App` the overlay render's context holds.
    fn flush(state: &State, args: [usize; 6]) {
        PENDING.store(false, Ordering::Release);
        if state.off.load(Ordering::Relaxed) || state.overlay_args == 0 {
            return;
        }
        let Some(app) = ProcessMemory
            .word(args[state.overlay_args - 1])
            .filter(|&a| a != 0)
        else {
            return turn_off(state, "the overlay render's context holds no app");
        };
        INSIDE.with(|i| i.set(true));
        let mut engine = state.engine.lock().unwrap_or_else(PoisonError::into_inner);
        let done = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            // SAFETY: the overlay render runs on the UI thread with the app of its context, and
            // the main window draws only once the client installed its theme.
            unsafe { engine.flush(&state.live, app) }
        }));
        drop(engine);
        INSIDE.with(|i| i.set(false));
        match done {
            Ok(Flushed::Idle | Flushed::Unchanged) => {}
            Ok(Flushed::Themed(n)) => note(state, &format!("installed: {n} colours themed")),
            Ok(Flushed::Restored) => note(state, "installed: the client's own colours"),
            Ok(Flushed::Refused(why)) => turn_off(state, &why),
            Err(_) => turn_off(state, "panicked while installing the theme"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::{Cell, RefCell};

    /// The layout `phoecord sigs` reads on 0.1.0.2208 and 0.1.0.2498 alike.
    const LAYOUT: ManaThemeLayout = ManaThemeLayout {
        theme_ref: 0,
        colors_ref: 0x10,
        pre_filter: 0x20,
        arc_theme_colors: 0x40,
        arc_colors_data: 0x10,
        base_theme: 0xb8,
        gradient_tag: 0xa0,
        gradient_none: 2,
    };
    const SHAPE: Shape = Shape {
        size: 0xc0,
        colors_size: 0xbb8,
        layout: LAYOUT,
    };

    /// A stand-in `get_mut`: the 2208 list's order, one `u32` per name.
    unsafe extern "C" fn fake_get_mut(table: *mut u8, name: *const u8, len: usize) -> *mut u32 {
        // SAFETY: the engine passes a valid name.
        let name = unsafe { std::str::from_utf8_unchecked(std::slice::from_raw_parts(name, len)) };
        match crate::theme::tokens::token_index(name) {
            // SAFETY: `index * 4` is inside a table of `0xbb8` bytes.
            Some(index) => unsafe { table.add(index * 4).cast() },
            None => std::ptr::null_mut(),
        }
    }

    /// A broken one: every name lands past the table.
    unsafe extern "C" fn past_the_end(table: *mut u8, _: *const u8, _: usize) -> *mut u32 {
        table.wrapping_add(0x4000).cast()
    }

    /// A broken one: knows every name.
    unsafe extern "C" fn knows_all(table: *mut u8, _: *const u8, _: usize) -> *mut u32 {
        table.cast()
    }

    fn tokens() -> Tokens {
        // SAFETY: a function of this test with `get_mut`'s signature.
        unsafe { Tokens::new(fake_get_mut, SHAPE.colors_size) }.unwrap()
    }

    fn theme(toml: &str) -> Theme {
        Theme::from_toml(toml, "t").unwrap().0
    }

    fn at(name: &str) -> usize {
        crate::theme::tokens::token_index(name).unwrap() * 4
    }

    #[test]
    fn the_layout_both_builds_have_passes_and_a_wrong_one_does_not() {
        assert_eq!(SHAPE.check(), Ok(()));
        for broken in [
            Shape {
                size: 0x18,
                ..SHAPE
            },
            Shape {
                colors_size: 0x100,
                ..SHAPE
            },
            Shape {
                layout: ManaThemeLayout {
                    pre_filter: 0xb8,
                    ..LAYOUT
                },
                ..SHAPE
            },
            Shape {
                layout: ManaThemeLayout {
                    colors_ref: 0x8,
                    ..LAYOUT
                },
                ..SHAPE
            },
            Shape {
                layout: ManaThemeLayout {
                    gradient_tag: 0x14,
                    ..LAYOUT
                },
                ..SHAPE
            },
            Shape {
                layout: ManaThemeLayout {
                    arc_colors_data: 0,
                    ..LAYOUT
                },
                ..SHAPE
            },
        ] {
            assert!(broken.check().is_err(), "{broken:x?}");
        }
    }

    #[test]
    fn get_mut_is_tested_before_it_is_trusted() {
        assert!(tokens().colors_size() == 0xbb8);
        // SAFETY: functions of this test with `get_mut`'s signature.
        unsafe {
            assert!(Tokens::new(past_the_end, 0xbb8).is_err());
            assert!(Tokens::new(knows_all, 0xbb8).is_err());
            assert!(Tokens::new(fake_get_mut, 0x10).is_err());
        }
    }

    #[test]
    fn a_theme_resolves_to_the_slots_the_client_names() {
        let t = theme("[colors]\nbackground-brand = \"#ff0000\"\ntext-link = \"#00ff00\"\n");
        let p = tokens().resolve(&t);
        assert_eq!(
            p.slots,
            vec![
                (at("background-brand"), 0xff0000ff),
                (at("text-link"), 0x00ff00ff)
            ]
        );
        assert!(p.unknown.is_empty());
        // A name the parser takes but this build's `get_mut` does not know is left out.
        // SAFETY: a function of this test with `get_mut`'s signature.
        unsafe extern "C" fn no_link(table: *mut u8, name: *const u8, len: usize) -> *mut u32 {
            // SAFETY: the engine passes a valid name.
            if unsafe { std::slice::from_raw_parts(name, len) } == b"text-link" {
                return std::ptr::null_mut();
            }
            // SAFETY: as `fake_get_mut`.
            unsafe { fake_get_mut(table, name, len) }
        }
        let p = unsafe { Tokens::new(no_link, 0xbb8) }.unwrap().resolve(&t);
        assert_eq!(p.len(), 1);
        assert_eq!(p.unknown, vec!["text-link".to_string()]);
    }

    #[test]
    fn client_theme_recolours_the_clients_greys_and_the_file_still_wins() {
        let mut t = theme(
            "[colors]
background-base-lowest = \"#ff0000\"
",
        );
        t.tint = crate::theme::tint::Tint::parse("1a2b4c");
        let p = tokens().resolve(&t);
        assert!(p.tinted());
        let mut table = Buf::filled(SHAPE.colors_size, 0);
        table.set_u32(at("chat-background"), 0x313338ff);
        table.set_u32(at("background-base-lower"), 0x2b2d31ff);
        table.set_u32(at("background-base-lowest"), 0x1e1f22ff);
        table.set_u32(at("background-brand"), 0x5865f2ff);
        assert!(p.paint(&mut table) > 0);
        // The base becomes the picked colour, a grey keeps its distance, an accent stays, and
        // the file's own colour is written over the tint.
        assert_eq!(table.u32_at(at("chat-background")), Some(0x1a2b4cff));
        let lower = table.u32_at(at("background-base-lower")).unwrap();
        assert_ne!(lower, 0x2b2d31ff);
        assert!(crate::theme::tint::lightness(lower) < crate::theme::tint::lightness(0x1a2b4cff));
        assert_eq!(table.u32_at(at("background-brand")), Some(0x5865f2ff));
        assert_eq!(table.u32_at(at("background-base-lowest")), Some(0xff0000ff));

        // A client theme whose base is no grey is left as it is.
        let mut odd = Buf::filled(SHAPE.colors_size, 0);
        odd.set_u32(at("chat-background"), 0x5865f2ff);
        odd.set_u32(at("background-base-lower"), 0x2b2d31ff);
        let no_file = Theme {
            tint: t.tint,
            ..Theme::default()
        };
        assert_eq!(tokens().resolve(&no_file).paint(&mut odd), 0);
        assert_eq!(odd.u32_at(at("background-base-lower")), Some(0x2b2d31ff));
        // Without ClientTheme nothing but the file's colours is written.
        assert!(!tokens().resolve(&theme("")).tinted());
    }

    /// The client over real buffers of this test: `Arc`s are `[strong, weak, data..]`, the
    /// installed global is a copy kept here, `drop_theme` gives back what a value holds.
    struct Fake {
        global: RefCell<Option<Buf>>,
        installs: Cell<usize>,
        syncs: Cell<usize>,
        drops: Cell<usize>,
    }

    impl Fake {
        fn new() -> Fake {
            Fake {
                global: RefCell::new(None),
                installs: Cell::new(0),
                syncs: Cell::new(0),
                drops: Cell::new(0),
            }
        }

        fn release(&self, raw: &[u8]) {
            let word = |at: usize| u64::from_le_bytes(raw[at..at + 8].try_into().unwrap()) as usize;
            let mut arcs = Vec::new();
            if word(LAYOUT.theme_ref) == 1 {
                arcs.push(word(LAYOUT.theme_ref + 8));
            }
            if matches!(word(LAYOUT.colors_ref), 1 | 2) {
                arcs.push(word(LAYOUT.colors_ref + 8));
            }
            if matches!(word(LAYOUT.pre_filter), 1 | 2) {
                arcs.push(word(LAYOUT.pre_filter + 8));
            }
            for a in arcs {
                // SAFETY: an `Arc` buffer of this test.
                unsafe { *(a as *mut u64) -= 1 };
            }
        }

        fn current(&self) -> Buf {
            self.global.borrow().clone().unwrap()
        }

        fn install(&self, value: Buf) {
            if let Some(old) = self.global.borrow_mut().replace(value) {
                self.release(old.bytes());
            }
        }
    }

    impl Client for Fake {
        fn read(&self, addr: usize, buf: &mut [u8]) -> bool {
            // SAFETY: the tests only hand out addresses of their own live buffers.
            unsafe {
                std::ptr::copy_nonoverlapping(addr as *const u8, buf.as_mut_ptr(), buf.len())
            };
            true
        }

        fn strong(&self, arc: usize) -> Option<usize> {
            // SAFETY: as `read`.
            Some(unsafe { *(arc as *const u64) } as usize)
        }

        unsafe fn bump(&self, arc: usize) {
            // SAFETY: as `read`.
            unsafe { *(arc as *mut u64) += 1 };
        }

        unsafe fn drop_theme(&self, theme: *mut u8) {
            self.drops.set(self.drops.get() + 1);
            // SAFETY: a value of `SHAPE.size` bytes.
            self.release(unsafe { std::slice::from_raw_parts(theme, SHAPE.size) });
        }

        unsafe fn set_global(&self, _app: usize, theme: *mut u8) {
            self.installs.set(self.installs.get() + 1);
            // SAFETY: as `drop_theme`.
            let bytes = unsafe { std::slice::from_raw_parts(theme, SHAPE.size) };
            self.install(Buf::from_bytes(bytes));
        }

        unsafe fn sync(&self, _app: usize) {
            self.syncs.set(self.syncs.get() + 1);
        }

        unsafe fn global(&self, _app: usize) -> usize {
            self.global
                .borrow()
                .as_ref()
                .map_or(0, |g| g.bytes().as_ptr() as usize)
        }
    }

    /// The client's theme: a theme `Arc`, its colours in an `Arc<SemanticColors>` (tag 2), a
    /// pre-filter `Arc`, a gradient.
    struct Client0 {
        theme_arc: Box<[u64; 4]>,
        colors_arc: Vec<u64>,
        pre_arc: Box<[u64; 4]>,
    }

    impl Client0 {
        fn new() -> Client0 {
            let mut colors_arc = vec![0u64; 2 + SHAPE.colors_size / 8];
            colors_arc[0] = 1;
            for (i, w) in colors_arc[2..].iter_mut().enumerate() {
                *w = 0x1111_1111_0000_0000 | i as u64;
            }
            Client0 {
                theme_arc: Box::new([1, 1, 0, 0]),
                colors_arc,
                pre_arc: Box::new([1, 1, 0, 0]),
            }
        }

        fn value(&self) -> Buf {
            let mut v = Buf::filled(SHAPE.size, 0);
            v.set_word(LAYOUT.theme_ref, 1);
            v.set_word(LAYOUT.theme_ref + 8, self.theme_arc.as_ptr() as u64);
            v.set_word(LAYOUT.colors_ref, 2);
            v.set_word(LAYOUT.colors_ref + 8, self.colors_arc.as_ptr() as u64);
            v.set_word(LAYOUT.pre_filter, 2);
            v.set_word(LAYOUT.pre_filter + 8, self.pre_arc.as_ptr() as u64);
            v.bytes_mut()[LAYOUT.gradient_tag] = 0;
            v
        }

        /// The client's own colour at `at`.
        fn colour(&self, at: usize) -> u32 {
            let mut t = Buf::filled(SHAPE.colors_size, 0);
            // SAFETY: the table follows the two counts.
            Fake::new().read(self.colors_arc.as_ptr() as usize + 0x10, t.bytes_mut());
            t.u32_at(at).unwrap()
        }

        fn counts(&self) -> (u64, u64, u64) {
            (self.theme_arc[0], self.colors_arc[0], self.pre_arc[0])
        }
    }

    /// The colour at `at` of the installed value, and whether it is a plain reference.
    fn installed_colour(fake: &Fake, at: usize) -> (u64, u32) {
        let g = fake.current();
        let tag = g.word(LAYOUT.colors_ref).unwrap();
        let ptr = g.word(LAYOUT.colors_ref + 8).unwrap() as usize;
        let data = if tag == 2 { ptr + 0x10 } else { ptr };
        let mut t = Buf::filled(SHAPE.colors_size, 0);
        fake.read(data, t.bytes_mut());
        (tag, t.u32_at(at).unwrap())
    }

    const BRAND: &str = "[colors]\nbackground-brand = \"#ff0000\"\n";

    /// The client installs its theme while the hook is on: what goes in is themed, the client's
    /// value is dropped, and every reference is counted exactly once per owner.
    #[test]
    fn the_startup_install_is_themed_with_balanced_counts() {
        let client = Client0::new();
        let fake = Fake::new();
        let mut engine = Engine::new(SHAPE, tokens().resolve(&theme(BRAND)));
        let mut incoming = client.value();
        // The value moved into the call: the client's references are its.
        let done = unsafe { engine.on_set_global(&fake, 1, incoming.as_mut_ptr() as usize) };
        assert_eq!(done, Installed::Themed(1));
        assert!(
            !engine.pending(),
            "nothing waits for the UI thread any more"
        );
        assert_eq!(
            installed_colour(&fake, at("background-brand")),
            (0, 0xff0000ff)
        );
        let other = at("text-link");
        assert_eq!(
            installed_colour(&fake, other).1,
            client.colour(other),
            "the rest is the client's"
        );
        let g = fake.current();
        assert_eq!(
            g.word(LAYOUT.pre_filter),
            Some(u64::MAX),
            "no pre-filter while themed"
        );
        assert_eq!(g.bytes()[LAYOUT.gradient_tag], LAYOUT.gradient_none);
        // Theme: the installed value and the kept copy. Colours: none (the value was dropped).
        // Pre-filter: the kept copy.
        assert_eq!(client.counts(), (2, 0, 1));
        assert_eq!(fake.drops.get(), 1);
    }

    /// The hook went in after the client installed its theme: the first overlay render reads the
    /// installed one and installs the themed one; the live reload then switches and gives back.
    #[test]
    fn a_late_hook_themes_the_installed_global_and_the_reload_gives_colours_back() {
        let client = Client0::new();
        let fake = Fake::new();
        fake.install(client.value());
        let mut engine = Engine::new(SHAPE, tokens().resolve(&theme(BRAND)));
        assert!(engine.pending());
        assert_eq!(unsafe { engine.flush(&fake, 1) }, Flushed::Themed(1));
        assert_eq!(unsafe { engine.flush(&fake, 1) }, Flushed::Idle);
        assert_eq!(
            installed_colour(&fake, at("background-brand")),
            (0, 0xff0000ff)
        );
        assert_eq!(fake.syncs.get(), 1);
        // The client's own value was dropped by `set_global`: its colours went with it.
        assert_eq!(client.counts(), (2, 0, 1));
        let first = fake.current().word(LAYOUT.colors_ref + 8);

        // A reload: another table than the last, so the client sees a change.
        engine.set_palette(tokens().resolve(&theme("[colors]\nbackground-brand = \"#0000ff\"\n")));
        assert_eq!(unsafe { engine.flush(&fake, 1) }, Flushed::Themed(1));
        assert_ne!(fake.current().word(LAYOUT.colors_ref + 8), first);
        assert_eq!(
            installed_colour(&fake, at("background-brand")).1,
            0x0000ffff
        );
        assert_eq!(client.counts(), (2, 0, 1));

        // The theme emptied: the client's own colours, pre-filter and gradient come back.
        engine.set_palette(Palette::default());
        assert_eq!(unsafe { engine.flush(&fake, 1) }, Flushed::Restored);
        let brand = at("background-brand");
        assert_eq!(installed_colour(&fake, brand).1, client.colour(brand));
        assert_eq!(fake.current().word(LAYOUT.pre_filter), Some(2));
        assert_eq!(fake.current().bytes()[LAYOUT.gradient_tag], 0);
        assert_eq!(
            client.counts(),
            (2, 0, 2),
            "pre-filter: installed value and kept copy"
        );
        // Nothing to change after that.
        engine.set_palette(Palette::default());
        assert_eq!(unsafe { engine.flush(&fake, 1) }, Flushed::Unchanged);
        assert_eq!(fake.installs.get(), 3);
    }

    /// The client clones the installed themed value to change something else and installs the
    /// clone: the kept colours stay the client's, not the themed ones.
    #[test]
    fn a_clone_of_our_value_keeps_the_clients_colours_as_the_base() {
        let client = Client0::new();
        let fake = Fake::new();
        let mut engine = Engine::new(SHAPE, tokens().resolve(&theme(BRAND)));
        let mut incoming = client.value();
        unsafe { engine.on_set_global(&fake, 1, incoming.as_mut_ptr() as usize) };
        // The clone: the installed bytes, its theme reference counted again.
        let mut clone = fake.current();
        unsafe { fake.bump(client.theme_arc.as_ptr() as usize) };
        clone.bytes_mut()[LAYOUT.base_theme] = 1;
        let done = unsafe { engine.on_set_global(&fake, 1, clone.as_mut_ptr() as usize) };
        assert_eq!(done, Installed::Themed(1));
        assert_eq!(
            fake.current().bytes()[LAYOUT.base_theme],
            1,
            "the client's change went in"
        );
        // Emptied: the base colours are still the client's own.
        engine.set_palette(Palette::default());
        assert_eq!(unsafe { engine.flush(&fake, 1) }, Flushed::Restored);
        let brand = at("background-brand");
        assert_eq!(installed_colour(&fake, brand).1, client.colour(brand));
        assert_eq!(client.counts(), (2, 0, 2));
    }

    /// No theme: the client's value goes in untouched (and is kept for a later theme).
    #[test]
    fn without_a_theme_the_clients_value_passes() {
        let client = Client0::new();
        let fake = Fake::new();
        let mut engine = Engine::new(SHAPE, Palette::default());
        assert!(!engine.pending());
        let mut incoming = client.value();
        let done = unsafe { engine.on_set_global(&fake, 1, incoming.as_mut_ptr() as usize) };
        assert_eq!(done, Installed::Passed);
        assert_eq!(fake.current(), client.value());
        assert_eq!(fake.drops.get(), 0);
        // The kept copy counts its theme and pre-filter once more; the colours stay the value's.
        assert_eq!(client.counts(), (2, 1, 2));
        // A theme picked later goes in at the next overlay render.
        engine.set_palette(tokens().resolve(&theme(BRAND)));
        assert_eq!(unsafe { engine.flush(&fake, 1) }, Flushed::Themed(1));
        assert_eq!(client.counts(), (2, 0, 1));
    }

    /// A value of a shape the hook does not know passes, and the kept copy is let go.
    #[test]
    fn an_unknown_tag_passes_the_value_through() {
        let client = Client0::new();
        let fake = Fake::new();
        let mut engine = Engine::new(SHAPE, tokens().resolve(&theme(BRAND)));
        let mut incoming = client.value();
        unsafe { engine.on_set_global(&fake, 1, incoming.as_mut_ptr() as usize) };
        let mut odd = client.value();
        odd.set_word(LAYOUT.colors_ref, 7);
        let done = unsafe { engine.on_set_global(&fake, 1, odd.as_mut_ptr() as usize) };
        assert!(matches!(done, Installed::Unknown(_)), "{done:?}");
        assert_eq!(fake.current(), odd);
        // The kept copy is gone: the next flush must read the installed value again.
        engine.set_palette(tokens().resolve(&theme(BRAND)));
        assert!(matches!(
            unsafe { engine.flush(&fake, 1) },
            Flushed::Refused(_)
        ));
    }

    #[test]
    fn the_ring_hands_out_another_table_each_time_and_never_more_than_ring() {
        let mut engine = Engine::new(SHAPE, Palette::default());
        let t = Buf::filled(SHAPE.colors_size, 1);
        let seen: Vec<usize> = (0..RING * 2).map(|_| engine.publish(&t)).collect();
        assert!(seen.windows(2).all(|w| w[0] != w[1]));
        assert_eq!(engine.ring.len(), RING);
        assert_eq!(seen[0], seen[RING]);
    }

    /// The theme targets resolve, and their shape passes [`Shape::check`], on real builds. Runs
    /// only when `PHOECORD_PHOENIX_EXE` names local `Discord.exe` files (separated like `PATH`):
    /// client binaries never go into the repository.
    #[test]
    fn the_theme_targets_resolve_on_the_given_builds() {
        let Some(paths) = std::env::var_os("PHOECORD_PHOENIX_EXE") else {
            eprintln!("PHOECORD_PHOENIX_EXE is not set: nothing to check");
            return;
        };
        for path in std::env::split_paths(&paths) {
            let name = path.display().to_string();
            let data = std::fs::read(&path).unwrap_or_else(|e| panic!("{name}: {e}"));
            let pe = crate::pe::Pe::parse(&data).unwrap_or_else(|e| panic!("{name}: {e}"));
            let targets = crate::structural::locate(&pe, pe.image_base as usize, None)
                .unwrap_or_else(|| panic!("{name}: no function table"));
            let found = targets
                .mana_theme
                .unwrap_or_else(|e| panic!("{name}: mana theme: {e}"));
            assert_eq!(Shape::of(&found).check(), Ok(()), "{name}");
            let functions = [
                found.set_global,
                found.global,
                found.sync_theme,
                found.sync_pool,
                found.drop_in_place,
                found.get_mut,
            ];
            assert!(
                functions.iter().all(|&rva| rva != 0 && rva < 0x2000_0000),
                "{name}: {found:x?}"
            );
            let overlay = targets
                .overlay_render
                .unwrap_or_else(|e| panic!("{name}: overlay render: {e}"));
            assert!((3..=6).contains(&overlay.args), "{name}: {overlay:x?}");
        }
    }
}
