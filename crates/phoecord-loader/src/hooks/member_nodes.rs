//! The marks after a member's name in the member list on Discord 2.0.x, where a row is a tree of
//! the client's UI nodes, not a GPUI view (`MemberRowView` is gone).
//!
//! The row renderer (the function formatting `member-{}-{}`) builds the name with the member name
//! builder, `builder(user_id, ..) -> node`, and adds that node to the row with
//! `add(row, &parts) -> row` (`phoecord_sigs::table::views::member_nodes`). Each call of the
//! builder is pointed at [`builder_detour`], which notes the user id on this thread, and each call
//! of `add` at [`add_detour`], which runs the add and then appends PhoeCord's marks to the row as
//! text nodes, with the message header's own node functions (`node_new`, `text_color`,
//! `push_text`, `child_node`). The approach follows the member decorations of an upstream
//! Phoenix mod (EUPL-1.2).
//!
//! What is drawn comes from the same plugin state the 0.1.0.2498 member-row surfaces read:
//! ForceOwnerCrown's crown and ShowHiddenThings' timeout mark ([`crate::ui::name::style`]) and
//! PlatformIndicators' platforms ([`crate::hooks::member_row::presence`]).

use crate::ui::name::Icon;
use phoecord_plugins::platform_indicators::{Indicator, Status};

/// One piece of text after the name, in `color` (`0xRRGGBBAA`) or the row's own.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Piece {
    pub text: String,
    pub color: Option<u32>,
}

/// The longest text a node holds inline: what is appended is cut to it.
pub const INLINE: usize = 23;

/// The colour of a platform indicator's glyph, by its status (Discord's own status colours).
pub fn status_rgba(status: Status) -> u32 {
    match status {
        Status::Online => 0x23a5_5aff,
        Status::Idle => 0xf0b2_32ff,
        Status::DoNotDisturb => 0xf23f_43ff,
    }
}

/// The pieces after a member's name: a space, the name marks, then one glyph per platform the
/// member is on, in its status colour. Empty when there is nothing to show.
pub fn pieces(marks: &[Icon], platforms: &[Indicator]) -> Vec<Piece> {
    let mut out = Vec::new();
    if marks.is_empty() && platforms.is_empty() {
        return out;
    }
    let mut lead = String::from(" ");
    for mark in marks {
        lead.push_str(mark.glyph());
    }
    out.push(Piece {
        text: lead,
        color: None,
    });
    for indicator in platforms {
        out.push(Piece {
            text: crate::hooks::member_row::platform_glyph(indicator.platform).to_owned(),
            color: Some(status_rgba(indicator.status)),
        });
    }
    out
}

/// The 24 bytes of the client's node text (a `SmolStr` held inline: its length, then the bytes),
/// which owns nothing, so the client's drop of it frees nothing. Text longer than [`INLINE`]
/// bytes is cut at a character boundary.
pub fn inline_text(text: &str) -> [u8; 24] {
    let mut end = text.len().min(INLINE);
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    let mut raw = [0u8; 24];
    raw[0] = end as u8;
    raw[1..=end].copy_from_slice(&text.as_bytes()[..end]);
    raw
}

#[cfg(all(windows, target_arch = "x86_64"))]
pub use install::{Decorate, Explain, NodeFns, prepare};

/// What the plugins know about one member row, for the log of the first rows.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct RowFacts {
    /// The server whose member list is shown: the one the server list has open
    /// (`hooks::open_server::current`).
    pub guild: Option<u64>,
    /// Its owner, when the gateway said so.
    pub owner: Option<u64>,
    pub crown_on: bool,
    pub timeouts_on: bool,
    pub timed_out: bool,
    pub platforms_on: bool,
    /// How many platforms PlatformIndicators knows the member on.
    pub platforms: usize,
}

/// Why `user`'s row gets what it gets: one clause per plugin that is on.
pub fn explain_row(user: u64, facts: RowFacts) -> String {
    let mut why = Vec::new();
    if facts.crown_on || facts.timeouts_on {
        match facts.guild {
            None => why.push("no open server (Home, or the server list not read)".to_owned()),
            Some(guild) => why.push(format!("server {guild}")),
        }
    }
    if facts.crown_on && facts.guild.is_some() {
        why.push(match facts.owner {
            None => "owner unknown".to_owned(),
            Some(owner) if owner == user => "the owner: crown".to_owned(),
            Some(owner) => format!("not the owner ({owner})"),
        });
    }
    if !facts.crown_on {
        why.push("crown off".to_owned());
    }
    if facts.timeouts_on && facts.guild.is_some() {
        let timeout = if facts.timed_out {
            "timed out"
        } else {
            "no timeout"
        };
        why.push(timeout.to_owned());
    }
    if !facts.timeouts_on {
        why.push("timeouts off".to_owned());
    }
    why.push(if facts.platforms_on {
        format!("{} platform(s)", facts.platforms)
    } else {
        "platforms off".to_owned()
    });
    why.join(", ")
}

#[cfg(all(windows, target_arch = "x86_64"))]
mod install {
    use super::{Piece, inline_text};
    use crate::hook::HookError;
    use crate::hooks::guard::{Breaker, LogFn};
    use std::cell::Cell;
    use std::ffi::c_void;
    use std::sync::OnceLock;
    use std::sync::atomic::{AtomicU32, Ordering};

    /// `builder(user_id, ..) -> node`: four registers and up to four stack words are passed on;
    /// the spare ones are the caller's own stack, which the builder never reads.
    type BuilderFn =
        unsafe extern "C" fn(u64, usize, usize, usize, usize, usize, usize, usize) -> *mut c_void;
    /// `add(row, &parts) -> row`.
    type AddFn = unsafe extern "C" fn(*mut c_void, *mut c_void) -> *mut c_void;
    type ChildNodeFn = unsafe extern "C" fn(*mut c_void, *mut c_void) -> *mut c_void;
    type NodeNewFn = unsafe extern "C" fn() -> *mut c_void;
    type TextColorFn = unsafe extern "C" fn(*mut c_void, u32) -> *mut c_void;
    type PushTextFn = unsafe extern "C" fn(*mut c_void, *const [u8; 24]) -> *mut c_void;

    /// What to draw after a member's name, from the user id.
    pub type Decorate = Box<dyn Fn(u64) -> Vec<Piece> + Send + Sync>;
    /// Why a member's row gets what it gets (the server, its owner, a timeout), for the log of the
    /// first rows.
    pub type Explain = Box<dyn Fn(u64) -> String + Send + Sync>;

    /// The client's node functions, as absolute addresses.
    #[derive(Clone, Copy, Debug)]
    pub struct NodeFns {
        pub child_node: usize,
        pub node_new: usize,
        pub text_color: usize,
        pub push_text: usize,
    }

    struct State {
        builder: BuilderFn,
        adds: [Option<AddFn>; ADDS],
        child_node: ChildNodeFn,
        node_new: NodeNewFn,
        text_color: TextColorFn,
        push_text: PushTextFn,
        decorate: Decorate,
        explain: Explain,
        log: LogFn,
        breaker: Breaker,
    }

    /// How many distinct members' rows are logged with [`Explain`].
    const ROWS_SAID: usize = 20;
    /// The members logged so far.
    static SAID: std::sync::Mutex<Vec<u64>> = std::sync::Mutex::new(Vec::new());

    /// One detour per call adding a name, as each may call its own copy of `add`.
    const ADDS: usize = 4;
    /// The most builder calls hooked.
    const SITES: usize = 8;
    /// Snowflakes from 2015 on are far above this; anything below is not a user id.
    const MIN_SNOWFLAKE: u64 = 1 << 40;

    static STATE: OnceLock<State> = OnceLock::new();
    static LOGGED: AtomicU32 = AtomicU32::new(0);
    const LOG_FIRST_ROW: u32 = 1;
    const LOG_FIRST_MARK: u32 = 2;

    thread_local! {
        /// The user id the name builder last took on this thread, until the row adds that name.
        static BUILT_FOR: Cell<u64> = const { Cell::new(0) };
    }

    fn once(state: &State, bit: u32, line: impl FnOnce() -> String) {
        if LOGGED.fetch_or(bit, Ordering::Relaxed) & bit == 0 {
            (state.log)(&line());
        }
    }

    /// Points every call of the name builder at [`builder_detour`] and every call adding the name
    /// at [`add_detour`]. Returns how many calls were pointed.
    ///
    /// # Safety
    /// `builder` must be the member name builder, `sites` `call rel32`s of it reading at most
    /// `stack_args <= 4` stack words, `adds` `call rel32`s of two-argument adds of a node to a
    /// row, and `fns` the client's node functions with the signatures above.
    #[expect(
        clippy::too_many_arguments,
        reason = "the located sites, the client's functions and the two callbacks"
    )]
    pub unsafe fn prepare(
        builder: usize,
        stack_args: usize,
        sites: &[usize],
        adds: &[usize],
        fns: NodeFns,
        decorate: Decorate,
        explain: Explain,
        log: LogFn,
    ) -> Result<usize, HookError> {
        if stack_args > 4 || sites.len() > SITES || adds.len() > ADDS {
            return Err(HookError::Detour(format!(
                "{} builder calls, {} adds, {stack_args} stack arguments: more than the hook passes on",
                sites.len(),
                adds.len()
            )));
        }
        let mut originals = [None; ADDS];
        // The adds' own targets, read before any call is pointed elsewhere.
        for (slot, &site) in originals.iter_mut().zip(adds) {
            let target = call_target(site).ok_or_else(|| {
                HookError::Detour(format!("{site:#x} is not a call rel32 of the name add"))
            })?;
            // SAFETY: the caller's contract: a two-argument add.
            *slot = Some(unsafe { std::mem::transmute::<usize, AddFn>(target) });
        }
        // SAFETY: the caller's contract for each address and signature.
        let state = unsafe {
            State {
                builder: std::mem::transmute::<usize, BuilderFn>(builder),
                adds: originals,
                child_node: std::mem::transmute::<usize, ChildNodeFn>(fns.child_node),
                node_new: std::mem::transmute::<usize, NodeNewFn>(fns.node_new),
                text_color: std::mem::transmute::<usize, TextColorFn>(fns.text_color),
                push_text: std::mem::transmute::<usize, PushTextFn>(fns.push_text),
                decorate,
                explain,
                log,
                breaker: Breaker::new("member_nodes"),
            }
        };
        if STATE.set(state).is_err() {
            return Err(HookError::Detour("member nodes already prepared".into()));
        }
        let mut pointed = 0;
        for &site in sites {
            // SAFETY: a `call rel32` of the builder (caller's contract); the detour takes and
            // forwards its arguments.
            let old = unsafe {
                crate::hooks::context_menu::redirect_call(
                    site,
                    builder_detour as *const () as usize,
                )
            }?;
            if old != builder {
                return Err(HookError::Detour(format!(
                    "{site:#x} called {old:#x}, not the name builder"
                )));
            }
            pointed += 1;
        }
        let detours: [usize; ADDS] = [
            add_detour::<0> as *const () as usize,
            add_detour::<1> as *const () as usize,
            add_detour::<2> as *const () as usize,
            add_detour::<3> as *const () as usize,
        ];
        for (&site, detour) in adds.iter().zip(detours) {
            // SAFETY: a `call rel32` of a two-argument add (caller's contract); the detour calls
            // that add (kept above) with both arguments.
            unsafe { crate::hooks::context_menu::redirect_call(site, detour) }?;
            pointed += 1;
        }
        Ok(pointed)
    }

    /// The target of the `call rel32` at `site`.
    fn call_target(site: usize) -> Option<usize> {
        use crate::hooks::abi::Memory;
        let mut b = [0u8; 5];
        if !crate::hooks::detour::ProcessMemory.read(site, &mut b) || b[0] != 0xE8 {
            return None;
        }
        let rel = i32::from_le_bytes([b[1], b[2], b[3], b[4]]);
        (site + 5).checked_add_signed(rel as isize)
    }

    /// Notes the user id the name builder takes, then runs it with every argument as it came.
    unsafe extern "C" fn builder_detour(
        user_id: u64,
        a1: usize,
        a2: usize,
        a3: usize,
        a4: usize,
        a5: usize,
        a6: usize,
        a7: usize,
    ) -> *mut c_void {
        let Some(state) = STATE.get() else {
            return std::ptr::null_mut();
        };
        BUILT_FOR.set(user_id);
        // SAFETY: forwards the builder's own arguments.
        unsafe { (state.builder)(user_id, a1, a2, a3, a4, a5, a6, a7) }
    }

    /// Adds the built name to the row, then PhoeCord's marks for the user the builder took.
    unsafe extern "C" fn add_detour<const SITE: usize>(
        row: *mut c_void,
        parts: *mut c_void,
    ) -> *mut c_void {
        let Some(state) = STATE.get() else {
            return row;
        };
        let Some(add) = state.adds[SITE] else {
            return row;
        };
        // SAFETY: forwards the add's own arguments.
        let row = unsafe { add(row, parts) };
        let user = BUILT_FOR.replace(0);
        if user < MIN_SNOWFLAKE || row.is_null() {
            return row;
        }
        once(state, LOG_FIRST_ROW, || {
            "member nodes: first member row built".to_owned()
        });
        state
            .breaker
            .guard(&state.log, || row, || append(state, row, user))
    }

    /// Logs, for the first [`ROWS_SAID`] members, what their row got and why.
    fn say_row(state: &State, user: u64, pieces: &[Piece]) {
        let Ok(mut said) = SAID.try_lock() else {
            return;
        };
        if said.len() >= ROWS_SAID || said.contains(&user) {
            return;
        }
        said.push(user);
        let n = said.len();
        drop(said);
        let drawn: String = pieces.iter().map(|p| p.text.as_str()).collect();
        let drawn = if drawn.trim().is_empty() {
            "nothing".to_owned()
        } else {
            format!("{:?}", drawn.trim())
        };
        (state.log)(&format!(
            "member nodes: row {n}/{ROWS_SAID} user {user}: appended {drawn} ({})",
            (state.explain)(user)
        ));
    }

    /// Appends `user`'s pieces to `row` as text nodes; returns the row's handle.
    fn append(state: &State, mut row: *mut c_void, user: u64) -> *mut c_void {
        let pieces = (state.decorate)(user);
        say_row(state, user, &pieces);
        if pieces.is_empty() {
            return row;
        }
        once(state, LOG_FIRST_MARK, || {
            format!(
                "member nodes: first marks appended ({} pieces)",
                pieces.len()
            )
        });
        for piece in pieces {
            let text = inline_text(&piece.text);
            // SAFETY: on the render thread inside the row renderer, where the client makes its own
            // nodes; each call takes a live handle and returns one, and `push_text` moves 24 bytes
            // of an inline text that owns nothing.
            unsafe {
                let mut node = (state.node_new)();
                if node.is_null() {
                    break;
                }
                if let Some(rgba) = piece.color {
                    node = (state.text_color)(node, rgba);
                    if node.is_null() {
                        break;
                    }
                }
                node = (state.push_text)(node, &raw const text);
                if node.is_null() {
                    break;
                }
                let next = (state.child_node)(row, node);
                if next.is_null() {
                    break;
                }
                row = next;
            }
        }
        row
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use phoecord_plugins::platform_indicators::Platform;

    #[test]
    fn a_row_says_why_it_got_no_crown() {
        let on = RowFacts {
            crown_on: true,
            timeouts_on: true,
            platforms_on: false,
            ..RowFacts::default()
        };
        assert_eq!(
            explain_row(7, on),
            "no open server (Home, or the server list not read), platforms off"
        );
        let known = RowFacts {
            guild: Some(5),
            ..on
        };
        assert_eq!(
            explain_row(7, known),
            "server 5, owner unknown, no timeout, platforms off"
        );
        let owner = RowFacts {
            owner: Some(7),
            timed_out: true,
            ..known
        };
        assert_eq!(
            explain_row(7, owner),
            "server 5, the owner: crown, timed out, platforms off"
        );
        assert!(explain_row(8, owner).contains("not the owner (7)"));
        let off = RowFacts {
            platforms_on: true,
            platforms: 2,
            ..RowFacts::default()
        };
        assert_eq!(
            explain_row(7, off),
            "crown off, timeouts off, 2 platform(s)"
        );
    }

    #[test]
    fn nothing_to_show_appends_nothing() {
        assert!(pieces(&[], &[]).is_empty());
    }

    #[test]
    fn marks_lead_and_platforms_follow_in_their_colours() {
        let p = pieces(
            &[Icon::Crown, Icon::Timeout],
            &[Indicator {
                platform: Platform::Mobile,
                status: Status::Idle,
            }],
        );
        assert_eq!(p[0].text, " 👑⏱");
        assert_eq!(p[0].color, None);
        assert_eq!(p[1].text, "📱");
        assert_eq!(p[1].color, Some(0xf0b2_32ff));
        // Platforms alone still get the space before them.
        let only = pieces(
            &[],
            &[Indicator {
                platform: Platform::Desktop,
                status: Status::Online,
            }],
        );
        assert_eq!(only[0].text, " ");
        assert_eq!(only[1].color, Some(0x23a5_5aff));
    }

    #[test]
    fn node_text_is_inline_and_cut_at_a_character() {
        let t = inline_text(" 👑");
        assert_eq!(t[0], 5);
        assert_eq!(&t[1..6], " 👑".as_bytes());
        assert!(t[6..].iter().all(|b| *b == 0));
        // 6 crowns are 24 bytes: cut to 5 (20 bytes), never inside one.
        let long = inline_text(&"👑".repeat(6));
        assert_eq!(long[0], 20);
        assert!(std::str::from_utf8(&long[1..21]).is_ok());
        assert_eq!(inline_text("")[0], 0);
    }
}
