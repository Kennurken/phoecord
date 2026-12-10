//! Signature-table names of the list orders (PinDMs, BetterFolders; 2.3.19), found structurally
//! (see [`super`]).
//!
//! `dm_list_ids` is `(state, cx) -> &[u64]`, the DM list's channel ids: it reads two words of the
//! list's state (the selectors model's id and generation), looks the model up through
//! `&cx + 0x28`, checks its type and answers the ids of its `Arc` (`+0x18`/`+0x20`), or `(8, 0)`
//! when there is none. The DM list's row (`dm-item`) is among its callers. On 0.1.0.2498 the value
//! equals the AOB table's; 2.0.x has the same function, the words at `+0xaf0`/`+0xaf4`.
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
    vec![("dm_list_ids".to_owned(), dm_list_ids(ix).map(rva))]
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
