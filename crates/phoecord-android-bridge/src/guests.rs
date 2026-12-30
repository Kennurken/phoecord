//! What is remembered of each guest (one running Phoenix): its accounts, its gateway connections
//! and what waits for it.
//!
//! No method calls a plugin, so none can come back here while the lock is held.

use phoecord_core::Val;
use std::collections::{HashMap, VecDeque};
use std::sync::{Mutex, MutexGuard, PoisonError};

/// Gateway connections of one guest: one per account, and one that was lost without a word.
const MAX_SOCKETS: usize = 8;
const MAX_ACCOUNTS: usize = 32;
/// The most payloads that wait for a guest, as on the desktop; the oldest go first.
const MAX_QUEUED: usize = 1024;
/// Frames for Discord that wait for one guest; the oldest go first. Discord closes a connection
/// that gets more than 120 a minute.
const MAX_FRAMES: usize = 64;
/// Requests of one guest without an answer; the oldest go first. A cancelled one never gets one.
const MAX_ASKED: usize = 256;

#[derive(Default)]
pub struct Guests(Mutex<State>);

#[derive(Default)]
struct State {
    guests: HashMap<i64, Guest>,
    /// Counts up each time a guest shows itself.
    clock: u64,
}

#[derive(Default)]
struct Guest {
    /// When it last showed itself, by [`State::clock`].
    seen: u64,
    accounts: Vec<u64>,
    /// The one that brought the newest dispatch last.
    sockets: Vec<Socket>,
    asked: VecDeque<(u32, Asked)>,
    /// For the client, each with the account whose event queued it.
    queue: VecDeque<(Option<u64>, Val)>,
    /// The connections the client has signed in on, and as whom. Voice connections never are here.
    signed_in: Vec<(u32, Option<u64>)>,
    /// For Discord, each with the account it is to go out as.
    frames: VecDeque<(Option<u64>, Val)>,
}

struct Socket {
    id: u32,
    /// Its `READY` names it. A resumed session has none.
    account: Option<u64>,
    /// The arguments of its newest dispatch, which our own events repeat.
    args: Vec<u8>,
}

/// A request whose answer the engine wants to see. No `Debug`: the query is private.
#[derive(Clone)]
pub struct Asked {
    pub account: Option<u64>,
    pub method: String,
    pub route: String,
    pub query: Option<String>,
}

impl State {
    fn show(&mut self, guest: i64) -> &mut Guest {
        self.clock += 1;
        let guest = self.guests.entry(guest).or_default();
        guest.seen = self.clock;
        guest
    }
}

impl Guest {
    fn know(&mut self, account: Option<u64>) {
        if let Some(account) = account
            && !self.accounts.contains(&account)
            && self.accounts.len() < MAX_ACCOUNTS
        {
            self.accounts.push(account);
        }
    }

    /// The connection `account` is on: the newest that is not known to be another account's.
    fn socket(&self, account: Option<u64>) -> Option<&Socket> {
        let fits = |s: &&Socket| account.is_none() || s.account.is_none() || s.account == account;
        self.sockets.iter().rev().find(fits)
    }

    /// The connection a frame of `account` goes out on. Stricter than [`Guest::socket`]: a frame
    /// acts as the account whose connection it is on, so where that is not sure there is none.
    /// Only one that has brought a dispatch counts: before that Discord takes no frames.
    fn way_out(&self, account: Option<u64>) -> Option<u32> {
        let own = |s: &&Socket| account.is_some() && s.account == account;
        if let Some(socket) = self.sockets.iter().rev().find(own) {
            return Some(socket.id);
        }
        match &self.sockets[..] {
            [only] if account.is_none() || only.account.is_none() => Some(only.id),
            _ => None,
        }
    }
}

impl Guests {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// A dispatch came on connection `id`, the `READY` of account `ready` if that is given.
    /// Returns the account of the connection.
    pub fn dispatch(&self, guest: i64, id: u32, args: &[u8], ready: Option<u64>) -> Option<u64> {
        let mut state = self.lock();
        let guest = state.show(guest);
        guest.know(ready);
        let known = guest.sockets.iter().position(|s| s.id == id);
        let mut socket = known.map_or_else(
            || Socket {
                id,
                account: None,
                args: Vec::new(),
            },
            |at| guest.sockets.remove(at),
        );
        if ready.is_some() {
            // A new session of an account: its last connection is dead, even if nothing said so.
            guest.sockets.retain(|s| s.account != ready);
            socket.account = ready;
        } else if socket.account.is_none() {
            // A resumed session has no `READY`, but the client said who it is.
            let signed_in = guest.signed_in.iter().find(|(socket, _)| *socket == id);
            socket.account = signed_in.and_then(|(_, account)| *account);
        }
        socket.args.clear();
        socket.args.extend_from_slice(args);
        let account = socket.account;
        guest.sockets.push(socket);
        if guest.sockets.len() > MAX_SOCKETS {
            guest.sockets.remove(0);
        }
        account
    }

    /// The connection is over, or its number is given to a new one.
    pub fn socket_gone(&self, guest: i64, id: u32) {
        if let Some(guest) = self.lock().guests.get_mut(&guest) {
            guest.sockets.retain(|s| s.id != id);
            guest.signed_in.retain(|(socket, _)| *socket != id);
        }
    }

    /// The client signs in on connection `id` as `account`, or goes on with a session there.
    pub fn signs_in(&self, guest: i64, id: u32, account: Option<u64>) {
        let mut state = self.lock();
        let guest = state.show(guest);
        guest.know(account);
        guest.signed_in.retain(|(socket, _)| *socket != id);
        guest.signed_in.push((id, account));
        if guest.signed_in.len() > MAX_SOCKETS {
            guest.signed_in.remove(0);
        }
    }

    /// The account of connection `id` to the main gateway. `None`: it is another one, such as a
    /// call's, whose numbers mean other things.
    pub fn gateway(&self, guest: i64, id: u32) -> Option<Option<u64>> {
        let state = self.lock();
        let guest = state.guests.get(&guest)?;
        let known = guest.sockets.iter().find(|s| s.id == id);
        let known = known.map(|s| s.account);
        let signed_in = guest.signed_in.iter().find(|(socket, _)| *socket == id);
        let signed_in = signed_in.map(|(_, account)| *account);
        Some(known.or(signed_in)?.or(signed_in.flatten()))
    }

    /// `frame` waits for `guest`. Returns how many are lost by that, as [`Guests::queue`].
    pub fn queue_frame(&self, guest: i64, account: Option<u64>, frame: Val) -> usize {
        let mut state = self.lock();
        let guest = state.guests.get_mut(&guest);
        let Some(guest) = guest.filter(|g| g.way_out(account).is_some()) else {
            return 1;
        };
        guest.frames.push_back((account, frame));
        let over = guest.frames.len().saturating_sub(MAX_FRAMES);
        guest.frames.drain(..over);
        over
    }

    pub fn has_frames(&self, guest: i64) -> bool {
        let state = self.lock();
        state
            .guests
            .get(&guest)
            .is_some_and(|g| !g.frames.is_empty())
    }

    /// The oldest frame that waits for `guest`, with the connection for it now. Without one it is
    /// lost: what it says was meant for a session that is over. `None`: nothing waits.
    pub fn take_frame(&self, guest: i64) -> Option<(Option<u32>, Val)> {
        let mut state = self.lock();
        let guest = state.guests.get_mut(&guest)?;
        let (account, frame) = guest.frames.pop_front()?;
        Some((guest.way_out(account), frame))
    }

    /// `guest` sends request `id` as `account`; `asked` if its answer is wanted.
    pub fn request(&self, guest: i64, id: u32, account: Option<u64>, asked: Option<Asked>) {
        let mut state = self.lock();
        let guest = state.show(guest);
        guest.know(account);
        // The number may have been that of a cancelled request.
        guest.asked.retain(|(known, _)| *known != id);
        if let Some(asked) = asked {
            guest.asked.push_back((id, asked));
            if guest.asked.len() > MAX_ASKED {
                guest.asked.pop_front();
            }
        }
    }

    /// Request `id` is answered: what it was, once.
    pub fn answered(&self, guest: i64, id: u32) -> Option<Asked> {
        let mut state = self.lock();
        let asked = &mut state.guests.get_mut(&guest)?.asked;
        let at = asked.iter().position(|(known, _)| *known == id)?;
        asked.remove(at).map(|(_, asked)| asked)
    }

    /// The arguments for an event of our own to `account`; `None` without a connection.
    pub fn socket(&self, guest: i64, account: Option<u64>) -> Option<Vec<u8>> {
        let state = self.lock();
        let socket = state.guests.get(&guest)?.socket(account)?;
        Some(socket.args.clone())
    }

    /// `local` waits for `guest`. Returns how many payloads are lost by that: this one, when
    /// there is no connection for it, or the oldest of too many.
    pub fn queue(&self, guest: i64, account: Option<u64>, local: Val) -> usize {
        let mut state = self.lock();
        let guest = state.guests.get_mut(&guest);
        let Some(guest) = guest.filter(|g| g.socket(account).is_some()) else {
            return 1;
        };
        guest.queue.push_back((account, local));
        let over = guest.queue.len().saturating_sub(MAX_QUEUED);
        guest.queue.drain(..over);
        over
    }

    /// The guest `account` is signed in on, the one that showed itself last if several have it;
    /// an only guest whatever the account.
    pub fn of(&self, account: Option<u64>) -> Option<i64> {
        let state = self.lock();
        if state.guests.len() == 1 {
            return state.guests.keys().next().copied();
        }
        let account = account?;
        let having = state.guests.iter();
        let having = having.filter(|(_, g)| g.accounts.contains(&account));
        having.max_by_key(|(_, g)| g.seen).map(|(id, _)| *id)
    }

    /// The guests something waits for.
    pub fn waiting(&self) -> Vec<i64> {
        let state = self.lock();
        let waits = |g: &Guest| !g.queue.is_empty() || !g.frames.is_empty();
        let waiting = state.guests.iter().filter(|(_, g)| waits(g));
        waiting.map(|(id, _)| *id).collect()
    }

    /// Everything that waits for `guest`, which then waits no more.
    pub fn take_queue(&self, guest: i64) -> VecDeque<(Option<u64>, Val)> {
        let mut state = self.lock();
        let guest = state.guests.get_mut(&guest);
        guest
            .map(|g| std::mem::take(&mut g.queue))
            .unwrap_or_default()
    }

    pub fn closed(&self, guest: i64) {
        self.lock().guests.remove(&guest);
    }
}
