//! The profile popout's role list, which the `expand-profile-roles` tweak
//! draws whole.

use std::collections::HashMap;

use crate::arm64::Insn;
use iced_x86::Mnemonic;

use crate::{
    Found,
    index::{Index, Isa, Native, Op, Reg, Step, Value, flow},
    locate::{CodePatch, arm64_b, one_decoded},
};

/// PermissionsViewer's button beside the client's own role pills (P.1): the builder of the
/// profile's roles section, the one function loading "Collapse Roles" (`profile_roles_render`).
///
/// It takes `(out, &ProfileView, profile, cx)` and a fifth argument on the stack, and writes the
/// section's `AnyElement` (three words) and a flag byte at `+0x18` to `out` (0.1.0.2498
/// 0x14215c8f2, 0.1.0.2208 0x14b7ff2da). A build whose toggle is split off
/// ([`expand_roles`]) has no such single builder and misses.
pub fn roles_section(ix: &Index<'_>) -> Found<usize> {
    let func = ix.literal(b"Collapse Roles").one("profile roles")?;
    if matches!(ix.isa, Isa::X86_64 { .. }) && func.size() < SPLIT_TOGGLE {
        return Err("the roles section's toggle is split off its builder".to_owned());
    }
    Ok(func.start)
}

/// The most steps between a value and its use here. The button's branch is 3
/// steps before the second read on Windows, 1 on Linux x86-64 and 4 on macOS,
/// and Linux arm64 moves the offset 4 steps before its read.
const NEAR: usize = 6;
/// Two patches that draw every role and leave out the toggle under them.
///
/// The builder reads the popout's expanded byte twice. The first read flips
/// it into a collapsed flag, which the first patch holds at the byte itself,
/// 0 while no toggle can set it. The second read sits past a branch that
/// skips the "View All Roles" button when every role fits, which the second
/// patch always takes.
pub fn expand_roles(ix: &Index<'_>) -> Found<[CodePatch; 2]> {
    let func = ix.literal(b"Collapse Roles").one("profile roles")?;
    if matches!(ix.isa, Isa::X86_64 { .. }) && func.size() < SPLIT_TOGGLE {
        return split_roles(ix, &func);
    }
    // macOS 2.0.100825 saves registers and probes the stack through outlined
    // stubs, which a plain call would clobber the first argument across.
    let steps = func.flat_steps();
    let bases = arg_bases(ix, &steps);
    let reads = steps
        .iter()
        .enumerate()
        .filter_map(|(at, step)| {
            byte_read(ix, &steps, at, step, bases[at]).map(|offset| (at, offset))
        })
        .collect::<Vec<_>>();
    let mut twice = reads
        .iter()
        .map(|&(_, offset)| offset)
        .filter(|&offset| reads.iter().filter(|&&(_, other)| other == offset).count() == 2)
        .collect::<Vec<_>>();
    twice.sort_unstable();
    twice.dedup();
    // Windows since 2.0.3 reads other popout bytes twice too, so the
    // expanded byte is the one both patches decode at.
    one_decoded("profile roles expanded byte", twice, |expanded| {
        patches(ix, &steps, &reads, expanded)
    })
}

/// Windows and Linux 2.0.x build the "View All Roles"/"Collapse Roles" toggle in a small function
/// of its own, which 2498 inlined into the roles builder.
const SPLIT_TOGGLE: usize = 0x800;

/// [`expand_roles`] on Windows and Linux 2.0.x. The toggle builder is called by the roles section, which
/// one body builder calls, which the popout calls. The popout reads its expanded byte twice: the
/// first read goes into the layout that picks the roles shown, the second into a `cmov` that
/// picks the toggle's state, 2 (no toggle) when no role is hidden. The first patch turns the
/// first read into `mov r8, 1; jmp` past the rest of the load, the second makes the `cmov` a
/// `nop`, so the toggle is always left out.
fn split_roles(ix: &Index<'_>, toggle: &crate::index::Func<'_>) -> Found<[CodePatch; 2]> {
    let section = toggle.callers().one("profile roles section")?;
    let body = section.callers().one("profile roles body")?;
    let win64 = ix.isa == (Isa::X86_64 { win64: true });
    let mut candidates = Vec::new();
    for popout in body.callers().iter() {
        let steps = popout.flat_steps();
        let mut reads = HashMap::<(Reg, isize), Vec<usize>>::new();
        for (at, step) in steps.iter().enumerate() {
            if let Op::Load {
                base,
                offset,
                size: 1,
                ..
            } = step.op
                && offset >= 0x100
                && base != ix.isa.sp()
                // `rbp` is Windows' frame pointer; Linux keeps no frame and uses it freely.
                && (base != 5 || ix.isa != (Isa::X86_64 { win64: true }))
            {
                // Linux reloads the popout's pointer into another register for the second read.
                let base = if win64 { base } else { 0 };
                reads.entry((base, offset)).or_default().push(at);
            }
        }
        candidates.extend(
            reads
                .into_values()
                .filter_map(|ats| <[usize; 2]>::try_from(ats).ok())
                .map(|pair| (popout.start, pair, steps.clone())),
        );
    }
    one_decoded(
        "profile roles expanded byte",
        candidates,
        |(_, [first, second], steps)| {
            let cmov = steps[second + 1..steps.len().min(second + 1 + NEAR)]
                .iter()
                .find(|step| reads_into_cmov(ix, &steps[second], step))
                .ok_or_else(|| format!("no cmov takes the read at {:#x}", steps[second].at))?;
            Ok([expanded_on(ix, &steps[first])?, nop_cmov(ix, cmov)?])
        },
    )
}

/// The register an x86 instruction at `step` writes first, with its decoding.
fn decoded(ix: &Index<'_>, step: &Step) -> Option<iced_x86::Instruction> {
    let code = ix.image.read(step.at, usize::from(step.len))?;
    Some(iced_x86::Decoder::with_ip(64, code, step.at as u64, 0).decode())
}

/// Whether `step` is a `cmovcc` taking the register `read` loaded.
fn reads_into_cmov(ix: &Index<'_>, read: &Step, step: &Step) -> bool {
    let (Some(read), Some(cmov)) = (decoded(ix, read), decoded(ix, step)) else {
        return false;
    };
    format!("{:?}", cmov.mnemonic()).starts_with("Cmov")
        && cmov.op1_kind() == iced_x86::OpKind::Register
        && cmov.op1_register().full_register() == read.op0_register().full_register()
}

/// `mov r8, 1; jmp` past the rest of the byte load at `read`, four bytes for a load into `al`,
/// `cl`, `dl` or `bl` of 4 to 131 bytes. Linux zero-extends the byte into a 32-bit register
/// (`movzx r8d, byte [rcx + disp]`), which no 4-byte [`CodePatch`] can set to 1 and skip.
fn expanded_on(ix: &Index<'_>, read: &Step) -> Found<CodePatch> {
    let load = decoded(ix, read).ok_or_else(|| format!("{:#x} is unmapped", read.at))?;
    if load.mnemonic() == Mnemonic::Movzx {
        return Err(format!(
            "the expanded read at {:#x} is a {}-byte movzx into {:?}, which a 4-byte patch \
             cannot replace",
            read.at,
            read.len,
            load.op0_register()
        ));
    }
    let reg = match load.op0_register() {
        iced_x86::Register::AL => 0,
        iced_x86::Register::CL => 1,
        iced_x86::Register::DL => 2,
        iced_x86::Register::BL => 3,
        other => {
            return Err(format!(
                "the expanded read at {:#x} loads {other:?}, not a low byte register",
                read.at
            ));
        }
    };
    let rest = usize::from(read.len)
        .checked_sub(4)
        .and_then(|rest| u8::try_from(rest).ok())
        .filter(|&rest| rest <= 0x7F)
        .ok_or_else(|| format!("the expanded read at {:#x} is too short", read.at))?;
    CodePatch::at(ix, read.at, &[0xB0 + reg, 1, 0xEB, rest])
}

/// A `nop` of the `cmov`'s length (3 or 4 bytes).
fn nop_cmov(ix: &Index<'_>, cmov: &Step) -> Found<CodePatch> {
    match cmov.len {
        3 => CodePatch::at(ix, cmov.at, &[0x0F, 0x1F, 0x00]),
        4 => CodePatch::at(ix, cmov.at, &[0x0F, 0x1F, 0x40, 0x00]),
        len => Err(format!("the cmov at {:#x} is {len} bytes", cmov.at)),
    }
}

/// Both patches for the byte at `expanded`, read at the two `reads`.
fn patches(
    ix: &Index<'_>,
    steps: &[Step],
    reads: &[(usize, isize)],
    expanded: isize,
) -> Found<[CodePatch; 2]> {
    let [first, second] = reads
        .iter()
        .filter(|&&(_, offset)| offset == expanded)
        .map(|&(at, _)| at)
        .collect::<Vec<_>>()[..]
    else {
        return Err("profile roles expanded byte is not read twice".into());
    };
    let read_at = steps[second].at;
    let guard = steps[second.saturating_sub(NEAR)..second]
        .iter()
        .rfind(|step| matches!(step.op, Op::Branch(target) if target > read_at))
        .ok_or_else(|| format!("no branch skips the roles button before {read_at:#x}"))?;
    Ok([collapsed_off(ix, steps, first)?, always_skip(ix, guard)?])
}

/// The offset of the byte `step` reads off a non-stack base, `base` past the
/// first argument where that is known, or on arm64 the offset the step before
/// moved into the index register.
fn byte_read(
    ix: &Index<'_>,
    steps: &[Step],
    at: usize,
    step: &Step,
    base: Option<isize>,
) -> Option<isize> {
    match (ix.isa, step.op, step.native) {
        (
            _,
            Op::Load {
                offset, size: 1, ..
            },
            _,
        ) if base.is_some_and(|base| base + offset > 0) => base.map(|base| base + offset),
        (
            _,
            Op::Load {
                base,
                offset,
                size: 1,
                ..
            },
            _,
        ) if base != ix.isa.sp() && offset > 0 => Some(offset),
        (_, _, Native::Arm64(Insn::LoadReg { rm, size: 1, .. })) => {
            match last_write(steps, at, rm)?.op {
                Op::Imm { value, .. } => isize::try_from(value).ok(),
                _ => None,
            }
        }
        _ => None,
    }
}

/// Patches the `xor r8, 1` after the first read at `read` to `xor r8, 0`, the
/// `mov w, #1` that arm64's `bic` after it takes to `mov w, #0`, or arm64's
/// `eor w, w, #1` to `mov w, w`.
fn collapsed_off(ix: &Index<'_>, steps: &[Step], read: usize) -> Found<CodePatch> {
    let mut after = read + 1..steps.len().min(read + 1 + NEAR);
    let at = if ix.isa == Isa::Aarch64 {
        after.find(|&at| {
            matches!(steps[at].native, Native::Arm64(Insn::Bic { .. }))
                || flips_one(steps[at].native).is_some()
        })
    } else {
        after.next()
    }
    .ok_or_else(|| format!("no flip follows the expanded read at {:#x}", steps[read].at))?;
    let flip = &steps[at];
    match flip.native {
        Native::X86(Mnemonic::Xor) => {
            let last = flip.at + usize::from(flip.len) - 1;
            if ix.image.read(last, 1) != Some(&[1][..]) {
                return Err(format!(
                    "the collapsed flip at {:#x} is no xor with 1",
                    flip.at
                ));
            }
            CodePatch::at(ix, last, &[0])
        }
        Native::Arm64(insn) if flips_one(Native::Arm64(insn)).is_some() => {
            let Some((rd, rn)) = flips_one(Native::Arm64(insn)) else {
                return Err("the collapsed flip changed while it was read".to_owned());
            };
            let orr = 0x2A00_03E0 | u32::from(rn) << 16 | u32::from(rd);
            CodePatch::at(ix, flip.at, &orr.to_le_bytes())
        }
        Native::Arm64(Insn::Bic { rn: one, .. }) => {
            let mov = last_write(steps, at, one)
                .filter(|step| {
                    matches!(
                        (step.native, step.op),
                        (Native::Arm64(Insn::MovZ { .. }), Op::Imm { value: 1, .. })
                    )
                })
                .ok_or_else(|| format!("the bic at {:#x} takes no 1", flip.at))?;
            let word = ix
                .image
                .read(mov.at, 4)
                .and_then(|bytes| bytes.try_into().ok())
                .map(u32::from_le_bytes)
                .ok_or_else(|| format!("{:#x} is unmapped", mov.at))?;
            CodePatch::at(ix, mov.at, &(word & !(0xFFFF << 5)).to_le_bytes())
        }
        _ => Err(format!(
            "the collapsed flip at {:#x} is no xor or bic",
            flip.at
        )),
    }
}

/// `(rd, rn)` of an arm64 `eor wd, wn, #1`.
const fn flips_one(native: Native) -> Option<(Reg, Reg)> {
    match native {
        Native::Arm64(Insn::Other(word)) if word & 0xFFFF_FC00 == 0x5200_0000 => {
            Some(((word & 0x1F) as Reg, (word >> 5 & 0x1F) as Reg))
        }
        _ => None,
    }
}

/// What [`arg_bases`] knows before a step: each register as an offset past
/// the builder's first argument or as an immediate, and the frame slots
/// holding such offsets.
#[derive(Clone, Default)]
struct Known {
    offsets: [Option<isize>; 32],
    imms: [Option<u64>; 32],
    slots: HashMap<(Reg, isize), isize>,
}

impl Known {
    /// Keeps what `other`, reaching the same step on another path, agrees on.
    fn meet(&mut self, other: &Self) {
        for (mine, theirs) in self.offsets.iter_mut().zip(other.offsets) {
            *mine = mine.filter(|&at| Some(at) == theirs);
        }
        for (mine, theirs) in self.imms.iter_mut().zip(other.imms) {
            *mine = mine.filter(|&value| Some(value) == theirs);
        }
        self.slots
            .retain(|slot, at| other.slots.get(slot) == Some(at));
    }

    fn forget(&mut self, reg: Reg) {
        self.offsets[usize::from(reg)] = None;
        self.imms[usize::from(reg)] = None;
        self.slots.retain(|&(base, _), _| base != reg);
    }
}

/// Each step's base register as an offset past the builder's first argument,
/// where known. arm64 adds a large offset to it in a register, spills the sum
/// to the frame and reloads it before each read, and steps through it with
/// pre-indexed loads. Code after a return starts from what its branches knew,
/// since an early return restores the frame base.
fn arg_bases(ix: &Index<'_>, steps: &[Step]) -> Vec<Option<isize>> {
    let mut known = Known::default();
    if let Some(arg) = ix.isa.arg(0) {
        known.offsets[usize::from(arg)] = Some(0);
    }
    let mut incoming = HashMap::<usize, Known>::new();
    let mut ended = false;
    let mut bases = Vec::with_capacity(steps.len());
    for (index, step) in steps.iter().enumerate() {
        if let Some(joined) = incoming.remove(&step.at) {
            if ended {
                known = joined;
            } else {
                known.meet(&joined);
            }
        }
        ended = false;
        bases.push(match step.op {
            Op::Load { base, .. } => known.offsets[usize::from(base)],
            _ => None,
        });

        let before = known.clone();
        let offset_of = |reg: Reg| before.offsets[usize::from(reg)];
        for reg in 0..32_u8 {
            let call = matches!(step.op, Op::Call(_)) && !flow::probes_stack(ix.isa, steps, index);
            if step.writes & 1 << reg != 0 || call && ix.isa.caller_saved() & 1 << reg != 0 {
                known.forget(reg);
            }
        }
        match (step.op, step.native) {
            (_, Native::Arm64(Insn::Other(word))) if word & 0xFFE0_FC00 == 0x8B00_0000 => {
                let [rd, rn, rm] = [0, 5, 16].map(|shift| (word >> shift & 0x1F) as Reg);
                let sum = |base: Reg, by: Reg| {
                    Some(offset_of(base)? + isize::try_from(before.imms[usize::from(by)]?).ok()?)
                };
                known.offsets[usize::from(rd)] = sum(rn, rm).or_else(|| sum(rm, rn));
            }
            (Op::Imm { reg, value }, _) => known.imms[usize::from(reg)] = Some(value),
            (Op::Move { dst, src }, _) => {
                known.offsets[usize::from(dst)] = offset_of(src);
                known.imms[usize::from(dst)] = before.imms[usize::from(src)];
            }
            (Op::Offset { reg, base, offset }, _) => {
                known.offsets[usize::from(reg)] = offset_of(base).map(|at| at + offset);
            }
            (
                Op::Store {
                    value: Value::Reg(value),
                    base,
                    offset,
                    size: 8,
                },
                _,
            ) => {
                match offset_of(value) {
                    Some(at) => known.slots.insert((base, offset), at),
                    None => known.slots.remove(&(base, offset)),
                };
            }
            (
                Op::Load {
                    reg,
                    base,
                    offset,
                    size: 8,
                },
                _,
            ) => known.offsets[usize::from(reg)] = before.slots.get(&(base, offset)).copied(),
            (Op::Branch(target) | Op::Jump(target), _) => {
                incoming
                    .entry(target)
                    .and_modify(|joined| joined.meet(&before))
                    .or_insert_with(|| before.clone());
                ended = matches!(step.op, Op::Jump(_));
            }
            (Op::Ret, _) => ended = true,
            _ => {}
        }
        if let Native::Arm64(Insn::Writeback { rn, imm, .. }) = step.native {
            known.offsets[usize::from(rn)] = offset_of(rn).map(|at| at + imm);
        }
    }
    bases
}

/// The last of the [`NEAR`] steps before `at` that writes `reg`.
fn last_write(steps: &[Step], at: usize, reg: u8) -> Option<&Step> {
    steps[at.saturating_sub(NEAR)..at]
        .iter()
        .rfind(|step| step.writes & 1 << reg != 0)
}

/// Turns the `je` or `b.eq` that skips the button when every role fits into a
/// jump.
fn always_skip(ix: &Index<'_>, guard: &Step) -> Found<CodePatch> {
    let site = guard.at;
    if let Native::Arm64(insn) = guard.native {
        return match insn {
            Insn::BCond { cond: 0, target } => {
                CodePatch::at(ix, site, &arm64_b(site, target)?.to_le_bytes())
            }
            _ => Err(format!("the roles button branch at {site:#x} is no b.eq")),
        };
    }
    // A `je rel32` patch writes two bytes, so they must share an aligned word
    // for a thread to run the old or the new jump whole.
    match ix.image.read(site, 2) {
        Some([0x74, _]) => CodePatch::at(ix, site, &[0xEB]),
        Some([0x0F, 0x84]) if site % 8 != 7 => CodePatch::at(ix, site, &[0x90, 0xE9]),
        _ => Err(format!(
            "the roles button branch at {site:#x} is no patchable je"
        )),
    }
}
