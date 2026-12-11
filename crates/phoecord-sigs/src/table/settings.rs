//! The settings sidebar's names of `signatures/phoenix.toml` (PhoeCord's settings section, 2.3.24)
//! and the layout of a page row's click closure, found from the sidebar's render.
//!
//! The render builds one row per page in a loop: it clones the view's weak handle
//! (`settings_sidebar_clone_weak`), clones its context (`settings_sidebar_clone_context`) into a
//! closure on the stack, puts the weak handle and the page byte after it, and hands a pointer to
//! the closure to the page row builder (`settings_sidebar_row`), which copies the closure into a
//! box and stores the box and its vtable (`settings_sidebar_row_vtable`) at the row's click.
//! On 0.1.0.2498 each value equals the AOB table's.

use crate::{
    Found,
    index::{Func, Index, Op, Reg, Step, Value, flow::Val},
    locate::{self, regs_of, settings::SidebarRows},
};

/// The click closure of a page row (`hooks::settings_sidebar::CaptureLayout` in the loader).
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Captures {
    /// The closure's size, which the row builder copies into its box.
    pub len: usize,
    /// Where the weak handle starts: the context's size.
    pub weak: usize,
    /// The page byte.
    pub page: usize,
    /// The context's counted pointers, the ones its clone increments.
    pub counted: Vec<usize>,
}

/// The largest closure a page row builder copies.
const MAX_CLOSURE: usize = 0x100;
/// The largest page row builder.
const MAX_BUILDER: usize = 0x400;
/// The largest context clone.
const MAX_CLONE: usize = 0x100;
/// How many calls before the row builder's the clones are looked for.
const LOOP_CALLS: usize = 24;

/// What the render's page loop is made of.
struct PageLoop {
    row: usize,
    vtable: usize,
    closure_len: usize,
    clone_context: usize,
    clone_weak: usize,
    weak: usize,
    page: usize,
}

/// `settings_sidebar_row`, `settings_sidebar_row_vtable`, `settings_sidebar_clone_context` and
/// `settings_sidebar_clone_weak`, with their RVAs (`rva` turns an address into one), or why each
/// missed. `settings_sidebar_list` is left out: 2.0.x inlines it into the render (see
/// [`list_inlined`]).
pub fn names(ix: &Index<'_>, rva: &dyn Fn(usize) -> usize) -> Vec<(String, Found<usize>)> {
    let found = page_loop(ix);
    let pick = |f: fn(&PageLoop) -> usize| found.as_ref().map(f).map(rva).map_err(Clone::clone);
    vec![
        ("settings_sidebar_row".to_owned(), pick(|l| l.row)),
        ("settings_sidebar_row_vtable".to_owned(), pick(|l| l.vtable)),
        (
            "settings_sidebar_clone_context".to_owned(),
            pick(|l| l.clone_context),
        ),
        (
            "settings_sidebar_clone_weak".to_owned(),
            pick(|l| l.clone_weak),
        ),
        ("settings_sidebar_list".to_owned(), list(ix).map(rva)),
    ]
}

/// The layout of a page row's click closure.
pub fn captures(ix: &Index<'_>) -> Found<Captures> {
    let found = page_loop(ix)?;
    let (size, counted) = context_clone(ix, found.clone_context)?;
    if size != found.weak {
        return Err(format!(
            "the context clone writes {size:#x} bytes, the weak handle is at +{:#x}",
            found.weak
        ));
    }
    if !(found.weak < found.page && found.page < found.closure_len) {
        return Err(format!(
            "page +{:#x} is not between the weak handle +{:#x} and the end {:#x}",
            found.page, found.weak, found.closure_len
        ));
    }
    Ok(Captures {
        len: found.closure_len,
        weak: found.weak,
        page: found.page,
        counted,
    })
}

fn rows(ix: &Index<'_>) -> Found<SidebarRows> {
    let section = locate::settings::settings_section(ix)?;
    locate::settings::settings_sidebar_rows(ix, section.page_offset)
}

/// `settings_sidebar_list`: the function the render hands its finished list to. 0.1.0.2498 calls
/// a small wrapper that makes the list's `dyn` call; 2.0.x inlines that wrapper, so there is no
/// function to hook ([`list_inlined`] tells which).
fn list(ix: &Index<'_>) -> Found<usize> {
    let rows = rows(ix)?;
    let render = ix.func(rows.sidebar)?;
    let calls = render.calls_at();
    let last_push = calls
        .iter()
        .rposition(|&(_, callee)| callee == rows.push)
        .ok_or("the render pushes no row")?;
    // The one direct call after Log Out's push that takes the `dyn` and passes the list on
    // through a vtable call of its own.
    let mut found = calls[last_push + 1..]
        .iter()
        .map(|&(_, callee)| callee)
        .filter(|&callee| {
            ix.func(callee)
                .is_ok_and(|func| func.size() <= 0x200 && dyn_call(ix, &func))
        })
        .collect::<Vec<_>>();
    found.sort_unstable();
    found.dedup();
    match found[..] {
        [] => Err(list_inlined(ix, &render, calls[last_push].0)),
        _ => crate::one("the settings sidebar list", &found),
    }
}

/// Whether `func` is the list's wrapper: its head reads the `Option<Rc<dyn _>>` it is handed in
/// its second argument (the pointer at `+0`, the vtable at `+0x10`), and it calls a method of
/// that vtable far into it (`mov rax, [rax + 0x168]` on 0.1.0.2498) through a register.
fn dyn_call(ix: &Index<'_>, func: &Func<'_>) -> bool {
    const HEAD: usize = 24;
    let Some(arg) = ix.isa.arg(1) else {
        return false;
    };
    let steps = func.steps();
    let head = &steps[..steps.len().min(HEAD)];
    let reads = |at: isize| {
        head.iter().any(|step| {
            matches!(step.op, Op::Load { base, offset, size: 8, .. } if base == arg && offset == at)
        })
    };
    let method = steps.iter().any(|step| {
        matches!(step.op, Op::Load { reg, base, offset, size: 8 } if reg == base && offset >= 0x100)
    });
    reads(0) && reads(0x10) && method && !indirect_calls(ix, &steps).is_empty()
}

/// The `call [mem]` and `call reg` among `steps`, Control Flow Guard's dispatch included.
fn indirect_calls(ix: &Index<'_>, steps: &[Step]) -> Vec<usize> {
    steps
        .iter()
        .filter(|step| {
            ix.image
                .read(step.at, usize::from(step.len))
                .is_some_and(|code| {
                    let insn = iced_x86::Decoder::with_ip(64, code, step.at as u64, 0).decode();
                    insn.mnemonic() == iced_x86::Mnemonic::Call
                        && insn.op0_kind() != iced_x86::OpKind::NearBranch64
                })
        })
        .map(|step| step.at)
        .collect()
}

/// Where 2.0.x makes the list's `dyn` call in the render itself, which [`list`] misses: the
/// indirect call (Control Flow Guard's dispatch, the method in `rax`) whose fifth argument (the
/// first on the stack) is a copy of the item list the render pushed its rows into. Its
/// arguments are those 0.1.0.2498's wrapper passes the method: `(out, data, vtable, &_, &items,
/// window, cx)`. A hook there replaces the call (`call [rip + slot]`, 6 bytes).
pub fn list_call(ix: &Index<'_>) -> Found<usize> {
    let rows = rows(ix)?;
    let render = ix.func(rows.sidebar)?;
    let steps = render.flat_steps();
    let regs = regs_of(ix, &steps);
    let first = ix.isa.arg(0).ok_or("no first argument register")?;
    let pushes = steps
        .iter()
        .enumerate()
        .filter(|(_, step)| step.op == Op::Call(rows.push))
        .map(|(at, _)| at)
        .collect::<Vec<_>>();
    let &last = pushes.last().ok_or("the render pushes no row")?;
    let Val::Stack(items) = regs[last][usize::from(first)] else {
        return Err("the last push takes no frame address".to_owned());
    };
    let copies = xmm_copies(ix, &steps, &regs, last + 1, steps.len());
    let copied = |frame: isize| {
        copies
            .iter()
            .any(|&(into, from)| into == frame && from == items)
    };
    let sp = ix.isa.sp();
    let sites = indirect_calls(ix, &steps[last + 1..])
        .into_iter()
        .filter(|&site| {
            let Some(at) = steps.iter().position(|step| step.at == site) else {
                return false;
            };
            let from = steps[..at]
                .iter()
                .rposition(|step| matches!(step.op, Op::Call(_)) || indirect_calls(ix, std::slice::from_ref(step)).len() == 1)
                .map_or(0, |call| call + 1);
            (from..at).any(|store| {
                matches!(
                    steps[store].op,
                    Op::Store { value: Value::Reg(value), base, offset: 0x20, size: 8 }
                        if base == sp
                            && matches!(regs[store][usize::from(value)], Val::Stack(frame) if copied(frame))
                )
            })
        })
        .collect::<Vec<_>>();
    crate::one("the settings sidebar list call", &sites)
}

/// Why `settings_sidebar_list` is missed: the render makes the list's `dyn` call itself.
fn list_inlined(ix: &Index<'_>, render: &Func<'_>, after: usize) -> String {
    let steps = render.steps();
    let tail = &steps[steps.partition_point(|step| step.at <= after)..];
    let indirect = indirect_calls(ix, tail)
        .into_iter()
        .map(|at| format!("{at:#x}"))
        .collect::<Vec<_>>();
    format!(
        "no list function: the render {:#x} makes the list's dyn call itself (indirect calls \
         after the last push at {after:#x}: {})",
        render.start,
        indirect.join(", ")
    )
}

fn page_loop(ix: &Index<'_>) -> Found<PageLoop> {
    let rows = rows(ix)?;
    let render = ix.func(rows.sidebar)?;
    let mut callees = render
        .calls()
        .into_iter()
        .filter(|&callee| callee != rows.row && callee != rows.push)
        .collect::<Vec<_>>();
    callees.sort_unstable();
    callees.dedup();
    let builders = callees
        .into_iter()
        .filter_map(|callee| {
            let func = ix.func(callee).ok()?;
            (func.size() <= MAX_BUILDER).then_some(())?;
            row_builder(ix, &func, rows.click_offset).map(|(vtable, len)| (callee, vtable, len))
        })
        .collect::<Vec<_>>();
    let (row, vtable, closure_len) = crate::one("the page row builder", &builders)?;
    let steps = render.flat_steps();
    let regs = regs_of(ix, &steps);
    let sites = steps
        .iter()
        .enumerate()
        .filter(|(_, step)| step.op == Op::Call(row))
        .map(|(at, _)| at)
        .collect::<Vec<_>>();
    let site = crate::one("the page row builder call", &sites)?;
    let closure = closure_arg(ix, &steps, &regs, site)?;
    let (clone_context, context_at) = clone_into(ix, &steps, &regs, site, closure)
        .ok_or_else(|| format!("no call clones the context into the closure at {closure:#x}"))?;
    let (weak, source) = weak_copy(ix, &steps, &regs, context_at, site, closure)
        .ok_or("no weak handle is copied into the closure")?;
    let clone_weak = clone_into(ix, &steps, &regs, context_at, source)
        .map(|(callee, _)| callee)
        .ok_or_else(|| format!("no call clones the weak handle into {source:#x}"))?;
    let page = page_store(&steps, &regs, context_at, site, closure)
        .ok_or("no page byte is stored into the closure")?;
    Ok(PageLoop {
        row,
        vtable,
        closure_len,
        clone_context,
        clone_weak,
        weak: usize::try_from(weak).map_err(|_| "negative weak offset")?,
        page: usize::try_from(page).map_err(|_| "negative page offset")?,
    })
}

/// `(vtable, closure size)` of a page row builder: it copies a closure of a constant size and
/// stores a vtable's address at `click_offset` of the row it returns.
fn row_builder(ix: &Index<'_>, func: &Func<'_>, click_offset: usize) -> Option<(usize, usize)> {
    let out = ix.isa.slot()?;
    let steps = func.flat_steps();
    let mut addrs = [None::<usize>; 32];
    let mut stored = Vec::new();
    crate::index::flow::follow(ix.isa, &steps, out, |step, holds| {
        match step.op {
            Op::Addr { reg, target } => addrs[usize::from(reg)] = Some(target),
            Op::Store {
                value: Value::Reg(value),
                base,
                offset,
                size: 8,
            } if holds(base) && usize::try_from(offset).ok() == Some(click_offset) => {
                if let Some(target) = addrs[usize::from(value)] {
                    stored.push(target);
                }
            }
            _ => {}
        }
        for reg in 0..32_u8 {
            if step.writes & 1 << reg != 0
                && !matches!(step.op, Op::Addr { reg: r, .. } if r == reg)
            {
                addrs[usize::from(reg)] = None;
            }
        }
    });
    let [vtable] = stored[..] else {
        return None;
    };
    if ix.func(vtable).is_ok() || ix.image.is_function(vtable) {
        return None;
    }
    let regs = regs_of(ix, &steps);
    let mut lens = locate::copies(ix, &steps, &regs)
        .into_iter()
        .map(|copy| copy.len)
        .filter(|&len| (0x20..=MAX_CLOSURE).contains(&len))
        .collect::<Vec<_>>();
    lens.sort_unstable();
    lens.dedup();
    let [len] = lens[..] else {
        return None;
    };
    Some((vtable, len))
}

/// The frame slot the call at `site` gets the closure's address in, as a stack argument: the
/// last stack argument stored before it that holds a frame address.
fn closure_arg(
    ix: &Index<'_>,
    steps: &[Step],
    regs: &[crate::index::flow::Regs],
    site: usize,
) -> Found<isize> {
    let sp = ix.isa.sp();
    let from = steps[..site]
        .iter()
        .rposition(|step| matches!(step.op, Op::Call(_)))
        .map_or(0, |at| at + 1);
    let mut frames = Vec::new();
    for at in from..site {
        if let Op::Store {
            value: Value::Reg(value),
            base,
            size: 8,
            ..
        } = steps[at].op
            && base == sp
            && let Val::Stack(frame) = regs[at][usize::from(value)]
        {
            frames.push(frame);
        }
        // System V passes the stack arguments with `push reg` (task 3.4.2).
        if let Some(frame) = pushed_frame(ix, &steps[at], &regs[at]) {
            frames.push(frame);
        }
    }
    // The closure is the last pointer argument (the builder's eighth on Win64, its seventh, the
    // first on the stack, on System V).
    frames.last().copied().ok_or_else(|| {
        format!(
            "the row builder call at {:#x} takes no frame address",
            steps[site].at
        )
    })
}

/// The frame address a System V `push reg` puts on the stack, when `reg` holds one.
fn pushed_frame(ix: &Index<'_>, step: &Step, regs: &crate::index::flow::Regs) -> Option<isize> {
    use iced_x86::{Mnemonic, OpKind, Register};
    if matches!(ix.isa, crate::index::Isa::X86_64 { win64: true }) {
        return None;
    }
    let code = ix.image.read(step.at, usize::from(step.len))?;
    let insn = iced_x86::Decoder::with_ip(64, code, step.at as u64, 0).decode();
    if insn.mnemonic() != Mnemonic::Push || insn.op0_kind() != OpKind::Register {
        return None;
    }
    let reg = insn.op0_register();
    if !reg.is_gpr64() {
        return None;
    }
    let number = reg as usize - Register::RAX as usize;
    match regs.get(number)? {
        Val::Stack(frame) => Some(*frame),
        _ => None,
    }
}

/// The last call before step `before` whose first argument is the frame address `frame`, with
/// its step: what fills that slot.
fn clone_into(
    ix: &Index<'_>,
    steps: &[Step],
    regs: &[crate::index::flow::Regs],
    before: usize,
    frame: isize,
) -> Option<(usize, usize)> {
    let first: Reg = ix.isa.arg(0)?;
    let from = before.saturating_sub(LOOP_CALLS * 16);
    (from..before).rev().find_map(|at| match steps[at].op {
        Op::Call(callee) if regs[at][usize::from(first)] == Val::Stack(frame) => ix
            .func(callee)
            .is_ok_and(|func| func.size() <= MAX_CLONE)
            .then_some((callee, at)),
        _ => None,
    })
}

/// `(offset in the closure, source frame slot)` of the weak handle: the lowest 16-byte store into
/// the closure between the context's clone and the row builder call, of an `xmm` register loaded
/// from another frame slot.
fn weak_copy(
    ix: &Index<'_>,
    steps: &[Step],
    regs: &[crate::index::flow::Regs],
    from: usize,
    to: usize,
    closure: isize,
) -> Option<(isize, isize)> {
    xmm_copies(ix, steps, regs, from + 1, to)
        .into_iter()
        .map(|(into, source)| (into - closure, source))
        .filter(|&(into, _)| into > 0)
        .min()
}

/// `(to, from)` frame slots of each 16-byte copy through an `xmm` register among `steps[from..to]`.
fn xmm_copies(
    ix: &Index<'_>,
    steps: &[Step],
    regs: &[crate::index::flow::Regs],
    from: usize,
    to: usize,
) -> Vec<(isize, isize)> {
    use iced_x86::{OpKind, Register};
    let frame_of = |at: usize, insn: &iced_x86::Instruction| {
        let base = insn.memory_base().full_register();
        if !base.is_gpr64() || insn.memory_index() != Register::None {
            return None;
        }
        match regs[at][base.number()] {
            Val::Stack(frame) => Some(frame + insn.memory_displacement64().cast_signed() as isize),
            _ => None,
        }
    };
    let mut loaded = [None::<isize>; 32];
    let mut found = Vec::new();
    for (at, step) in steps.iter().enumerate().take(to).skip(from) {
        let Some(code) = ix.image.read(step.at, usize::from(step.len)) else {
            continue;
        };
        let insn = iced_x86::Decoder::with_ip(64, code, step.at as u64, 0).decode();
        if insn.op_count() != 2 || insn.memory_size().size() != 16 {
            continue;
        }
        match (insn.op0_kind(), insn.op1_kind()) {
            (OpKind::Register, OpKind::Memory) if insn.op0_register().is_xmm() => {
                loaded[insn.op0_register().number()] = frame_of(at, &insn);
            }
            (OpKind::Memory, OpKind::Register) if insn.op1_register().is_xmm() => {
                if let (Some(into), Some(source)) =
                    (frame_of(at, &insn), loaded[insn.op1_register().number()])
                {
                    found.push((into, source));
                }
            }
            _ => {}
        }
    }
    found
}

/// The offset of the page byte: a byte store into the closure between the context's clone and
/// the row builder call.
fn page_store(
    steps: &[Step],
    regs: &[crate::index::flow::Regs],
    from: usize,
    to: usize,
    closure: isize,
) -> Option<isize> {
    let mut found = (from + 1..to)
        .filter_map(|at| match steps[at].op {
            Op::Store {
                base,
                offset,
                size: 1,
                ..
            } => match regs[at][usize::from(base)] {
                Val::Stack(frame) if frame + offset > closure => Some(frame + offset - closure),
                _ => None,
            },
            _ => None,
        })
        .filter(|&into| into < MAX_CLOSURE as isize)
        .collect::<Vec<_>>();
    found.sort_unstable();
    found.dedup();
    match found[..] {
        [only] => Some(only),
        _ => None,
    }
}

/// `(size, counted pointers)` the context clone writes: the size is the end of its last 8-byte
/// store into its output, the counted pointers the stores of a register it increments with a
/// `lock inc`.
fn context_clone(ix: &Index<'_>, clone: usize) -> Found<(usize, Vec<usize>)> {
    let func = ix.func(clone)?;
    let out = ix.isa.arg(0).ok_or("no first argument register")?;
    let steps = func.steps();
    let mut counted_regs = 0_u32;
    let mut end = 0_isize;
    let mut counted = Vec::new();
    crate::index::flow::follow(ix.isa, &steps, out, |step, holds| match step.op {
        Op::Atomic { base, offset: 0 } => counted_regs |= 1 << base,
        Op::Store {
            value: Value::Reg(value),
            base,
            offset,
            size: 8,
        } if holds(base) => {
            end = end.max(offset + 8);
            if counted_regs & 1 << value != 0 {
                counted.push(offset);
            }
        }
        _ => {}
    });
    let size = usize::try_from(end).map_err(|_| "the context clone stores nothing".to_owned())?;
    let mut counted = counted
        .into_iter()
        .filter_map(|offset| usize::try_from(offset).ok())
        .collect::<Vec<_>>();
    counted.sort_unstable();
    counted.dedup();
    if counted.is_empty() {
        return Err(format!(
            "the context clone {clone:#x} increments no pointer it stores"
        ));
    }
    Ok((size, counted))
}
