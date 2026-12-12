//! The struct layouts the view wraps read (`hooks::view_layout`, `hooks::image_zoom`), decoded
//! from the code that reads them (see [`super`]).
//!
//! On 0.1.0.2498 each decoded value equals the hand-written one (`LAYOUT_2498` of both modules).
//! Two are not decoded: `ProfileView`'s user id is read nowhere near its render (the render and the
//! functions two calls down never name `+0x10a0` on 0.1.0.2498, the offset found live), and the
//! member row's fields belong to `MemberRowView`, which the render copies whole; Discord 2.0.x has
//! no `MemberRowView` at all.

use iced_x86::{Decoder, DecoderOptions, Mnemonic, Register};

use crate::{
    Found,
    index::{Func, Index, Native, Op},
    locate, one,
};

/// `TypingIndicator`'s type name, whose render reads the leading fields.
const TYPING: &[u8] = b"discord_desktop_chat::chat::typing::TypingIndicator";
/// `MemberRowView`'s type name (0.1.0.2208 to 0.1.0.2498).
const MEMBER_ROW: &[u8] = b"discord_desktop_channel_members::member_row_view::MemberRowView";
/// Where 0.1.0.2208 keeps `TypingIndicator`'s server tag, which the render compares with 2 (no
/// typers at all) first (`hooks::typing::GUILD`).
const TYPING_GUILD: usize = 0x18;
/// The media viewer's animation ids, each loaded right before the field it animates is read.
const ZOOM_ID: &[u8] = b"mv-zoom";
const PAN_ID: &[u8] = b"mv-ox";
/// The anchored tooltip's type name: its code reads the window's mouse position.
const TOOLTIP: &[u8] = b"mana_gpui::components::anchored_tooltip::AutoShow";
/// A `Window` field: every other 8-byte vector load those functions make is below this.
const WINDOW_FIELD_MIN: u64 = 0x1000;

/// What `hooks::view_layout::ViewLayout` holds, each decoded on its own.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct ViewLayoutFound {
    pub profile_user: Found<usize>,
    pub member_user: Found<usize>,
    pub member_element: Found<usize>,
    pub typing_shift: Found<usize>,
}

/// What `hooks::image_zoom::ViewerLayout` holds that code tells (whether a written zoom is taken
/// is a live fact, not decoded).
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct ViewerLayoutFound {
    /// `Viewer`'s zoom (`f32`).
    pub zoom: usize,
    /// `Viewer`'s pan (two `f32`).
    pub pan: usize,
    /// The mouse in `Window` (two `f32`).
    pub window_mouse: usize,
}

/// The view wraps' layout; never `Err` itself, each field says why it missed.
pub fn view_layout(ix: &Index<'_>) -> Found<ViewLayoutFound> {
    let member = if ix.text(MEMBER_ROW).is_empty() {
        "MemberRowView is not in this build (2.0.x renders members without it)"
    } else {
        "not decoded: MemberRowView's render copies the view whole"
    };
    Ok(ViewLayoutFound {
        profile_user: Err("not decoded: ProfileView's user id is read outside its render".into()),
        member_user: Err(member.to_owned()),
        member_element: Err(member.to_owned()),
        typing_shift: typing_shift(ix),
    })
}

/// How far `TypingIndicator`'s leading fields sit from 0.1.0.2208's: the render's first 8-byte
/// read of its view that it compares with 2 is the server tag.
fn typing_shift(ix: &Index<'_>) -> Found<usize> {
    const HEAD: usize = 40;
    let gpui = locate::gpui::gpui(ix)?;
    let render = locate::views::view_render(ix, TYPING, gpui.div_into_any)?;
    let view = ix.isa.arg(1).ok_or("no second argument register")?;
    match server_tag(ix, render, view, HEAD) {
        Ok(found) => Ok(found),
        // Canary 2.0.101329 moved the body into a callee the render hands its view to, still in
        // the second argument.
        Err(callee) => {
            let callee = callee.ok_or("TypingIndicator's render compares no view word with 2")?;
            server_tag(ix, callee, view, HEAD).map_err(|_| {
                "TypingIndicator's render and its body compare no view word with 2".to_owned()
            })
        }
    }
    .and_then(|offset| {
        offset
            .checked_sub(TYPING_GUILD)
            .ok_or_else(|| format!("TypingIndicator's server tag at {offset:#x}"))
    })
}

/// The offset of the first 8-byte word of the view (in `view` at `func`'s entry) that `func`
/// compares with 2 within `head` steps, or the first function it calls with the view still in
/// `view`.
fn server_tag(
    ix: &Index<'_>,
    func: usize,
    view: crate::index::Reg,
    head: usize,
) -> Result<usize, Option<usize>> {
    let steps = ix.func(func).map_err(|_| None)?.steps();
    let steps = &steps[..steps.len().min(head)];
    let mut holds: u32 = 1 << view;
    let mut passes = None;
    for (at, step) in steps.iter().enumerate() {
        if let Op::Call(callee) = step.op
            && passes.is_none()
            && holds & 1 << view != 0
        {
            passes = Some(callee);
        }
        if let Op::Load {
            reg,
            base,
            offset,
            size: 8,
        } = step.op
            && holds & 1 << base != 0
            && steps[at + 1..]
                .iter()
                .take(2)
                .any(|next| next.op == Op::Cmp { reg, value: 2 })
        {
            return usize::try_from(offset).map_err(|_| None);
        }
        let moved = match step.op {
            Op::Move { dst, src } if holds & 1 << src != 0 => Some(dst),
            _ => None,
        };
        holds &= !step.writes;
        if let Some(dst) = moved {
            holds |= 1 << dst;
        }
    }
    Err(passes)
}

/// The media viewer's zoom and pan and the window's mouse.
pub fn viewer_layout(ix: &Index<'_>) -> Found<ViewerLayoutFound> {
    let render = one(
        "media viewer zoom id loader",
        &dedup(
            ix.text(ZOOM_ID)
                .into_iter()
                .flat_map(|hit| {
                    ix.loaders(hit..hit + 1)
                        .iter()
                        .map(|f| f.start)
                        .collect::<Vec<_>>()
                })
                .collect(),
        ),
    )?;
    let render = ix.func(render)?;
    let zoom = field_after(ix, &render, ZOOM_ID)?;
    let pan = field_after(ix, &render, PAN_ID)?;
    let window_mouse = window_mouse(ix)?;
    Ok(ViewerLayoutFound {
        zoom,
        pan,
        window_mouse,
    })
}

fn dedup(mut v: Vec<usize>) -> Vec<usize> {
    v.sort_unstable();
    v.dedup();
    v
}

/// `(base, displacement)` of `step`'s memory operand, when `step` is an x86 `mnemonic` reading
/// memory through a general-purpose register other than the stack and frame pointers.
fn operand(ix: &Index<'_>, step: &crate::index::Step, mnemonics: &[Mnemonic]) -> Option<u64> {
    let Native::X86(mnemonic) = step.native else {
        return None;
    };
    if !mnemonics.contains(&mnemonic) {
        return None;
    }
    let code = ix.image.read(step.at, usize::from(step.len))?;
    let insn = Decoder::with_ip(64, code, step.at as u64, DecoderOptions::NONE).decode();
    let base = insn.memory_base();
    let vector = insn.op0_register().is_xmm();
    (vector
        && base.is_gpr64()
        && ![Register::RSP, Register::RBP, Register::RIP].contains(&base)
        && insn.memory_index() == Register::None)
        .then(|| insn.memory_displacement64())
}

/// The first `f32` the viewer render reads from a pointer right after it loads the animation id
/// `id` (`lea rdx, [id]`, a call, `movss xmm1, [viewer + field]`).
fn field_after(ix: &Index<'_>, render: &Func<'_>, id: &[u8]) -> Found<usize> {
    const REACH: usize = 12;
    let what = String::from_utf8_lossy(id);
    let hits = ix.text(id);
    let steps = render.steps();
    let load = steps
        .iter()
        .position(|step| matches!(step.op, Op::Addr { target, .. } if hits.contains(&target)))
        .ok_or_else(|| format!("the viewer render loads no {what}"))?;
    steps[load + 1..]
        .iter()
        .take(REACH)
        .find_map(|step| operand(ix, step, &[Mnemonic::Movss]))
        .and_then(|disp| usize::try_from(disp).ok())
        .ok_or_else(|| format!("no field read after {what}"))
}

/// The one `Window` offset the anchored tooltip's functions read 8 bytes from into a vector
/// register: the mouse position, `x` then `y`.
fn window_mouse(ix: &Index<'_>) -> Found<usize> {
    let funcs = dedup(
        ix.text(TOOLTIP)
            .into_iter()
            .flat_map(|hit| {
                ix.loaders(hit..hit + 1)
                    .iter()
                    .map(|f| f.start)
                    .collect::<Vec<_>>()
            })
            .collect(),
    );
    let mut found = Vec::new();
    for start in funcs {
        let Ok(func) = ix.func(start) else {
            continue;
        };
        found.extend(
            func.steps()
                .iter()
                .filter_map(|step| operand(ix, step, &[Mnemonic::Movq, Mnemonic::Movsd]))
                .filter(|&disp| (WINDOW_FIELD_MIN..0x10_0000).contains(&disp))
                .filter_map(|disp| usize::try_from(disp).ok()),
        );
    }
    one("window mouse position", &dedup(found))
}

/// The voice user row's element id and the format of its trigger's id, both loaded by the builder
/// of a voice user's row under a voice channel.
const VOICE_ROW_ID: &[u8] = b"vu-row";
const VOICE_TRIGGER_ID: &[u8] = b"voice-user-trigger-";
/// Where `hooks::voice_user_card` reads the row's user id in the fifth argument's struct.
pub const VOICE_ROW_USER: usize = 0x48;

/// This area's table names with their RVAs (`rva` turns an address into one), or why each missed.
pub fn names(ix: &Index<'_>, rva: &dyn Fn(usize) -> usize) -> Vec<(String, Found<usize>)> {
    vec![("voice_user_row".to_owned(), voice_user_row(ix).map(rva))]
}

/// The builder of a voice user's row (`voice_user_row`): the one function loading both `vu-row`
/// and `voice-user-trigger-{}-{}`, which reads the row's user id at [`VOICE_ROW_USER`] of its
/// fifth argument's struct first, as the hook does.
pub fn voice_user_row(ix: &Index<'_>) -> Found<usize> {
    let loaders = |needle: &[u8]| {
        dedup(
            ix.text(needle)
                .into_iter()
                .flat_map(|hit| {
                    ix.loaders(hit..hit + 1)
                        .iter()
                        .map(|f| f.start)
                        .collect::<Vec<_>>()
                })
                .collect(),
        )
    };
    let triggers = loaders(VOICE_TRIGGER_ID);
    let both = loaders(VOICE_ROW_ID)
        .into_iter()
        .filter(|start| triggers.contains(start))
        .collect::<Vec<_>>();
    let func = one("voice user row builder", &both)?;
    let user = fifth_arg_read(ix, func)?;
    if user != VOICE_ROW_USER {
        return Err(format!(
            "the voice user row reads its user at {user:#x} of the fifth argument, not {VOICE_ROW_USER:#x}"
        ));
    }
    Ok(func)
}

/// The offset of the first 8-byte read through the fifth argument (a stack argument, `[rsp + 0x28]`
/// at the entry), from a prologue of pushes, `sub rsp, n` and `lea rbp, [rsp + m]`.
///
/// Canary 2.0.101441 inlines two `Rc`-style strong-count bumps ahead of the read (the builder
/// now holds two more captures), pushing it one instruction past the old head; widened with room
/// to spare rather than retuned to the exact new count, so the next such capture does not reopen
/// this miss.
fn fifth_arg_read(ix: &Index<'_>, func: usize) -> Found<usize> {
    const HEAD: usize = 96;
    const ARG5: i64 = 0x28;
    let code = ix
        .image
        .read(func, 0x200)
        .ok_or("the voice user row is not readable")?;
    let mut decoder = Decoder::with_ip(64, code, func as u64, DecoderOptions::NONE);
    let (mut pushed, mut sub, mut rbp_from_rsp) = (0_i64, 0_i64, None);
    let mut arg = None;
    for _ in 0..HEAD {
        let insn = decoder.decode();
        match insn.mnemonic() {
            Mnemonic::Push => pushed += 8,
            Mnemonic::Sub if insn.op0_register() == Register::RSP => {
                sub = insn.immediate(1) as i64;
            }
            Mnemonic::Lea
                if insn.op0_register() == Register::RBP && insn.memory_base() == Register::RSP =>
            {
                rbp_from_rsp = Some(insn.memory_displacement64() as i64);
            }
            Mnemonic::Mov
                if insn.memory_base() == Register::RBP
                    && insn.op0_register().is_gpr64()
                    && rbp_from_rsp.is_some_and(|m| {
                        insn.memory_displacement64() as i64 + m - sub - pushed == ARG5
                    }) =>
            {
                arg = Some(insn.op0_register());
            }
            Mnemonic::Mov
                if arg.is_some_and(|reg| insn.memory_base() == reg)
                    && insn.op0_register().is_gpr64() =>
            {
                return usize::try_from(insn.memory_displacement64())
                    .map_err(|_| "a negative offset".to_owned());
            }
            _ => {}
        }
    }
    Err("no read through the fifth argument in the voice user row's head".to_owned())
}

/// What the member list's decorations need on a build whose rows are UI nodes (Discord 2.0.x):
/// the member name builder, the calls of it and the calls adding its node to the row
/// ([`locate::rows::member_row`]'s `MemberName::Builder`), and the node functions the message
/// header uses to add text ([`locate::header::node_text`]). All RVAs.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct MemberNodes {
    /// `builder(user_id, ..) -> node`, reading `stack_args` words from the stack.
    pub builder: usize,
    pub stack_args: usize,
    /// The `call rel32`s of the builder in the row renderers.
    pub sites: Vec<usize>,
    /// The `call rel32`s adding the built name to its row, `add(row, &parts) -> row`.
    pub adds: Vec<usize>,
    /// `child_node(node, child) -> node`.
    pub child_node: usize,
    /// `node_new() -> node`.
    pub node_new: usize,
    /// `text_color(node, rgba) -> node`.
    pub text_color: usize,
    /// `push_text(node, &SmolStr) -> node`.
    pub push_text: usize,
}

/// [`MemberNodes`] where the member row builds its name with a node builder; `rva` turns an
/// address into an RVA. 0.1.0.2498's rows are GPUI views and miss here.
pub fn member_nodes(ix: &Index<'_>, rva: &dyn Fn(usize) -> usize) -> Found<MemberNodes> {
    let row = locate::rows::member_row(ix)?;
    let locate::rows::MemberName::Builder {
        sites,
        stack_args,
        adds,
    } = row.name
    else {
        return Err("the member row adds its name as a GPUI element (no node builder)".to_owned());
    };
    let header = locate::header::message_header(ix)?;
    let text = locate::header::node_text(ix, &header)?;
    Ok(MemberNodes {
        builder: rva(row.func),
        stack_args,
        sites: sites.into_iter().map(rva).collect(),
        adds: adds.into_iter().map(rva).collect(),
        child_node: rva(header.child_node),
        node_new: rva(text.new),
        text_color: rva(text.color),
        push_text: rva(text.push),
    })
}
