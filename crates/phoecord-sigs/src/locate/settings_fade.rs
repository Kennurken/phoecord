//! The settings layer's open and close animation BetterSettings turns off (`disableFade`, P.76).
//!
//! `discord_desktop_workspace::nav::layer_host` draws Phoenix's full-window layers (the user,
//! server and channel settings among them) and animates each: a spring fades and scales the layer
//! in as it opens (`layer-appear`) and out as it closes, and a second one fades in a settings
//! view's sidebar (`standard-sidebar-view-fade`). The render reads a "no motion" byte of the
//! layer's state: when it is set the layer shows at once at full opacity and scale, and is taken
//! away at once when it closes. Three branch rewrites make the render act as if that byte were
//! set, and skip the sidebar fade, for every layer the host draws, as Vencord's patches do on the
//! web's `Layer` and `standardSidebarView`:
//!
//! - **open**: the `je` taken when the byte is clear, into the appear spring, gets a zero
//!   displacement, so it falls through to the "already shown" value either way;
//! - **close**: the `jne` taken when the byte is set, into the at-once removal, becomes a `jmp`;
//!   Stable 2.0.101652 has it the other way round, a `je` past the removal that follows it, which
//!   gets a zero displacement;
//! - **sidebar**: the `je` taken when a layer has no sidebar fade becomes a `jmp`.
//!
//! The render is the one function loading the `standard-sidebar-view-fade` id; the byte is the
//! one compared with zero right before the call that opens the layer through the function loading
//! `layer-appear`. x86-64 only.

use crate::{
    Found,
    index::{Func, Index, Isa, Op, Step, Value},
    locate::CodePatch,
    one,
};

/// The sidebar fade's animation id.
const SIDEBAR_FADE: &[u8] = b"standard-sidebar-view-fade";
/// The layer appear spring's animation id.
const LAYER_APPEAR: &[u8] = b"layer-appear";
/// How many steps before the sidebar fade id its gate's branch may come.
const GATE: usize = 4;
/// How many steps before the id its gate may come where the fade's key is hashed inline in between
/// (Stable 2.0.101652: 26).
const FAR_GATE: usize = 40;
/// How many steps the block such a gate skips to takes to jump past the fade.
const SKIP: usize = 2;
/// What the render writes to the layer's state to take it away at once.
const REMOVED: u64 = 2;
/// How many bytes past the open branch's target the call into the appear spring may come
/// (`lea`, `mov dl, 1`, two `mov`s on 2.0.101321).
const OPEN_BLOCK: usize = 0x20;

/// The three branch sites, as addresses.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SettingsFade {
    /// The layer host's render.
    pub render: usize,
    /// The `je` into the appear spring when a layer opens.
    pub open: usize,
    /// The `jne` into the at-once removal when a layer closes.
    pub close: usize,
    /// The `je` past the sidebar fade.
    pub sidebar: usize,
}

pub fn settings_fade(ix: &Index<'_>) -> Found<SettingsFade> {
    if !matches!(ix.isa, Isa::X86_64 { .. }) {
        return Err("x86-64 only".to_owned());
    }
    let ids = loads(ix, SIDEBAR_FADE);
    let id = one("standard-sidebar-view-fade id", &ids)?;
    let render = ix
        .function(id)
        .ok_or("the layer host render has no function bounds")?;
    let steps = render.steps();
    let sidebar = sidebar_gate(&steps, id)?;
    let appear = appear(ix, &render)?;
    let (flag, open) = open_branch(&steps, appear)?;
    let close = close_branch(&steps, flag, open)?;
    Ok(SettingsFade {
        render: render.start,
        open,
        close,
        sidebar,
    })
}

/// The patches that turn the animations off, in the order to write them: open, close, sidebar.
pub fn fade_patches(ix: &Index<'_>) -> Found<[CodePatch; 3]> {
    let found = settings_fade(ix)?;
    let read = |site: usize| {
        ix.image
            .read(site, 2)
            .ok_or_else(|| format!("{site:#x} is unmapped"))
    };
    let open = match read(found.open)? {
        // `je rel32`: its displacement made zero.
        [0x0F, 0x84] => CodePatch::at(ix, found.open + 2, &[0; 4])?,
        // `je rel8`.
        [0x74, _] => CodePatch::at(ix, found.open + 1, &[0])?,
        other => return Err(format!("the open branch {other:02x?} is no je")),
    };
    let close = match read(found.close)? {
        // `jne rel32` made `nop; jmp rel32`, the same displacement.
        [0x0F, 0x85] => CodePatch::at(ix, found.close, &[0x90, 0xE9])?,
        [0x75, _] => CodePatch::at(ix, found.close, &[0xEB])?,
        // `je` past the removal: its displacement made zero, where the removal does follow.
        [0x0F, 0x84] if removes_after(&ix.func(found.render)?.steps(), found.close) => {
            CodePatch::at(ix, found.close + 2, &[0; 4])?
        }
        [0x74, _] if removes_after(&ix.func(found.render)?.steps(), found.close) => {
            CodePatch::at(ix, found.close + 1, &[0])?
        }
        other => return Err(format!("the close branch {other:02x?} does not fit")),
    };
    let sidebar = match read(found.sidebar)? {
        [0x0F, 0x84] => CodePatch::at(ix, found.sidebar, &[0x90, 0xE9])?,
        [0x74, _] => CodePatch::at(ix, found.sidebar, &[0xEB])?,
        other => return Err(format!("the sidebar branch {other:02x?} is no je")),
    };
    for patch in [&open, &close, &sidebar] {
        // The writer takes a patch inside one cache line.
        if patch.site / 64 != (patch.site + patch.len - 1) / 64 {
            return Err(format!(
                "the patch at {:#x} crosses a cache line",
                patch.site
            ));
        }
    }
    Ok([open, close, sidebar])
}

/// The code sites loading `text`, whether or not the pool ends it with a NUL.
fn loads(ix: &Index<'_>, text: &[u8]) -> Vec<usize> {
    let mut sites = ix
        .text(text)
        .into_iter()
        .flat_map(|hit| ix.loads_of(hit..hit + 1))
        .map(|(site, _)| site)
        .collect::<Vec<_>>();
    sites.sort_unstable();
    sites.dedup();
    sites
}

/// Whether the step after `branch` marks the layer as taken away.
fn removes_after(steps: &[Step], branch: usize) -> bool {
    steps
        .iter()
        .position(|step| step.at == branch)
        .and_then(|at| steps.get(at + 1))
        .is_some_and(|step| {
            matches!(
                step.op,
                Op::Store {
                    value: Value::Imm(REMOVED),
                    size: 1,
                    ..
                }
            )
        })
}

/// The branch before the sidebar fade id that skips its block, after the gate's call.
fn sidebar_gate(steps: &[Step], id: usize) -> Found<usize> {
    let at = steps
        .iter()
        .position(|step| step.at == id)
        .ok_or("the sidebar fade id is not decoded")?;
    let window = &steps[at.saturating_sub(GATE)..at];
    let Some(branch) = window
        .iter()
        .rposition(|step| matches!(step.op, Op::Branch(target) if target > id))
    else {
        return far_gate(steps, at);
    };
    if !window[..branch]
        .iter()
        .any(|step| matches!(step.op, Op::Call(_)))
    {
        return Err("the sidebar fade's branch follows no gate call".to_owned());
    }
    Ok(window[branch].at)
}

/// The gate where the fade's key is hashed between it and the id (`at` in `steps`): the one branch
/// right after a call into a block, itself before the id, that at once jumps past the id.
fn far_gate(steps: &[Step], at: usize) -> Found<usize> {
    let id = steps[at].at;
    let from = at.saturating_sub(FAR_GATE);
    let leaves = |target: usize| {
        steps
            .iter()
            .position(|step| step.at == target)
            .is_some_and(|block| {
                steps[block..]
                    .iter()
                    .take(SKIP)
                    .any(|step| matches!(step.op, Op::Jump(past) if past > id))
            })
    };
    let found = (from..at)
        .filter(|&n| matches!(steps[n].op, Op::Branch(target) if target < id && leaves(target)))
        .filter(|&n| {
            steps[n.saturating_sub(GATE - 1)..n]
                .iter()
                .any(|step| matches!(step.op, Op::Call(_)))
        })
        .map(|n| steps[n].at)
        .collect::<Vec<_>>();
    match found[..] {
        [gate] => Ok(gate),
        [] => Err("no branch skips the sidebar fade".to_owned()),
        _ => Err(format!("{} branches skip the sidebar fade", found.len())),
    }
}

/// The render's callee that loads the `layer-appear` id, called twice (open and close).
fn appear(ix: &Index<'_>, render: &Func<'_>) -> Found<usize> {
    let loaders = loads(ix, LAYER_APPEAR)
        .into_iter()
        .filter_map(|site| ix.function(site).map(|func| func.start))
        .collect::<Vec<_>>();
    let mut called = render
        .calls()
        .into_iter()
        .filter(|target| loaders.contains(target))
        .collect::<Vec<_>>();
    called.sort_unstable();
    called.dedup();
    let appear = one("layer appear spring", &called)?;
    let sites = render
        .calls_at()
        .into_iter()
        .filter(|&(_, target)| target == appear)
        .count();
    if sites != 2 {
        return Err(format!("the layer appear spring is called {sites} times"));
    }
    Ok(appear)
}

/// The "no motion" byte (`base`, `offset`) and the `je` on it that goes into the appear spring's
/// opening call.
fn open_branch(steps: &[Step], appear: usize) -> Found<((u8, isize), usize)> {
    let calls = steps
        .iter()
        .filter(|step| step.op == Op::Call(appear))
        .map(|step| step.at)
        .collect::<Vec<_>>();
    let mut found = Vec::new();
    for (at, pair) in steps.windows(2).enumerate() {
        let Op::CmpMem {
            base,
            offset,
            size: 1,
            value: 0,
        } = pair[0].op
        else {
            continue;
        };
        let Op::Branch(target) = pair[1].op else {
            continue;
        };
        if calls
            .iter()
            .any(|&call| (target..target + OPEN_BLOCK).contains(&call))
        {
            found.push(((base, offset), steps[at + 1].at));
        }
    }
    one("layer open branch", &found)
}

/// The other `cmp byte [flag], 0` followed by a branch: the close test.
fn close_branch(steps: &[Step], flag: (u8, isize), open: usize) -> Found<usize> {
    let found = steps
        .windows(2)
        .filter_map(|pair| match (pair[0].op, pair[1].op) {
            (
                Op::CmpMem {
                    base,
                    offset,
                    size: 1,
                    value: 0,
                },
                Op::Branch(_),
            ) if (base, offset) == flag && pair[1].at != open => Some(pair[1].at),
            _ => None,
        })
        .collect::<Vec<_>>();
    one("layer close branch", &found)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        image::Format,
        index::{
            op,
            test_image::{BASE, image},
        },
    };

    fn steps(code: &[u8]) -> Vec<Step> {
        let end = BASE + code.len();
        let img = image(Format::Pe, code.to_vec());
        op::decode(&img, Isa::X86_64 { win64: true }, BASE, end)
    }

    /// `call; nop; test al, al; je skip; nop; jmp on; skip: movaps xmm0, xmm1; jmp past; on: lea
    /// rcx, [id]; nop x8; past: ret`, the shape of Stable 2.0.101652.
    const FAR: &[u8] = &[
        0xE8, 0x15, 0, 0, 0, 0x90, 0x84, 0xC0, 0x74, 0x03, 0x90, 0xEB, 0x05, 0x0F, 0x28, 0xC1,
        0xEB, 0x08, 0x48, 0x8D, 0x0D, 0, 0, 0, 0, 0x90, 0xC3,
    ];
    /// Where `FAR`'s `je` and `lea` are.
    const FAR_JE: usize = 8;
    const FAR_ID: usize = 18;

    #[test]
    fn a_gate_before_the_hashed_key_is_found_by_where_it_skips_to() {
        let gate = sidebar_gate(&steps(FAR), BASE + FAR_ID);
        assert_eq!(gate, Ok(BASE + FAR_JE));
    }

    #[test]
    fn a_branch_that_stays_before_the_id_is_no_gate() {
        let mut code = FAR.to_vec();
        // The skipped-to block now goes on to the id.
        code[17] = 0;
        assert!(sidebar_gate(&steps(&code), BASE + FAR_ID).is_err());
        // No call decides it.
        let mut code = FAR.to_vec();
        code[..5].fill(0x90);
        assert!(sidebar_gate(&steps(&code), BASE + FAR_ID).is_err());
    }

    #[test]
    fn only_a_branch_before_the_removal_is_one() {
        // `je +0x10; mov byte ptr [r8+61h], 2`, then the same with 1.
        let removal = [0x74, 0x10, 0x41, 0xC6, 0x40, 0x61, 0x02];
        assert!(removes_after(&steps(&removal), BASE));
        let other = [0x74, 0x10, 0x41, 0xC6, 0x40, 0x61, 0x01];
        assert!(!removes_after(&steps(&other), BASE));
    }
}
