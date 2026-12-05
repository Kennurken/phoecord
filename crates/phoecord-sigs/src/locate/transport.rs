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

/// The literal `ClientState`'s `Serialize` impl loads: the struct name, then its first field.
const CLIENT_STATE: &[u8] = b"ClientStateguild_versions";

/// The `ClientState` serializer `IDENTIFY`'s builder calls: the only function loading the literal
/// that starts with the struct's name and its first field.
pub fn client_state(ix: &Index<'_>) -> Found<usize> {
    loader_of(ix, CLIENT_STATE, "ClientState serializer").map(|func| func.start)
}

/// `bytes`'s static `Bytes` vtable, `[clone, to_vec, to_mut, is_unique, drop]`: the one whose
/// `clone` loads the vtable itself (a static `Bytes` clones into another static one), whose
/// `is_unique` is `xor eax, eax; ret` and whose `drop` is a bare `ret`. The shared and promotable
/// vtables' `drop`s free memory; nothing else has this shape.
pub fn bytes_static(ix: &Index<'_>) -> Found<usize> {
    let image = ix.image;
    let starts_with = |addr: usize, code: &[u8]| {
        image
            .read(addr, code.len())
            .is_some_and(|bytes| bytes == code)
    };
    // `clone` is a leaf without unwind data, so the index has not decoded it: its first
    // instructions are read here, and one of them must load the vtable.
    let loads_itself = |clone: usize, vtable: usize| {
        image.read(clone, 0x20).is_some_and(|code| {
            crate::x86::disasm(code, clone, 8)
                .iter()
                .any(|line| line.target == Some(vtable))
        })
    };
    let mut found = Vec::new();
    for seg in image.segments.iter().filter(|seg| !seg.executable) {
        let words = seg.bytes.len() / 8;
        for i in 0..words.saturating_sub(4) {
            let vtable = seg.addr + i * 8;
            let read = |at: usize| image.read_usize(vtable + at);
            let (Some(drop), Some(is_unique)) = (read(32), read(24)) else {
                continue;
            };
            if !(image.is_code(drop)
                && starts_with(drop, &[0xC3])
                && starts_with(is_unique, &[0x31, 0xC0, 0xC3]))
            {
                continue;
            }
            let fns = [read(0), read(8), read(16)];
            if fns.iter().all(|f| f.is_some_and(|f| image.is_code(f)))
                && fns[0].is_some_and(|clone| loads_itself(clone, vtable))
            {
                found.push(vtable);
            }
        }
    }
    one("static Bytes vtable", &found)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::image::{DataHits, Format, Image, Pdata, Segment};
    use crate::index::Isa;
    use std::borrow::Cow;

    const BASE: usize = 0x1_4000_0000;
    const TEXT: usize = BASE + 0x1000;
    const RDATA: usize = BASE + 0x8000;
    const PDATA: usize = BASE + 0x9000;

    /// A made-up Win64 image: `functions` laid out in `.text` at their RVAs, the anchor strings in
    /// `.rdata`, and a `.pdata` entry per function.
    struct Mock {
        text: Vec<u8>,
        rdata: Vec<u8>,
        funcs: Vec<(usize, usize)>,
    }

    impl Mock {
        fn new() -> Mock {
            Mock {
                text: vec![0xCC; 0x6000],
                rdata: vec![0; 0x400],
                funcs: Vec::new(),
            }
        }

        /// A string in `.rdata`; its address.
        fn string(&mut self, at: usize, s: &[u8]) -> usize {
            self.rdata[at..at + s.len()].copy_from_slice(s);
            RDATA + at
        }

        /// A function at `addr` made of `code`, padded with `nop`s to `size` and ending in `ret`.
        fn func(&mut self, addr: usize, size: usize, code: &[Insn]) {
            let mut bytes = Vec::new();
            for insn in code {
                let ip = addr + bytes.len();
                match *insn {
                    Insn::Call(to) => {
                        bytes.push(0xE8);
                        bytes.extend(rel32(ip + 5, to));
                    }
                    Insn::LeaRdx(to) => {
                        bytes.extend([0x48, 0x8D, 0x15]);
                        bytes.extend(rel32(ip + 7, to));
                    }
                    Insn::Raw(raw) => bytes.extend_from_slice(raw),
                }
            }
            bytes.resize(size - 1, 0x90);
            bytes.push(0xC3);
            let at = addr - TEXT;
            self.text[at..at + size].copy_from_slice(&bytes);
            self.funcs.push((addr, addr + size));
        }

        fn image(&self) -> Image<'_> {
            let mut funcs = self.funcs.clone();
            funcs.sort_unstable();
            let mut pdata = Vec::new();
            for (start, end) in funcs {
                pdata.extend(((start - BASE) as u32).to_le_bytes());
                pdata.extend(((end - BASE) as u32).to_le_bytes());
                pdata.extend(0u32.to_le_bytes());
            }
            let len = pdata.len();
            let seg = |addr, bytes: Vec<u8>, executable| Segment {
                addr,
                bytes: Cow::Owned(bytes),
                executable,
                writable: false,
            };
            Image {
                path: "mock.exe".into(),
                format: Format::Pe,
                build_id: None,
                segments: vec![
                    seg(TEXT, self.text.clone(), true),
                    seg(RDATA, self.rdata.clone(), false),
                    seg(PDATA, pdata, false),
                ],
                eh_frame_hdr: None,
                arm_exidx: None,
                pdata: Pdata::new(0x8664, BASE, PDATA, len),
                pointer_width: 8,
                function_starts: None,
                data_hits: DataHits::default(),
            }
        }
    }

    #[derive(Clone, Copy)]
    enum Insn {
        Call(usize),
        LeaRdx(usize),
        Raw(&'static [u8]),
    }

    fn rel32(next: usize, to: usize) -> [u8; 4] {
        i32::try_from(to as isize - next as isize)
            .unwrap()
            .to_le_bytes()
    }

    /// The gateway's shapes as both checked builds have them, at made-up addresses.
    fn gateway() -> Mock {
        let mut m = Mock::new();
        let zstd = m.string(0x00, b"gateway: zstd-stream failed; reconnecting");
        let dropped = m.string(0x40, b"gateway: background request dropped");
        let token = m.string(0x80, b"/d/token<token>");
        let (wrapper, inflate, handler) = (TEXT, TEXT + 0x100, TEXT + 0x1000);
        m.func(
            wrapper,
            0x40,
            &[Insn::Call(inflate), Insn::LeaRdx(zstd), Insn::Call(handler)],
        );
        m.func(inflate, 0x20, &[]);
        m.func(handler, 0x1200, &[]);
        let (sender, encoder) = (TEXT + 0x200, TEXT + 0x300);
        m.func(
            sender,
            0x40,
            &[
                Insn::Call(encoder),
                Insn::LeaRdx(dropped),
                Insn::Call(encoder),
            ],
        );
        m.func(encoder, 0x20, &[]);
        let (send_text, text_sender) = (TEXT + 0x400, TEXT + 0x500);
        m.func(send_text, 0x20, &[Insn::Call(text_sender)]);
        m.func(text_sender, 0x20, &[Insn::LeaRdx(token)]);
        m
    }

    #[test]
    fn the_gateway_targets_are_found_by_their_strings_and_calls() {
        let m = gateway();
        let image = m.image();
        let ix = Index::new(&image, Isa::X86_64 { win64: true });
        assert_eq!(
            gateway_frames(&ix),
            Ok(GatewayFrames {
                inflate: TEXT + 0x100,
                frame: TEXT + 0x1000,
            })
        );
        assert_eq!(gateway_send(&ix), Ok(TEXT + 0x300));
        assert_eq!(gateway_send_text(&ix), Ok(TEXT + 0x400));
    }

    #[test]
    fn a_second_caller_or_a_missing_anchor_is_a_miss_not_a_guess() {
        let mut m = gateway();
        // Another caller of the text sender: `send_text` is no longer the only one.
        m.func(TEXT + 0x600, 0x20, &[Insn::Call(TEXT + 0x500)]);
        // The encoder called only once.
        m.func(
            TEXT + 0x200,
            0x40,
            &[Insn::Call(TEXT + 0x300), Insn::LeaRdx(RDATA + 0x40)],
        );
        let image = m.image();
        let ix = Index::new(&image, Isa::X86_64 { win64: true });
        assert!(gateway_send_text(&ix).is_err());
        assert!(gateway_send(&ix).is_err());
        let empty = Mock::new();
        let image = empty.image();
        let ix = Index::new(&image, Isa::X86_64 { win64: true });
        assert!(gateway_frames(&ix).is_err());
    }

    /// `frame_schedule` and its siblings, the closure's `call_once` and `App::notify`, shaped as on
    /// both checked builds.
    #[test]
    fn frame_requests_follow_the_closure_to_app_notify() {
        const MOV_RSI_RCX: &[u8] = &[0x48, 0x89, 0xCE];
        // mov r14, [rsi + 0x3558]; cmp qword [r14 + 0x10], 0
        const LIST: &[u8] = &[
            0x4C, 0x8B, 0xB6, 0x58, 0x35, 0x00, 0x00, 0x49, 0x83, 0x7E, 0x10, 0x00,
        ];
        const SIZE_16: &[u8] = &[0xB9, 0x10, 0x00, 0x00, 0x00, 0xBA, 0x08, 0x00, 0x00, 0x00];
        const SIZE_32: &[u8] = &[0xB9, 0x20, 0x00, 0x00, 0x00, 0xBA, 0x08, 0x00, 0x00, 0x00];
        // mov r9d, r8d; mov r8d, edx
        const SHUFFLE: &[u8] = &[0x45, 0x89, 0xC1, 0x41, 0x89, 0xD0];
        let mut m = Mock::new();
        let alloc = TEXT + 0x100;
        let (schedule, sibling) = (TEXT + 0x200, TEXT + 0x300);
        let (call_once, first, outer) = (TEXT + 0x400, TEXT + 0x480, TEXT + 0x500);
        let (other, notify) = (TEXT + 0x600, TEXT + 0x700);
        let vtable = RDATA + 0x100;
        for (i, word) in [0, 0x10, 8, call_once].into_iter().enumerate() {
            let at = 0x100 + 8 * i;
            m.rdata[at..at + 8].copy_from_slice(&word.to_le_bytes());
        }
        m.func(alloc, 0x20, &[]);
        m.func(
            schedule,
            0x60,
            &[
                Insn::Raw(MOV_RSI_RCX),
                Insn::Raw(LIST),
                Insn::Raw(SIZE_16),
                Insn::Call(alloc),
                Insn::LeaRdx(vtable),
            ],
        );
        // A sibling boxing a bigger closure: not the one.
        m.func(
            sibling,
            0x60,
            &[
                Insn::Raw(MOV_RSI_RCX),
                Insn::Raw(LIST),
                Insn::Raw(SIZE_32),
                Insn::Call(alloc),
            ],
        );
        m.func(call_once, 0x40, &[Insn::Call(first), Insn::Call(outer)]);
        m.func(first, 0x20, &[]);
        m.func(outer, 0x40, &[Insn::Call(other), Insn::Call(notify)]);
        m.func(other, 0x20, &[]);
        m.func(notify, 0x40, &[Insn::Raw(SHUFFLE)]);
        let image = m.image();
        let ix = Index::new(&image, Isa::X86_64 { win64: true });
        assert_eq!(
            frame_requests(&ix, alloc),
            Ok(FrameRequests {
                schedule,
                callbacks: 0x3558,
                closure_vtable: vtable,
                notify,
            })
        );
        // Without the allocator's call shape nothing is picked.
        assert!(frame_requests(&ix, other).is_err());
    }

    /// The static `Bytes` vtable by its self-loading `clone`, its `false` `is_unique` and its empty
    /// `drop`; the `ClientState` serializer by its literal.
    #[test]
    fn the_static_bytes_vtable_and_the_client_state_serializer() {
        let mut m = Mock::new();
        let (clone, other, is_unique, drop, shared_drop) = (
            TEXT + 0x100,
            TEXT + 0x140,
            TEXT + 0x180,
            TEXT + 0x1a0,
            TEXT + 0x1c0,
        );
        let (vtable, shared) = (RDATA + 0x200, RDATA + 0x240);
        // clone: lea rcx, [vtable]; ret (a leaf: no `.pdata` entry).
        let mut code = vec![0x48, 0x8D, 0x0D];
        code.extend(rel32(clone + 7, vtable));
        code.push(0xC3);
        m.text[clone - TEXT..clone - TEXT + code.len()].copy_from_slice(&code);
        m.text[other - TEXT] = 0xC3;
        m.text[is_unique - TEXT..is_unique - TEXT + 3].copy_from_slice(&[0x31, 0xC0, 0xC3]);
        m.text[drop - TEXT] = 0xC3;
        // A shared vtable: its `drop` does work.
        m.text[shared_drop - TEXT..shared_drop - TEXT + 2].copy_from_slice(&[0x90, 0xC3]);
        for (at, words) in [
            (0x200, [clone, other, other, is_unique, drop]),
            (0x240, [other, other, other, is_unique, shared_drop]),
        ] {
            for (i, w) in words.into_iter().enumerate() {
                m.rdata[at + 8 * i..at + 8 * i + 8].copy_from_slice(&w.to_le_bytes());
            }
        }
        let literal = m.string(0x300, b"ClientStateguild_versionshighest_last_message_id");
        m.func(TEXT + 0x400, 0x40, &[Insn::LeaRdx(literal)]);
        let image = m.image();
        let ix = Index::new(&image, Isa::X86_64 { win64: true });
        assert_eq!(bytes_static(&ix), Ok(vtable));
        assert_ne!(bytes_static(&ix), Ok(shared));
        assert_eq!(client_state(&ix), Ok(TEXT + 0x400));
    }
}
