//! Signature-table names of the behaviour plugins (AlwaysTrust, NoUnblockToJump, MessageLogger)
//! and the CDN picture URL builders, found structurally (see [`super`]).
//!
//! On 0.1.0.2498 each value equals the AOB table's; on 2.0.101321 and 2.0.101329 each is the one
//! function of the same shape.

use crate::{
    Found,
    index::{Func, Index, Native, Op, Value},
    one,
};

/// Every name of this area with its RVA (`rva` turns an address into one), or why it missed.
pub fn names(ix: &Index<'_>, rva: &dyn Fn(usize) -> usize) -> Vec<(String, Found<usize>)> {
    let mut found: Vec<(String, Found<usize>)> = Vec::new();
    let mut put = |name: &str, value: Found<usize>| found.push((name.to_owned(), value.map(rva)));

    let download = suspicious_download(ix);
    put("link_suspicious_download", download.clone());
    put(
        "link_protocol_trusted",
        download.and_then(|download| protocol_trusted(ix, download)),
    );
    put("jump_rejection", jump_rejection(ix));
    put("last_editable_pick", last_editable_pick(ix));
    found
}

/// Whether `func` loads a string starting with `prefix`.
fn loads_prefix(ix: &Index<'_>, func: &Func<'_>, prefix: &[u8]) -> bool {
    func.loads()
        .into_iter()
        .any(|at| ix.image.read(at, prefix.len()) == Some(prefix))
}

/// Whether `func` writes `value` as the first word of what its first argument points to, through
/// any register (the out pointer is moved into a callee-saved one first).
fn stores_first_word(func: &Func<'_>, value: u64) -> bool {
    let steps = func.steps();
    steps.iter().enumerate().any(|(at, step)| match step.op {
        Op::Store {
            value: Value::Imm(imm),
            offset: 0,
            size: 8,
            ..
        } => imm == value,
        // `movabs rax, imm; mov [out], rax`.
        Op::Store {
            value: Value::Reg(reg),
            offset: 0,
            size: 8,
            ..
        } => steps[..at]
            .iter()
            .rev()
            .find(|before| before.writes & 1 << reg != 0)
            .is_some_and(|before| matches!(before.op, Op::Imm { value: v, .. } if v == value)),
        _ => None::<()>.is_some(),
    })
}

/// `suspicious_download(out: *mut Option<Sus>, url, len) -> out`: the one function that loads the
/// download paths it looks for (`…/downloads/releases/download…archive/refs/…`) and writes
/// `None` (`u64::MAX`) as its output's first word.
fn suspicious_download(ix: &Index<'_>) -> Found<usize> {
    let mut found = ix
        .text(b"archive/refs")
        .into_iter()
        .flat_map(|hit| ix.loaders(hit..hit + 1).iter().copied().collect::<Vec<_>>())
        .filter(|func| stores_first_word(func, u64::MAX))
        .map(|func| func.start)
        .collect::<Vec<_>>();
    found.sort_unstable();
    found.dedup();
    one("suspicious download detector", &found)
}

/// `is_protocol_trusted(ctx, url, len) -> bool`. The link classifier is the caller of
/// [`suspicious_download`] that also loads `/quest-preview`; of its callees, the protocol check is
/// the one that a small "open unless trusted" wrapper also calls first, testing its answer.
fn protocol_trusted(ix: &Index<'_>, download: usize) -> Found<usize> {
    const WRAPPER: usize = 0x80;
    let classifiers = ix
        .func(download)?
        .callers()
        .iter()
        .filter(|func| loads_prefix(ix, func, b"/quest-preview"))
        .map(|func| func.start)
        .collect::<Vec<_>>();
    let classifier = ix.func(one("link classifier", &classifiers)?)?;
    let mut callees = classifier.calls();
    callees.sort_unstable();
    callees.dedup();
    let found = callees
        .into_iter()
        .filter(|&callee| {
            ix.func(callee).is_ok_and(|check| {
                check.size() <= WRAPPER
                    && check.callers().len() == 2
                    && check.callers().iter().any(|wrapper| {
                        wrapper.start != classifier.start
                            && wrapper.size() <= WRAPPER
                            && wrapper.calls().first() == Some(&callee)
                            && tests_after_call(wrapper, callee)
                    })
            })
        })
        .collect::<Vec<_>>();
    one("protocol trust check", &found)
}

/// Whether `func` tests `al` right after its call to `callee`.
fn tests_after_call(func: &Func<'_>, callee: usize) -> bool {
    let steps = func.steps();
    steps.windows(2).any(|pair| {
        matches!(pair[0].op, Op::Call(target) if target == callee)
            && matches!(pair[1].native, Native::X86(iced_x86::Mnemonic::Test))
    })
}

/// `jump_rejection(out: *mut JumpRejection, client, message) -> out`: the one function that
/// writes the three refusals (`0x8000_0000_0000_0001`, `…02`) and "allowed"
/// (`0x8000_0000_0000_0000`) as its output's first word, and formats the refusal's text.
fn jump_rejection(ix: &Index<'_>) -> Found<usize> {
    const ALLOWED: u64 = 0x8000_0000_0000_0000;
    let mut found = ix
        .literal(b"a Display implementation returned an error")
        .iter()
        .filter(|func| {
            (0..3).all(|kind| stores_first_word(func, ALLOWED | kind))
                && checks_client_message_first(ix, func)
        })
        .map(|func| func.start)
        .collect::<Vec<_>>();
    found.sort_unstable();
    found.dedup();
    one("jump rejection check", &found)
}

/// Whether `func` first asks a check about `(client, message)`, its second and third arguments
/// moved into the first and second, and branches on the answer.
fn checks_client_message_first(ix: &Index<'_>, func: &Func<'_>) -> bool {
    let (Some(first), Some(second), Some(third)) = (ix.isa.arg(0), ix.isa.arg(1), ix.isa.arg(2))
    else {
        return false;
    };
    let steps = func.steps();
    let Some(call) = steps.iter().position(|step| matches!(step.op, Op::Call(_))) else {
        return false;
    };
    let moved = |dst, src| {
        steps[..call]
            .iter()
            .any(|step| step.op == Op::Move { dst, src })
    };
    moved(first, second)
        && moved(second, third)
        && steps
            .get(call + 1)
            .is_some_and(|step| matches!(step.native, Native::X86(iced_x86::Mnemonic::Test)))
}

/// The predicate `chat::EditLastMessage`'s scan calls on each message, newest first:
/// `fn(&&user, &(message, deleted)) -> Option<&Message>` that answers `None` for a deleted entry
/// (`cmp byte [entry + 8], 0`), else calls the editable check on `&message.inner` (`+0x10`) and
/// hands that back when it says yes. Its one caller walks the list backwards, 16 bytes a step.
fn last_editable_pick(ix: &Index<'_>) -> Found<usize> {
    const SMALL: usize = 0x40;
    let entry = ix.isa.arg(1).ok_or("no second argument register")?;
    let heads = ix.heads(4, |head| {
        head.iter().any(|step| {
            matches!(step.op, Op::CmpMem { base, offset: 8, size: 1, value: 0 } if base == entry)
        })
    });
    let found = heads
        .iter()
        .filter(|func| func.size() <= SMALL && func.calls().len() == 1)
        .filter(|func| {
            func.steps()
                .iter()
                .any(|step| matches!(step.native, Native::X86(iced_x86::Mnemonic::Cmovne)))
                && func
                    .steps()
                    .iter()
                    .any(|step| matches!(step.op, Op::Offset { offset: 0x10, .. }))
        })
        .filter(|func| {
            let callers = func.callers();
            callers.len() == 1
                && callers.iter().all(|scan| {
                    scan.steps()
                        .iter()
                        .any(|step| matches!(step.op, Op::Offset { offset: -0x10, .. }))
                })
        })
        .map(|func| func.start)
        .collect::<Vec<_>>();
    one("last editable message predicate", &found)
}
