//! Signature-table names of the list orders (PinDMs, BetterFolders; 2.3.19), found structurally
//! (see [`super`]).
//!
//! `dm_list_ids` is `(state, cx) -> &[u64]`, the DM list's channel ids: it reads two words of the
//! list's state (the selectors model's id and generation), looks the model up through
//! `&cx + 0x28`, checks its type and answers the ids of its `Arc` (`+0x18`/`+0x20`), or `(8, 0)`
//! when there is none. The DM list's row (`dm-item`) is among its callers. On 0.1.0.2498 the value
//! equals the AOB table's; 2.0.x has the same function, the words at `+0xaf0`/`+0xaf4`.
//!
//! `dm_list_sync` is the DM list section's sync step, `(out, section, at, visible, force, window,
//! cx)`: it compares the list's layout key and, when `force` (a byte, the fifth argument) is set
//! or the key changed, calls the section's sync, which reads the ids (three calls of
//! `dm_list_ids`) and, only when forced, hands the virtual list its new rows. It is the sync's
//! only caller; the sections' framework calls it through a table each time it lays the section
//! out (Stable 2.0.101321). It syncs only when its `visible` byte (fourth argument) is set and
//! the first word at its third argument is 0 ([`idle_tested`]); else `force` only resets the
//! list. PinDMs sets `force` on the first such call after a change of its categories, so the
//! list takes the new order at once, as it does after a real change of the DM data.
//!
//! `rail_items_clone` has no structural locator yet: nothing tells the rail's item copy from the
//! other `to_vec`s of 0x48-byte items (about 600 on 0.1.0.2498 and 2.0.x).

use crate::{
    Found,
    index::{Func, Index, Op},
};

/// The id the DM list gives a DM row.
const DM_ITEM: &[u8] = b"dm-item";
/// The largest `dm_list_ids`.
const DM_LIST_IDS: usize = 0x100;
/// How many steps open `dm_list_ids` before its first call.
const HEAD: usize = 12;

/// Every name of this area with its RVA (`rva` turns an address into one), or why it missed.
pub fn names(ix: &Index<'_>, rva: &dyn Fn(usize) -> usize) -> Vec<(String, Found<usize>)> {
    let ids = dm_list_ids(ix);
    let sync = ids
        .as_ref()
        .map_err(Clone::clone)
        .and_then(|&ids| dm_list_sync(ix, ids));
    vec![
        ("dm_list_ids".to_owned(), ids.map(rva)),
        ("dm_list_sync".to_owned(), sync.map(rva)),
    ]
}

/// How many times the section's sync calls `dm_list_ids` (the row count, the shown range, the
/// first sync's selection): what tells it from the list's other readers (one or two calls).
const SYNC_IDS_CALLS: usize = 3;

/// Among the functions that call `ids` [`SYNC_IDS_CALLS`] times or more, the only one whose own
/// only caller hands it its fifth argument, a byte, as the third ([`force_forwarded`]) and tests
/// the idle word ([`idle_tested`]): more than one such caller of `ids` can exist (2.0.101652
/// has two), but only the real sync's caller is shaped like the sync step, so that shape, not
/// the raw call count, is what picks the one.
fn dm_list_sync(ix: &Index<'_>, ids: usize) -> Found<usize> {
    let ids_func = ix.func(ids)?;
    let syncs = ids_func
        .callers()
        .filter(|f| f.calls().iter().filter(|&&c| c == ids).count() >= SYNC_IDS_CALLS);
    let wrappers = syncs
        .iter()
        .filter_map(|sync| {
            let wrapper = sync.callers().one("dm list sync step").ok()?;
            (force_forwarded(ix, &wrapper, sync.start) && idle_tested(ix, &wrapper))
                .then_some(wrapper.start)
        })
        .collect::<Vec<_>>();
    crate::only(wrappers, "dm list sync step")
}

/// How many steps open the sync step before its idle test (2.0.101652 makes an early call ahead
/// of the test and caches the third argument across it first, pushing the test further out than
/// a build that tests it right away).
const IDLE_HEAD: usize = 48;

/// Whether `func` opens with `cmp qword ptr [third argument], 0`: the "shown and idle" test the
/// loader's stub repeats before it forces a sync (with its `visible` byte, the fourth argument).
/// The argument may be tested in a register it was moved to (2.0.101652 keeps it across an earlier
/// call); a register written since no longer holds it.
fn idle_tested(ix: &Index<'_>, func: &Func<'_>) -> bool {
    let Some(third) = ix.isa.arg(2) else {
        return false;
    };
    let mut holds = 1_u32 << third;
    func.head(IDLE_HEAD).iter().any(|step| {
        if let Op::CmpMem {
            base,
            offset: 0,
            size: 8,
            value: 0,
        } = step.op
            && holds & 1 << base != 0
        {
            return true;
        }
        let moved = match step.op {
            Op::Move { dst, src } if holds & 1 << src != 0 => 1 << dst,
            _ => 0,
        };
        holds = holds & !step.writes | moved;
        false
    })
}

/// Whether `func` calls `callee` with, as its third argument, the byte `func` was given as its
/// fifth (the first on the stack on Win64): the `force` flag of the sync step.
fn force_forwarded(ix: &Index<'_>, func: &Func<'_>, callee: usize) -> bool {
    let Some(third) = ix.isa.arg(2) else {
        return false;
    };
    let mut found = false;
    crate::index::flow::walk(
        ix.isa,
        &crate::locate::framed_steps(func),
        |_, step, regs| {
            if step.op == Op::Call(callee)
                && let crate::index::flow::Val::Spilled { slot, bias: 0 } = regs[usize::from(third)]
                && crate::locate::stack_arg(ix, slot) == Some(4)
            {
                found = true;
            }
        },
    );
    found
}

/// The one callee of the DM row's function (the loader of `dm-item`) that opens with `&cx + 0x28`
/// and two 4-byte reads of its state, a word apart, and answers `(8, 0)` when the model is gone.
fn dm_list_ids(ix: &Index<'_>) -> Found<usize> {
    let rows = ix.literal(DM_ITEM);
    if rows.is_empty() {
        return Err("dm-item matched 0 times".to_owned());
    }
    let mut callees = rows.iter().flat_map(Func::calls).collect::<Vec<_>>();
    callees.sort_unstable();
    callees.dedup();
    let found = callees
        .into_iter()
        .filter(|&callee| ix.func(callee).is_ok_and(|func| ids_shape(ix, &func)))
        .collect::<Vec<_>>();
    crate::one("dm_list_ids", &found)
}

/// Whether `func` has `dm_list_ids`' shape (see [`dm_list_ids`]).
fn ids_shape(ix: &Index<'_>, func: &Func<'_>) -> bool {
    let (Some(state), Some(cx), Some(ret)) = (ix.isa.arg(0), ix.isa.arg(1), Some(ix.isa.ret()))
    else {
        return false;
    };
    let second_ret: u8 = 2;
    if func.size() > DM_LIST_IDS {
        return false;
    }
    let steps = func.steps();
    let first_call = steps
        .iter()
        .position(|step| matches!(step.op, Op::Call(_)))
        .unwrap_or(steps.len());
    let head = &steps[..first_call.min(HEAD)];
    let cx_models = head
        .iter()
        .any(|step| matches!(step.op, Op::Offset { base, offset: 0x28, .. } if base == cx));
    let words = head
        .iter()
        .filter_map(|step| match step.op {
            Op::Load {
                base,
                offset,
                size: 4,
                ..
            } if base == state => Some(offset),
            _ => None,
        })
        .collect::<Vec<_>>();
    let pair = matches!(words[..], [first, second] if second == first + 4);
    // `mov eax, 8` and `xor edx, edx`: the empty slice.
    let empty = steps.windows(2).any(|two| {
        matches!(
            (two[0].op, two[1].op),
            (Op::Imm { reg: a, value: 8 }, Op::Imm { reg: b, value: 0 })
                | (Op::Imm { reg: b, value: 0 }, Op::Imm { reg: a, value: 8 })
                if a == ret && b == second_ret
        )
    });
    cx_models && pair && empty
}
