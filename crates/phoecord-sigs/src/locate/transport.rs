//! The in-process transport's hook targets that the other locators do not cover: the gateway's
//! frame inflater and per-frame handler, its outgoing encoder and `send_text`, and the two
//! functions a window's next-frame callback is asked for with.
//!
//! Each is anchored on a fact of the code that holds on every desktop build checked (0.1.0.2208 and
//! 0.1.0.2498): a log or redaction string only that code loads, who calls whom, and the shape of a
//! function's opening. Nothing here is a byte pattern of one build.

use crate::{
    Found,
    index::{Func, Index, Op, Step},
    one,
};

/// Logged by the wrapper that inflates one gateway frame and hands its text to the per-frame
/// handler, when the `zstd-stream` decoder fails.
const ZSTD_FAILED: &[u8] = b"gateway: zstd-stream failed";
/// Logged by the function that encodes a background gateway command and sends it.
const BACKGROUND_DROPPED: &[u8] = b"gateway: background request dropped";
/// The redacted URL the connection's text sender logs; its only caller is `send_text`.
const TOKEN_REDACTED: &[u8] = b"/d/token<token>";
/// The per-frame handler is the wrapper's one large callee (7.5 KB and more on the builds seen).
const FRAME_HANDLER_MIN: usize = 0x1000;

/// x86-64 registers by `iced_x86` number.
const RCX: u8 = 1;
const RDX: u8 = 2;
const RSI: u8 = 6;
const R8: u8 = 8;
const R9: u8 = 9;

/// The incoming gateway path: the inflater and the per-frame handler, both called by the wrapper
/// that logs [`ZSTD_FAILED`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct GatewayFrames {
    /// Inflates one frame into its JSON text: the wrapper's first call.
    pub inflate: usize,
    /// The per-frame handler that delivers the text: the wrapper's one large callee.
    pub frame: usize,
}

/// The one function loading `needle` at its start.
fn loader_of<'ix>(ix: &'ix Index<'ix>, needle: &[u8], what: &str) -> Found<Func<'ix>> {
    let anchors = ix.text(needle);
    let mut loaders = Vec::new();
    for at in anchors {
        loaders.extend(ix.loaders(at..at + 1).iter().map(|func| func.start));
    }
    loaders.sort_unstable();
    loaders.dedup();
    ix.func(one(what, &loaders)?)
}

/// Distinct callees of `func` that are functions, in call order.
fn callees(ix: &Index<'_>, func: &Func<'_>) -> Vec<usize> {
    let mut seen = Vec::new();
    for callee in func.calls() {
        if ix.image.is_function(callee) && !seen.contains(&callee) {
            seen.push(callee);
        }
    }
    seen
}

pub fn gateway_frames(ix: &Index<'_>) -> Found<GatewayFrames> {
    let wrapper = loader_of(ix, ZSTD_FAILED, "zstd-stream wrapper")?;
    let called = callees(ix, &wrapper);
    let inflate = *called
        .first()
        .ok_or_else(|| format!("{wrapper:?} calls nothing"))?;
    let big = called
        .iter()
        .copied()
        .filter(|&callee| ix.func(callee).is_ok_and(|f| f.size() >= FRAME_HANDLER_MIN))
        .collect::<Vec<_>>();
    let frame = one("per-frame handler", &big)?;
    if frame == inflate {
        return Err(format!("{inflate:#x} is both the inflater and the handler"));
    }
    if ix.func(inflate)?.callers().len() != 1 {
        return Err(format!("inflater {inflate:#x} has other callers"));
    }
    Ok(GatewayFrames { inflate, frame })
}

/// The outgoing frame encoder: the first call of the function that logs [`BACKGROUND_DROPPED`],
/// which calls it on both of its paths.
pub fn gateway_send(ix: &Index<'_>) -> Found<usize> {
    let sender = loader_of(ix, BACKGROUND_DROPPED, "background request sender")?;
    let calls = sender
        .calls()
        .into_iter()
        .filter(|&callee| ix.image.is_function(callee))
        .collect::<Vec<_>>();
    let encoder = *calls
        .first()
        .ok_or_else(|| format!("{sender:?} calls nothing"))?;
    if calls.iter().filter(|&&callee| callee == encoder).count() < 2 {
        return Err(format!("{sender:?} calls {encoder:#x} only once"));
    }
    Ok(encoder)
}

/// The connection loop's `send_text`: the only caller of the text sender that logs the redacted
/// [`TOKEN_REDACTED`] URL.
pub fn gateway_send_text(ix: &Index<'_>) -> Found<usize> {
    let sender = loader_of(ix, TOKEN_REDACTED, "redacted token sender")?;
    let callers = sender
        .callers()
        .iter()
        .map(|func| func.start)
        .collect::<Vec<_>>();
    one("send_text", &callers)
}

/// What asking a window for one more frame needs (task 2.4.9's motion).
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct FrameRequests {
    /// `frame_schedule(window, word)`: boxes a 16-byte closure and pushes it on the window's
    /// next-frame list.
    pub schedule: usize,
    /// Offset in a `Window` of its next-frame callbacks, as `schedule` reads it.
    pub callbacks: usize,
    /// The closure's vtable: drop, size `0x10`, align 8, `call_once`.
    pub closure_vtable: usize,
    /// `App::notify(app, index, version)`.
    pub notify: usize,
}

/// The `Window` field `steps` reads through the window argument and then checks for a borrow
/// (`cmp qword [list + 0x10], 0`): `mov rsi, rcx; …; mov r, [rsi + disp]; cmp [r + 0x10], 0`.
fn callbacks_read(steps: &[Step]) -> Option<usize> {
    let window = steps
        .iter()
        .any(|step| step.op == Op::Move { dst: RSI, src: RCX });
    if !window {
        return None;
    }
    steps
        .windows(2)
        .find_map(|pair| match (pair[0].op, pair[1].op) {
            (
                Op::Load {
                    reg,
                    base: RSI,
                    offset,
                    size: 8,
                },
                Op::CmpMem {
                    base,
                    offset: 0x10,
                    size: 8,
                    value: 0,
                },
            ) if base == reg && offset >= 0x1000 => usize::try_from(offset).ok(),
            _ => None,
        })
}

/// `frame_schedule`: of the siblings that read the window's next-frame list, the one that
/// allocates its closure as `alloc(0x10, 8)` through the host allocator `alloc`. `App::notify` is
/// then the callee of the closure's `call_once`'s second callee that reshuffles its two `u32`
/// arguments (`mov r9d, r8d; mov r8d, edx`).
pub fn frame_requests(ix: &Index<'_>, alloc: usize) -> Found<FrameRequests> {
    const HEAD: usize = 40;
    let mut found = Vec::new();
    for site in ix.call_sites(alloc) {
        let Some(func) = ix.function(site) else {
            continue;
        };
        if site - func.start > 0x80 {
            continue;
        }
        let head = func.head(HEAD);
        let Some(at) = head.iter().position(|step| step.at == site) else {
            continue;
        };
        let sized = head[..at].iter().rev().take(3).any(|step| {
            step.op
                == Op::Imm {
                    reg: RCX,
                    value: 0x10,
                }
        }) && head[..at]
            .iter()
            .rev()
            .take(3)
            .any(|step| step.op == Op::Imm { reg: RDX, value: 8 });
        if let (true, Some(callbacks)) = (sized, callbacks_read(&head[..at])) {
            found.push((func.start, callbacks));
        }
    }
    found.sort_unstable();
    found.dedup();
    let (schedule, callbacks) = one("frame_schedule", &found)?;
    let image = ix.image;
    let vtables = ix
        .func(schedule)?
        .loads()
        .into_iter()
        .filter(|&vtable| {
            let read = |at: usize| image.read_usize(vtable.checked_add(at)?);
            read(8) == Some(0x10)
                && read(16) == Some(8)
                && read(24).is_some_and(|call| image.is_function(call))
        })
        .collect::<Vec<_>>();
    let mut vtables = vtables;
    vtables.sort_unstable();
    vtables.dedup();
    let closure_vtable = one("frame closure vtable", &vtables)?;
    let call_once = image
        .read_usize(closure_vtable + 24)
        .ok_or("closure vtable unreadable")?;
    let call_once = ix.func(call_once)?;
    let outer = *callees(ix, &call_once)
        .get(1)
        .ok_or_else(|| format!("call_once {call_once:?} makes no second call"))?;
    let outer = ix.func(outer)?;
    let notifies = callees(ix, &outer)
        .into_iter()
        .filter(|&callee| {
            ix.func(callee).is_ok_and(|func| {
                let head = func.head(16);
                head.windows(2).any(|pair| {
                    pair[0].op == Op::Move { dst: R9, src: R8 }
                        && pair[1].op == Op::Move { dst: R8, src: RDX }
                })
            })
        })
        .collect::<Vec<_>>();
    let notify = one("App::notify", &notifies)?;
    Ok(FrameRequests {
        schedule,
        callbacks,
        closure_vtable,
        notify,
    })
}
