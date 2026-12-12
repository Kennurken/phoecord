//! Signature-table names of the instructions that load a slider's or clamp's ceiling: the 200 %
//! volume ceiling (VolumeBooster, 2.3.16) and the avatar crop slider's maximum zoom
//! (UnlockedAvatarZoom, P.56), found structurally (see [`super`]).
//!
//! Each name's value is the instruction itself (the AOB table's names point a fixed offset before
//! it, or at a call into it). Every site loads a `f32` constant through `[rip + disp32]`: the ones
//! holding `200.0` (or `2.0`), told apart by the instructions around the load. Register choices
//! and frame offsets are not compared, so a build that only renames registers or moves a field
//! still matches. On 0.1.0.2498 each value is the instruction the AOB table's match plus the
//! loader's offset gives.

use crate::{Found, index::Index};
use iced_x86::{Code, Decoder, DecoderOptions, Instruction, Mnemonic, OpKind, Register};
use std::collections::HashMap;

/// Every name of this area with the RVA of its instruction (`rva` turns an address into one), or
/// why it missed.
pub fn names(ix: &Index<'_>, rva: &dyn Fn(usize) -> usize) -> Vec<(String, Found<usize>)> {
    let ceiling = Loads::of(ix, 200.0);
    let clamps = ceiling.matching(clamp);
    let pick = |found: &Found<Vec<usize>>, at: usize, what: &str| -> Found<usize> {
        match found {
            Ok(sites) if sites.len() == 2 => Ok(sites[at]),
            Ok(sites) => Err(format!("{what} matched {} times, not 2", sites.len())),
            Err(e) => Err(e.clone()),
        }
    };
    let one = |sites: Vec<usize>, what: &str| crate::one(what, &sites);
    let found = [
        // The user's clamp comes before the stream's in the voice store's code.
        (
            "volume_user_ceiling",
            pick(&Ok(clamps.clone()), 0, "volume clamp"),
        ),
        (
            "volume_stream_ceiling",
            pick(&Ok(clamps), 1, "volume clamp"),
        ),
        (
            "volume_engine_ceiling",
            one(ceiling.matching(engine_clamp), "volume engine clamp"),
        ),
        (
            "volume_menu_slider_call",
            one(ceiling.matching(menu_slider), "volume menu slider"),
        ),
        (
            "volume_stream_slider_drag",
            one(ceiling.matching(stream_drag), "stream slider drag"),
        ),
        (
            "volume_stream_slider_fill",
            one(ceiling.matching(stream_fill), "stream slider fill"),
        ),
        (
            "volume_stream_slider_keys",
            one(ceiling.matching(stream_keys), "stream slider keys").or_else(|first| {
                one(ceiling.matching(stream_keys_repeated), "stream slider keys")
                    .map_err(|second| format!("{first}; with a key-repeat count: {second}"))
            }),
        ),
        (
            "avatar_crop_zoom_slider_call",
            one(
                Loads::of(ix, 2.0).matching(avatar_zoom),
                "avatar crop slider",
            ),
        ),
    ];
    found
        .into_iter()
        .map(|(name, value)| (name.to_owned(), value.map(rva)))
        .collect()
}

/// The decoded instructions of the functions that load one `f32` constant, and where in them.
struct Loads {
    /// Each load: the function's instructions and the load's index among them.
    sites: Vec<(std::rc::Rc<Vec<Instruction>>, usize)>,
}

impl Loads {
    /// Every `[rip + disp32]` load of a 4-aligned read-only `f32` equal to `value`.
    fn of(ix: &Index<'_>, value: f32) -> Loads {
        let mut functions = HashMap::<usize, std::rc::Rc<Vec<Instruction>>>::new();
        let mut sites = Vec::new();
        for segment in &ix.image.segments {
            if segment.executable || segment.writable {
                continue;
            }
            let bytes = &segment.bytes;
            let mut at = 0;
            while at + 4 <= bytes.len() {
                let word = [bytes[at], bytes[at + 1], bytes[at + 2], bytes[at + 3]];
                if f32::from_le_bytes(word).to_bits() == value.to_bits() {
                    let constant = segment.addr + at;
                    for (site, _) in ix.loads_of(constant..constant + 1) {
                        let Some(func) = ix.function(site) else {
                            continue;
                        };
                        let code = functions
                            .entry(func.start)
                            .or_insert_with(|| std::rc::Rc::new(decode(ix, func.start, func.end)))
                            .clone();
                        if let Some(index) = code.iter().position(|insn| insn.ip() as usize == site)
                            && reads(&code[index], constant)
                        {
                            sites.push((code, index));
                        }
                    }
                }
                at += 4;
            }
        }
        Loads { sites }
    }

    /// The addresses of the loads `shape` accepts (it is handed the function's instructions and
    /// the load's index), in address order.
    fn matching(&self, shape: fn(&[Instruction], usize) -> bool) -> Vec<usize> {
        let mut found = self
            .sites
            .iter()
            .filter(|(code, at)| shape(code, *at))
            .map(|(code, at)| code[*at].ip() as usize)
            .collect::<Vec<_>>();
        found.sort_unstable();
        found.dedup();
        found
    }
}

/// The instructions of the function `start..end`, decoded straight through.
fn decode(ix: &Index<'_>, start: usize, end: usize) -> Vec<Instruction> {
    let Some(code) = ix.image.read(start, end.saturating_sub(start)) else {
        return Vec::new();
    };
    let mut decoder = Decoder::with_ip(64, code, start as u64, DecoderOptions::NONE);
    let mut out = Vec::new();
    while decoder.can_decode() {
        out.push(decoder.decode());
    }
    out
}

/// Whether `insn` reads `constant` through `[rip + disp32]`.
fn reads(insn: &Instruction, constant: usize) -> bool {
    (0..insn.op_count()).any(|op| insn.op_kind(op) == OpKind::Memory)
        && insn.is_ip_rel_memory_operand()
        && insn.ip_rel_memory_address() as usize == constant
}

/// The instruction `delta` places from `at`, if any.
fn near(code: &[Instruction], at: usize, delta: isize) -> Option<&Instruction> {
    at.checked_add_signed(delta).and_then(|at| code.get(at))
}

fn is(code: &[Instruction], at: usize, delta: isize, mnemonic: Mnemonic) -> bool {
    near(code, at, delta).is_some_and(|insn| insn.mnemonic() == mnemonic)
}

/// `xmm = xmm` registers of a two-register instruction.
fn regs(insn: &Instruction) -> Option<(Register, Register)> {
    (insn.op_count() == 2
        && insn.op0_kind() == OpKind::Register
        && insn.op1_kind() == OpKind::Register)
        .then(|| (insn.op0_register(), insn.op1_register()))
}

/// The user's and the stream's clamp: `test r8, r8; jne; xorps a, a; xorps b, b; maxss b, v;
/// movss c, [200]; minss c, b; xorps; ucomiss`.
fn clamp(code: &[Instruction], at: usize) -> bool {
    let load = &code[at];
    let Some(floor) = near(code, at, -1).and_then(regs) else {
        return false;
    };
    load.code() == Code::Movss_xmm_xmmm32
        && is(code, at, -1, Mnemonic::Maxss)
        && is(code, at, -2, Mnemonic::Xorps)
        && is(code, at, -3, Mnemonic::Xorps)
        && is(code, at, -4, Mnemonic::Jne)
        && is(code, at, -5, Mnemonic::Test)
        && near(code, at, 1).and_then(regs) == Some((load.op0_register(), floor.0))
        && is(code, at, 1, Mnemonic::Minss)
        && is(code, at, 2, Mnemonic::Xorps)
        && is(code, at, 3, Mnemonic::Ucomiss)
}

/// The voice driver's clamp: `movss c, [rip]; jmp; xorps a, a; maxss a, v; movss c, [200];
/// minss c, a`, right after a check of the volume's bits.
fn engine_clamp(code: &[Instruction], at: usize) -> bool {
    let load = &code[at];
    load.code() == Code::Movss_xmm_xmmm32
        && is(code, at, -1, Mnemonic::Maxss)
        && is(code, at, -2, Mnemonic::Xorps)
        && is(code, at, -3, Mnemonic::Jmp)
        && near(code, at, -4).is_some_and(|insn| {
            insn.code() == Code::Movss_xmm_xmmm32
                && insn.is_ip_rel_memory_operand()
                && insn.op0_register() == load.op0_register()
        })
        && is(code, at, 1, Mnemonic::Minss)
        && near(code, at, 1).is_some_and(|insn| insn.op0_register() == load.op0_register())
}

/// The volume slider of the menus: `movss xmm3, [rbx]; movss xmm2, [200]; xorps xmm1, xmm1;
/// call`, the slider's value, maximum and minimum.
fn menu_slider(code: &[Instruction], at: usize) -> bool {
    slider_args(code, at, Register::XMM2)
        && near(code, at, -1).is_some_and(|insn| {
            insn.code() == Code::Movss_xmm_xmmm32
                && insn.op0_register() == Register::XMM3
                && insn.op1_kind() == OpKind::Memory
                && !insn.is_ip_rel_memory_operand()
        })
        && is(code, at, 1, Mnemonic::Xorps)
        && is(code, at, 2, Mnemonic::Call)
}

/// Whether the load at `at` is `movss reg, [rip + ...]`.
fn slider_args(code: &[Instruction], at: usize, reg: Register) -> bool {
    code[at].code() == Code::Movss_xmm_xmmm32 && code[at].op0_register() == reg
}

/// The stream volume slider's drag: `call; mov r, rax; mov r, rdx; mulss v, [200];
/// movaps xmm0, v; call`.
fn stream_drag(code: &[Instruction], at: usize) -> bool {
    code[at].mnemonic() == Mnemonic::Mulss
        && is(code, at, -1, Mnemonic::Mov)
        && is(code, at, -2, Mnemonic::Mov)
        && is(code, at, -3, Mnemonic::Call)
        && near(code, at, 1)
            .and_then(regs)
            .is_some_and(|(dst, src)| dst == Register::XMM0 && src == code[at].op0_register())
        && is(code, at, 2, Mnemonic::Call)
}

/// The stream volume slider's fill: `ucomiss; ... cmovb; ... divss xmm0, [200]; movaps v, xmm0`.
fn stream_fill(code: &[Instruction], at: usize) -> bool {
    code[at].mnemonic() == Mnemonic::Divss
        && code[at].op0_register() == Register::XMM0
        && (1..=3).any(|back| is(code, at, -back, Mnemonic::Cmovb))
        && (2..=5).any(|back| is(code, at, -back, Mnemonic::Ucomiss))
        && is(code, at, 1, Mnemonic::Movaps)
}

/// The stream volume slider's step up: `test r8, r8; je; addss v, [rip]; minss v, [200]; jmp`.
fn stream_keys(code: &[Instruction], at: usize) -> bool {
    code[at].mnemonic() == Mnemonic::Minss
        && near(code, at, -1).is_some_and(|insn| {
            insn.mnemonic() == Mnemonic::Addss
                && insn.op0_register() == code[at].op0_register()
                && insn.is_ip_rel_memory_operand()
        })
        && is(code, at, -2, Mnemonic::Je)
        && is(code, at, -3, Mnemonic::Test)
        && is(code, at, 1, Mnemonic::Jmp)
}

/// [`stream_keys`], folding in a key-repeat count: `cvtsi2ss count, n; movss unit, [rip];
/// mulss count, unit; addss count, unit; minss count, [200]` (`count*unit + unit`, which is one
/// step's worth when the key is not held, as the old guarded single add was), with no guard or
/// trailing jump of its own, since a repeat count of 0 already gives the old result.
///
/// Canary 2.0.101441's stream slider has no site [`stream_keys`] matches, only this shape; but
/// Stable 2.0.101321 already has a site of this exact shape too, for an unrelated slider (most
/// likely a per-user row's volume key step, which this table has no name for), so this is tried
/// only as a fallback when [`stream_keys`] itself matches nothing, never merged into one query:
/// the two shapes are not interchangeable across one build, only across builds.
fn stream_keys_repeated(code: &[Instruction], at: usize) -> bool {
    code[at].mnemonic() == Mnemonic::Minss
        && near(code, at, -1).is_some_and(|add| {
            add.mnemonic() == Mnemonic::Addss
                && add.op0_register() == code[at].op0_register()
                && add.op1_kind() == OpKind::Register
                && near(code, at, -2).is_some_and(|mul| {
                    mul.mnemonic() == Mnemonic::Mulss
                        && mul.op0_register() == add.op0_register()
                        && mul.op1_register() == add.op1_register()
                })
                && near(code, at, -3).is_some_and(|unit| {
                    unit.code() == Code::Movss_xmm_xmmm32
                        && unit.is_ip_rel_memory_operand()
                        && unit.op0_register() == add.op1_register()
                })
        })
        && is(code, at, -4, Mnemonic::Cvtsi2ss)
}

/// The avatar crop slider: `movss xmm3, [rbx]; movss xmm1, [1.0]; movss xmm2, [2.0]; call`, the
/// value, minimum and maximum; the load of the maximum.
fn avatar_zoom(code: &[Instruction], at: usize) -> bool {
    slider_args(code, at, Register::XMM2)
        && near(code, at, -1).is_some_and(|insn| {
            insn.code() == Code::Movss_xmm_xmmm32
                && insn.op0_register() == Register::XMM1
                && insn.is_ip_rel_memory_operand()
        })
        && near(code, at, -2).is_some_and(|insn| {
            insn.code() == Code::Movss_xmm_xmmm32
                && insn.op0_register() == Register::XMM3
                && !insn.is_ip_rel_memory_operand()
        })
        && is(code, at, 1, Mnemonic::Call)
}
