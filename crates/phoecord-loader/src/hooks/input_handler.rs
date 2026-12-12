//! The composer's draft through the editor's own input handler (task P.29).
//!
//! GPUI keeps the focused element's `Box<dyn InputHandler>` (the IME interface, with
//! `text_for_range`) in the window. Its data is a small struct holding the entity the handler
//! edits, so a handler is told from every other `Box<dyn ..>` by holding the entity reference of
//! an entity reached from the composer view ([`ComposerField::entity_in`]), and by a vtable
//! that looks like one (in the exe, a drop function, a size, a power-of-two alignment, then
//! method pointers into the exe). It is found by walking memory from the window, once, and
//! revalidated on every read (the vtable at the same place, the entity still in the data).
//!
//! Calling `text_for_range(0..)` returns the whole draft. On Stable 2.0.101321 the handler is
//! the vtable at image+0x14e3f3e8 and `text_for_range` is its slot 2 ([`PINNED_VTABLE`]): the
//! default reads the draft that way and is off with its reason on any other build.
//! `PHOECORD_INPUT_HANDLER=locate` only finds and logs handlers (`input handler:` lines);
//! `=<slot>` calls that slot of the best-weighing vtable.

use crate::hooks::abi::Memory;
use crate::hooks::guard::LogFn;
use crate::hooks::input::{ComposerField, Inputs, TEXT_LIMIT};
use std::collections::{HashSet, VecDeque};
use std::ops::Range;
use std::time::{Duration, Instant};

/// The variable: `locate`, or the vtable slot (counted from `selected_text_range`) of `text_for_range`.
pub const VAR: &str = "PHOECORD_INPUT_HANDLER";
/// Bytes read of the window, and of every block reached from it.
const WINDOW_SCAN: usize = 0x3000;
/// Bytes read of a block one hop from the window (the platform window's state), then two.
const STATE_SCAN: usize = 0x1000;
const BLOCK_SCAN: usize = 0x400;
/// How many levels of blocks are read (the window itself is the first).
const DEPTHS: usize = 3;
/// From a `PlatformInputHandler`'s first word (the app's cell) to its `Box<dyn InputHandler>`.
const HANDLER_PAIR: usize = 0x90;
/// How many blocks the search for the handler reads.
const READS: usize = 40_000;
/// How long between two searches (the handler exists only while the editor has the focus, so a
/// search that finds none is not a failure), and how much longer after [`SLOW_AFTER`] of them.
const SEARCH_EVERY: Duration = Duration::from_secs(1);
const SLOW_EVERY: Duration = Duration::from_secs(5);
const SLOW_AFTER: u32 = 30;
/// How many rounds in a row without the composer's entity drop the handler found.
const STALE_ROUNDS: u32 = 12;
/// The most `candidate:` lines logged in one run.
const CANDIDATE_LINES: u32 = 40;
/// Bytes of the handler's data looked into for the entity.
const DATA: usize = 0x100;
/// The header words of a vtable (drop, size, align) before the first method.
const HEADER: usize = 3;
/// `Option<String>`'s `None`: the capacity word.
/// How many methods of a vtable are weighed, and how many of them must have a body.
const METHODS: usize = 9;
const HEAVY: usize = 6;
const NONE: usize = 0x8000_0000_0000_0000;

fn pointer_like(word: usize) -> bool {
    word > 0x1_0000 && word < 0x8000_0000_0000 && word.is_multiple_of(8)
}

/// `text_for_range(out, this, &range, &mut adjusted, window, app)`.
/// The client's Rust calling convention passes a `Range<usize>` as two words: the result,
/// `&mut self`, `start`, `end`, `&mut adjusted_range`, `&mut Window`, `&mut App`.
type TextForRange = unsafe extern "C-unwind" fn(usize, usize, usize, usize, usize, usize, usize);

/// What the search found.
#[derive(Clone, Copy)]
struct Found {
    /// Where the `(data, vtable)` pair lives.
    loc: usize,
    vtable: usize,
    /// Where in the data a composer entity reference is (`usize::MAX`: none).
    at: usize,
}

/// How many calls log a line before them (the last line before a crash names the call).
const LOGGED_CALLS: u32 = 40;

/// What is asked of the reader: only find the handler, or also call a slot.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Locate,
    Slot(usize),
    /// Opt-in (`=pinned`): the one handler and slot confirmed on 2.0.101321 ([`PINNED_VTABLE`]).
    Pinned,
}

/// The `InputHandler` vtable of the composer's editor on Stable 2.0.101321 (image offset), found
/// live (handler pair at `PlatformInputHandler+0x90`) and read statically: nine real methods at
/// image+0x9622e70..0x9623a70, slot 0 `selected_text_range` (5 args), slot 2 `text_for_range`
/// (7 args, a 24-byte `Option<String>` result), slot 5 `unmark_text`. It is a reader of this build
/// only: another build has other offsets, and the reader is off with that reason.
const PINNED_VTABLE: usize = 0x14e3_f3e8;
/// The image offset of that vtable's `text_for_range`, which the vtable must hold in slot 2.
const PINNED_METHOD: usize = 0x962_2f30;
/// `text_for_range`'s slot, counted after the header.
const TEXT_SLOT: usize = 2;
/// The end of the range asked for, in UTF-16 units: past any draft.
const RANGE_END: usize = 1 << 20;

impl Mode {
    /// The mode `PHOECORD_INPUT_HANDLER` names; `Locate` when only `PHOECORD_DEBUG_COMPOSER` is
    /// set; else none: the call crashed the client on the first live default run, so it is opt-in (`=pinned`).
    pub fn from_env() -> Option<Mode> {
        match std::env::var(VAR).ok().as_deref() {
            Some(value) => Self::from_env_for(Some(value)),
            None => Some(
                if std::env::var(crate::hooks::composer_probe::VAR).is_ok_and(|v| !v.is_empty()) {
                    Mode::Locate
                } else {
                    Mode::Pinned
                },
            ),
        }
    }

    fn from_env_for(value: Option<&str>) -> Option<Mode> {
        match value? {
            "locate" => Some(Mode::Locate),
            "pinned" => Some(Mode::Pinned),
            n => n.parse().ok().map(Mode::Slot),
        }
    }
}

/// The reader.
pub struct HandlerReader {
    mode: Mode,
    field: ComposerField,
    image: Range<usize>,
    found: Option<Found>,
    tries: u32,
    searched: Option<Instant>,
    /// Where a handler was last found: the window state's slot stays put while the handler
    /// in it is replaced every frame.
    home: Option<Found>,
    /// Slots with the pinned vtable whose data held no composer entity for [`STALE_ROUNDS`].
    avoid: HashSet<usize>,
    /// Calls in a row skipped for want of the composer's entity in the data.
    stale: u32,
    dumped: bool,
    candidate_lines: u32,
    logged: HashSet<String>,
    calls: u32,
    skipped: u32,
}

impl HandlerReader {
    /// A reader for the running exe's image; `None` when there is no mode asked for.
    pub fn from_env() -> Option<Self> {
        Some(Self::new(Mode::from_env()?, image_range()?))
    }

    pub fn new(mode: Mode, image: Range<usize>) -> Self {
        HandlerReader {
            mode,
            field: ComposerField::default(),
            image,
            found: None,
            tries: 0,
            searched: None,
            home: None,
            avoid: HashSet::new(),
            stale: 0,
            dumped: false,
            candidate_lines: 0,
            logged: HashSet::new(),
            calls: 0,
            skipped: 0,
        }
    }

    /// Where the handler was found, for the log.
    pub fn describe(&self) -> String {
        match self.found {
            Some(f) => format!(
                "input handler pair at {:#x}, vtable image+{:#x}, entity at data+{:#x}",
                f.loc,
                f.vtable.wrapping_sub(self.image.start),
                f.at
            ),
            None => "no input handler".to_owned(),
        }
    }

    fn once(&mut self, log: &LogFn, line: String) {
        if self.logged.insert(line.clone()) {
            log(&format!("input handler: {line}"));
        }
    }

    fn in_image(&self, w: usize) -> bool {
        self.image.contains(&w)
    }

    /// A vtable of a trait object: a drop function (or none), a size, a power-of-two alignment,
    /// then method pointers into the image.
    fn vtable_like(&self, mem: &dyn Memory, vt: usize) -> bool {
        if !self.in_image(vt) || !vt.is_multiple_of(8) {
            return false;
        }
        let w = |i: usize| mem.word(vt + 8 * i);
        let (Some(drop), Some(size), Some(align)) = (w(0), w(1), w(2)) else {
            return false;
        };
        (drop == 0 || self.in_image(drop))
            && (8..0x400).contains(&size)
            && matches!(align, 8 | 16)
            && (0..6).all(|i| w(HEADER + i).is_some_and(|f| self.in_image(f)))
    }

    /// Whether the data of the pair at `f.loc` holds an entity of this app now.
    fn holds_entity(&self, mem: &dyn Memory, f: &Found) -> bool {
        let mut data = [0u8; DATA];
        mem.word(f.loc)
            .is_some_and(|d| pointer_like(d) && mem.read(d, &mut data))
            && self
                .field
                .entity_in(&data)
                .or_else(|| self.field.any_entity_in(&data))
                .is_some()
    }

    /// Whether the pair still stands where it was found: the same vtable, a data pointer, and
    /// the handler's app word in front of it.
    fn still(&self, mem: &dyn Memory, f: &Found, app_ptr: usize) -> bool {
        let (Some(data), Some(vt), Some(app)) = (
            mem.word(f.loc),
            mem.word(f.loc + 8),
            mem.word(f.loc - HANDLER_PAIR),
        ) else {
            return false;
        };
        vt == f.vtable && pointer_like(data) && is_app_cell(app, app_ptr)
    }

    /// How many of the vtable's first [`METHODS`] methods begin like a function with a body (a
    /// push or a stack frame) rather than a tiny getter or a jump thunk. An `InputHandler`'s
    /// methods are all real functions; the `Any`-like and style traits of other entities hold
    /// getters.
    fn weight(&self, mem: &dyn Memory, vt: usize) -> usize {
        (0..METHODS)
            .filter(|i| {
                let Some(m) = mem
                    .word(vt + 8 * (HEADER + i))
                    .filter(|m| self.in_image(*m))
                else {
                    return false;
                };
                let mut b = [0u8; 3];
                mem.read(m, &mut b)
                    && (matches!(b[0], 0x53 | 0x55..=0x57)
                        || (b[0] == 0x41 && (0x54..=0x57).contains(&b[1]))
                        || (b[0] == 0x48 && matches!(b[1], 0x83 | 0x81) && b[2] == 0xec))
            })
            .count()
    }

    /// Walks memory from the window for a `PlatformInputHandler`: the client's own code
    /// (`handle_ime_composition`, image+0xd411410, and the wrapper it calls, image+0x9de5d00)
    /// reads it as a pointer to the app's cell in the first word and the handler's
    /// `Box<dyn InputHandler>` (data, vtable) at `+0x90`, kept in the window's state at `+0x220`.
    /// So a pair is a candidate when the word [`HANDLER_PAIR`] bytes before it is a pointer to a
    /// block whose first word (a strong count) is small. Each vtable once, with its
    /// [`HandlerReader::weight`].
    fn locate(&mut self, mem: &dyn Memory, window: usize, app: usize) -> Vec<(Found, usize)> {
        let mut queue = VecDeque::from([(window, 0usize)]);
        let mut seen = HashSet::from([window]);
        let mut pairs = HashSet::new();
        let mut found = Vec::new();
        let (mut reads, mut buf) = (0usize, vec![0u8; WINDOW_SCAN]);
        let mut data = [0u8; DATA];
        while let Some((base, depth)) = queue.pop_front() {
            let n = [WINDOW_SCAN, STATE_SCAN, BLOCK_SCAN][depth];
            if reads >= READS || !mem.read(base, &mut buf[..n]) {
                continue;
            }
            reads += 1;
            let word = |i: usize| usize::from_le_bytes(buf[i..i + 8].try_into().unwrap());
            for off in (HANDLER_PAIR..n - 8).step_by(8) {
                let (d, vt) = (word(off), word(off + 8));
                if pointer_like(d)
                    && !self.in_image(d)
                    && self.in_image(vt)
                    && is_app_cell(word(off - HANDLER_PAIR), app)
                    && !pairs.contains(&(base + off))
                    && self.vtable_like(mem, vt)
                    && mem.word(app).is_some_and(|c| (1..0x10000).contains(&c))
                {
                    pairs.insert(base + off);
                    let at = if mem.read(d, &mut data) {
                        self.field.entity_in(&data).map_or(usize::MAX, |(at, _)| at)
                    } else {
                        usize::MAX
                    };
                    let f = Found {
                        loc: base + off,
                        vtable: vt,
                        at,
                    };
                    found.push((f, self.weight(mem, vt)));
                }
            }
            if depth + 1 < DEPTHS {
                for off in (0..n).step_by(8) {
                    let w = word(off);
                    if pointer_like(w) && !self.in_image(w) && seen.insert(w) {
                        queue.push_back((w, depth + 1));
                    }
                }
            }
        }
        found
    }

    /// Learns the composer's entities from its render (reads only): what [`HandlerReader::fetch`]
    /// needs to tell the handler's editor.
    ///
    /// # Safety
    /// As [`ComposerField::read`]: `view`, `app` and `window` are those of the composer's render
    /// now running, and `inputs` are the client's own.
    pub unsafe fn prepare(
        &mut self,
        inputs: &Inputs,
        mem: &dyn Memory,
        (view, app, window): (usize, usize, usize),
        log: &LogFn,
    ) {
        // SAFETY: the caller's contract.
        if let Err(why) = unsafe {
            self.field
                .reached(inputs, mem, view, app, window, (3, 60, 0x400))
        } {
            self.once(log, format!("not reached: {why}"));
        }
    }

    /// The draft, when it can be read: `Ok(None)` for nothing yet, `Err` with the reason when
    /// this reader cannot work in this client. Calls client code that updates the editor's
    /// entity, so it runs between frames ([`crate::hooks::frames::add_task`]), never in a render.
    ///
    /// # Safety
    /// `app` and `window` are the client's, between frames, on its UI thread, after
    /// [`HandlerReader::prepare`]; `inputs` are the client's own.
    pub unsafe fn fetch(
        &mut self,
        inputs: &Inputs,
        mem: &dyn Memory,
        (app, window): (usize, usize),
        log: &LogFn,
    ) -> Result<Option<String>, String> {
        if self.mode == Mode::Pinned {
            let at = self.image.start + PINNED_VTABLE + 8 * (HEADER + TEXT_SLOT);
            if mem.word(at) != Some(self.image.start + PINNED_METHOD) {
                return Err(
                    "the composer's input handler is not known in this client build".to_owned(),
                );
            }
        }
        if self.found.is_some_and(|f| !self.still(mem, &f, app)) {
            self.found = None;
        }
        // The handler is taken out of the window's state and put back around events, and a
        // new one is set every frame, so its data changes while the slot does not: the slot
        // found before is looked at again at once, before any search of memory.
        if self.found.is_none()
            && let Some(home) = self.home
            && self.still(mem, &home, app)
            && self.holds_entity(mem, &home)
        {
            self.found = Some(home);
        }
        if self.found.is_none() {
            let every = if self.tries >= SLOW_AFTER {
                SLOW_EVERY
            } else {
                SEARCH_EVERY
            };
            if self.searched.is_some_and(|t| t.elapsed() < every) {
                return Ok(None);
            }
            self.searched = Some(Instant::now());
            self.tries = self.tries.saturating_add(1);
            let all = self.locate(mem, window, app);
            for (f, weight) in &all {
                if self.candidate_lines >= CANDIDATE_LINES {
                    break;
                }
                self.candidate_lines += 1;
                let line = format!(
                    "candidate: pair at {:#x}, vtable image+{:#x}, entity at data+{:#x}, weight {weight}/{METHODS}",
                    f.loc,
                    f.vtable.wrapping_sub(self.image.start),
                    f.at
                );
                self.once(log, line);
            }
            let pinned = self.image.start + PINNED_VTABLE;
            // The handler's data holds the composer's entity only in some rounds (the handler
            // in the window's slot is replaced every frame), so a search that happens to see the
            // slot between two handlers must still find it: a pair with the pinned vtable is
            // taken even then, one with the entity first, and only called in a round whose data
            // holds the entity. A slot that never does is set aside for a while.
            let mut ours: Vec<(Found, usize)> = all
                .into_iter()
                .filter(|(f, w)| {
                    if self.mode == Mode::Pinned {
                        f.vtable == pinned
                    } else {
                        *w >= HEAVY
                    }
                })
                .collect();
            for (f, _) in &ours {
                if self.mode == Mode::Pinned && self.candidate_lines < CANDIDATE_LINES + 20 {
                    self.candidate_lines += 1;
                    let why = if self.avoid.contains(&f.loc) {
                        "set aside: its data held no composer entity for several rounds"
                    } else if f.at == usize::MAX {
                        "no composer entity in its data this round (taken, to be called only in a round that has one)"
                    } else {
                        "accepted"
                    };
                    self.once(log, format!("pinned-vtable pair at {:#x}: {why}", f.loc));
                }
            }
            ours.retain(|(f, _)| !self.avoid.contains(&f.loc));
            self.found = ours
                .into_iter()
                .max_by_key(|(f, w)| (f.at != usize::MAX, *w))
                .map(|(f, _)| f);
            if self.tries.is_multiple_of(10) {
                self.avoid.clear();
            }
            let Some(f) = self.found else {
                if self.tries == 1 || self.tries.is_power_of_two() {
                    self.once(log, format!("try {}: none found yet", self.tries));
                }
                return Ok(None);
            };
            self.tries = 0;
            self.home = Some(f);
            self.once(log, format!("found: {}", self.describe()));
            if !std::mem::replace(&mut self.dumped, true) {
                self.dump(mem, &f, log);
            }
        }
        if self.mode == Mode::Pinned
            && self
                .found
                .is_some_and(|f| f.vtable != self.image.start + PINNED_VTABLE)
        {
            return Ok(None);
        }
        let (Some(f), slot) = (
            self.found,
            match self.mode {
                Mode::Slot(slot) => slot,
                Mode::Pinned => TEXT_SLOT,
                Mode::Locate => return Ok(None),
            },
        ) else {
            return Ok(None);
        };
        // SAFETY: the caller's contract; `f` was validated just above by vtable and entity.
        unsafe { self.call(inputs, mem, (app, window), &f, slot, log) }
    }

    /// The vtable's first slots and their code, for working out which one is which.
    fn dump(&mut self, mem: &dyn Memory, f: &Found, log: &LogFn) {
        let start = self.image.start;
        let rva = move |w: usize| w.wrapping_sub(start);
        let mut line = format!(
            "vtable image+{:#x}: drop {:#x?} size {:#x?} align {:#x?}; methods image+",
            rva(f.vtable),
            mem.word(f.vtable).map(rva),
            mem.word(f.vtable + 8),
            mem.word(f.vtable + 16)
        );
        for i in 0..12 {
            if let Some(m) = mem.word(f.vtable + 8 * (HEADER + i)) {
                if !self.in_image(m) {
                    break;
                }
                line += &format!(" {:#x}", rva(m));
            }
        }
        self.once(log, line);
        for i in 0..9 {
            let Some(m) = mem
                .word(f.vtable + 8 * (HEADER + i))
                .filter(|m| self.in_image(*m))
            else {
                break;
            };
            let mut code = [0u8; 0x60];
            if mem.read(m, &mut code) {
                let hex: String = code.iter().map(|b| format!("{b:02x}")).collect();
                self.once(log, format!("slot {i} at image+{:#x}: {hex}", rva(m)));
            }
        }
        let mut data = [0u8; DATA];
        if mem.read(mem.word(f.loc).unwrap_or(0), &mut data) {
            let hex: String = data.iter().map(|b| format!("{b:02x}")).collect();
            self.once(log, format!("data: {hex}"));
        }
    }

    /// Calls the slot as `text_for_range(0..RANGE_END)` and reads the string it returns.
    ///
    /// # Safety
    /// As [`HandlerReader::read`]; the slot must be `text_for_range` in this client.
    unsafe fn call(
        &mut self,
        inputs: &Inputs,
        mem: &dyn Memory,
        (app, window): (usize, usize),
        f: &Found,
        slot: usize,
        log: &LogFn,
    ) -> Result<Option<String>, String> {
        // The slot is read fresh every round (the handler in it is replaced every frame). It
        // is called only if its data holds the entity it edits (the composer's, else any of this
        // app's): a pair whose data holds none is a dropped or stale handler, and calling one
        // crashed the client. That entity must also be in the entity map.
        let mut data = [0u8; DATA];
        let seen = mem
            .word(f.loc)
            .filter(|d| mem.read(*d, &mut data))
            .and_then(|_| {
                self.field
                    .entity_in(&data)
                    .or_else(|| self.field.any_entity_in(&data))
            });
        let editor = seen.map(|(_, id)| id);
        // SAFETY: the caller's contract.
        let present = editor.and_then(|id| unsafe { self.field.entity_present(app, id) });
        if present != Some(true) {
            self.skipped += 1;
            if self.skipped <= 3 || self.skipped.is_power_of_two() {
                self.once(
                    log,
                    format!(
                        "skipped call {} (entity in the handler's data: {seen:x?}, in the entity map: {present:?})",
                        self.skipped
                    ),
                );
            }
            // The data of this round holds no composer entity (the slot is between two
            // handlers): wait for the next round; a slot that stays so is not the one.
            self.stale += 1;
            if self.stale >= STALE_ROUNDS {
                self.avoid.insert(f.loc);
                self.found = None;
                self.home = None;
                self.stale = 0;
            }
            return Ok(None);
        }
        self.stale = 0;
        let (Some(this), Some(method)) = (
            mem.word(f.loc),
            mem.word(f.vtable + 8 * (HEADER + slot))
                .filter(|m| self.in_image(*m)),
        ) else {
            return Ok(None);
        };
        let mut adjusted = [0usize; 4];
        let mut out = [0usize; 3];
        self.calls += 1;
        if self.calls <= LOGGED_CALLS {
            log(&format!(
                "input handler: call {} of slot {slot} (editor entity present, end {RANGE_END})",
                self.calls
            ));
        }
        // SAFETY: the caller's contract; the arguments are those of `InputHandler::text_for_range`
        // (the result by pointer, `&mut self`, the range's two words, the adjusted range by
        // reference, then the window and app).
        unsafe {
            let call: TextForRange = std::mem::transmute(method);
            call(
                out.as_mut_ptr() as usize,
                this,
                0,
                RANGE_END,
                adjusted.as_mut_ptr() as usize,
                window,
                app,
            );
        }
        let [cap, ptr, len] = out;
        if self.calls <= LOGGED_CALLS {
            log(&format!(
                "input handler: call {} returned capacity {cap:#x}, pointer {ptr:#x}, length {len:#x}",
                self.calls
            ));
        }
        if cap == NONE {
            self.once(log, "text_for_range returned None".to_owned());
            return Ok(None);
        }
        if len > cap || cap >= TEXT_LIMIT * 4 || (len > 0 && !pointer_like_byte(ptr)) {
            return Err(format!(
                "slot {slot} did not return a string (capacity {cap:#x}, pointer {ptr:#x}, length {len:#x})"
            ));
        }
        let mut bytes = vec![0u8; len];
        let read = len == 0 || mem.read(ptr, &mut bytes);
        if cap > 0 {
            // SAFETY: a `String` the client's allocator made, handed over by value.
            unsafe { (inputs.dealloc)(ptr, cap, 1) };
        }
        if !read {
            return Err(format!("slot {slot}: the returned text is not readable"));
        }
        String::from_utf8(bytes)
            .map(Some)
            .map_err(|_| format!("slot {slot}: the returned text is not UTF-8"))
    }
}

/// Whether `cell` is the `Weak<AppCell>` a `PlatformInputHandler` of this app holds in its first
/// word: a heap pointer a little below the `&mut App` the client's code derives from it (the
/// wrapper at image+0x9de5d00 passes `cell + 0x80` on as the app).
fn is_app_cell(cell: usize, app: usize) -> bool {
    pointer_like(cell) && app > cell && app - cell < 0x1000
}

fn pointer_like_byte(word: usize) -> bool {
    word > 0x1_0000 && word < 0x8000_0000_0000
}

/// The running exe's mapped image.
#[cfg(windows)]
fn image_range() -> Option<Range<usize>> {
    use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
    // SAFETY: a null name is the host exe, mapped for the life of the process; its headers are in
    // the first page.
    unsafe {
        let base = GetModuleHandleW(std::ptr::null()) as usize;
        if base == 0 {
            return None;
        }
        let nt = base + std::ptr::read_unaligned((base + 0x3c) as *const u32) as usize;
        let size = std::ptr::read_unaligned((nt + 0x18 + 0x38) as *const u32) as usize;
        Some(base..base + size)
    }
}

#[cfg(not(windows))]
fn image_range() -> Option<Range<usize>> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_mode_is_a_slot_number_or_locate() {
        assert_eq!(Mode::from_env_for(Some("locate")), Some(Mode::Locate));
        assert_eq!(Mode::from_env_for(Some("2")), Some(Mode::Slot(2)));
        assert_eq!(Mode::from_env_for(Some("pinned")), Some(Mode::Pinned));
        assert_eq!(Mode::from_env_for(Some("x")), None);
    }
}
