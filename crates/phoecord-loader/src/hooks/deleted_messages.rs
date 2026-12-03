//! MessageLogger's client patches (task 2.4.11): the client's own logic skips the messages
//! MessageLogger keeps on screen after their deletion, as Vencord's MessageLogger has it.
//!
//! MessageLogger turns a deletion into an update, so the client still holds such a message as
//! an ordinary one. Without a patch the Up arrow (`chat::EditLastMessage`) opens the editor on a
//! deleted message of yours, whose edit then fails.
//!
//! # Replies
//!
//! Needs no patch here. Vencord makes the client's `ReferencedMessageStore` ignore deletions so
//! a reply's preview keeps the deleted message; MessageLogger already keeps the deletion of a
//! message it holds from the client (an update arrives instead), so the preview stays.
//!
//! # Actions
//!
//! The message menu leaves out the actions that would fail on such a message (edit, reply,
//! forward, thread, pin, delete, mark unread, bookmark, reminder), as Vencord's MessageLogger
//! does: the context menu hook takes each one out right after the client appended it
//! (`hooks::context_menu::HideDeleted`, with [`deleted`]).
//!
//! # Edit-last
//!
//! From ken's static RE of 0.1.0.2208 (private recon note
//! `ken-static-2.4.11-edit-last-2026-12-03.md`): the action's handler asks the message store for
//! the channel's last editable message. The store walks the channel's messages newest first and
//! calls one small predicate on each ([`crate::hooks::found::LastEditablePick`]): it returns the
//! message when it is the user's and editable, else null, and the walk stops at the first
//! message it returns. The detour calls the original and turns a message MessageLogger marked
//! deleted into null, so the walk goes on to the one before it.
//!
//! Windows x64: `pick(env, item) -> *const Message`, `item` a 16-byte slot of the channel's
//! list. A returned message holds its id at [`MESSAGE_ID`].
//!
//! The marks are those of the built-in plugin in this process ([`deleted`]): an in-process
//! launch. Through the proxy nothing is marked here and the patch changes nothing. On with
//! `[plugins.message_logger] enabled = true`. **Not run on Phoenix** (2.5.1).

use super::abi::Memory;

/// In a message the predicate returns: its id.
pub const MESSAGE_ID: usize = 0x1d8;

/// Whether the message at `msg` (as the predicate returned it) must be skipped: its id is one
/// `deleted` says yes to. A message whose id cannot be read is kept, as the client chose it.
pub fn skip(mem: &dyn Memory, msg: usize, deleted: impl Fn(u64) -> bool) -> bool {
    if msg == 0 {
        return false;
    }
    msg.checked_add(MESSAGE_ID)
        .and_then(|at| mem.word(at))
        .is_some_and(|id| id != 0 && deleted(id as u64))
}

/// The ids MessageLogger keeps after their deletion, in this process.
pub fn deleted(id: u64) -> bool {
    phoecord_plugins::message_logger::shared_marks().is_deleted(id)
}

#[cfg(all(windows, target_arch = "x86_64"))]
pub use install::prepare_edit_last;

#[cfg(all(windows, target_arch = "x86_64"))]
mod install {
    use super::{deleted, skip};
    use crate::hook::{HookError, HookSet};
    use crate::hooks::detour::ProcessMemory;
    use std::sync::atomic::{AtomicUsize, Ordering};

    /// Windows x64: the scan's predicate, `pick(env, item) -> message or null`.
    type PickFn = unsafe extern "C-unwind" fn(usize, usize) -> usize;

    /// The relocated original, set before the hook set is installed.
    static ORIGINAL: AtomicUsize = AtomicUsize::new(0);

    /// Prepares the detour over the predicate at `target`.
    ///
    /// # Safety
    /// `target` must be the entry of the scan's predicate, located by its signature, with enough
    /// relocatable bytes at its start.
    pub unsafe fn prepare_edit_last(set: &mut HookSet, target: usize) -> Result<(), HookError> {
        // SAFETY: forwarded from the caller's contract; `pick` has the signature and ABI of the
        // function it covers and passes both arguments to it unchanged.
        let hook = unsafe { set.add(target as *const (), pick as PickFn as *const ()) }?;
        // Stored before the set is installed, so the detour never runs without it.
        ORIGINAL.store(hook.original() as usize, Ordering::Release);
        Ok(())
    }

    /// The client's own predicate; a message MessageLogger marked deleted is not picked.
    unsafe extern "C-unwind" fn pick(env: usize, item: usize) -> usize {
        // SAFETY: the trampoline of the function this detour covers, stored before the detour
        // was installed; both arguments are passed on as received.
        let msg = unsafe {
            let original: PickFn = std::mem::transmute(ORIGINAL.load(Ordering::Acquire));
            original(env, item)
        };
        if skip(&ProcessMemory, msg, deleted) {
            0
        } else {
            msg
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    struct Words(HashMap<usize, u64>);
    impl Memory for Words {
        fn read(&self, addr: usize, buf: &mut [u8]) -> bool {
            self.0.get(&addr).is_some_and(|word| {
                let bytes = word.to_le_bytes();
                buf.copy_from_slice(&bytes[..buf.len()]);
                true
            })
        }
    }

    const MSG: usize = 0x5000;

    fn message(id: u64) -> Words {
        Words(HashMap::from([(MSG + MESSAGE_ID, id)]))
    }

    #[test]
    fn a_deleted_message_is_skipped_and_others_are_kept() {
        let deleted = |id| id == 42;
        assert!(skip(&message(42), MSG, deleted));
        assert!(!skip(&message(43), MSG, deleted));
    }

    #[test]
    fn nothing_picked_or_unreadable_is_left_as_the_client_chose() {
        let all = |_| true;
        assert!(!skip(&message(42), 0, all), "null stays null");
        assert!(
            !skip(&Words(HashMap::new()), MSG, all),
            "unreadable is kept"
        );
        assert!(!skip(&message(0), MSG, all), "no id is kept");
    }
}
