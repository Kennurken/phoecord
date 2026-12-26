//! 5.4.3. Leaves views of Discord's out of the drawing: a button beside the message box, a row in
//! Settings. A view is known by the id Discord gives it (`accessibilityId`), a [`Spot`].
//!
//! **How.** The view is made, changed and deleted as Rust says; only the list of children it
//! stands in goes to Java without it. So nothing Rust does to it later can miss, and it takes no
//! room. Java bears views that are on nothing: our own pages are taken off their navigator before
//! they are deleted (5.4.1).
//!
//! **What Rust believes.** It counts the view in its list. Every later change of that list names
//! places in it, so each is written anew with the places Java has ([`translate`]). For that only
//! the places of our views in Rust's list have to be known, not the list.
//!
//! **The same view may become something else** (a button that records with an empty box and sends
//! with a full one): with its new id it comes back at once, at its place.
//!
//! **A box around it** would keep its room, as the one of the voice button does (seen live). It is
//! left out of its own list too while all that is in it is hidden ([`Boxed`]).
//!
//! **When in doubt everything is shown**: a batch that cannot be read, or one with operation 12 on
//! what we follow, gets the views back in front of it, and nothing is hidden any more.

use std::collections::{HashMap, HashSet};

use memchr::memmem;

use crate::ops::{self, Edit, Op, Value};
use crate::{LOGOUT, Splice};

/// A view of Discord's that can be left out.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Spot {
    /// The whole `accessibilityId`.
    pub id: &'static str,
    /// Only where the list of settings is drawn: an id such as "Shop" may stand elsewhere too.
    pub in_settings: bool,
}

/// The numbers of two properties.
#[derive(Clone, Copy)]
struct Names {
    id: u16,
    /// Only a list that draws a part of its rows has it, and counts them.
    first: u16,
}

#[derive(Default)]
pub struct Hidden {
    names: Option<Names>,
    guests: HashMap<i64, Guest>,
    /// One whose handle is not known yet, as in [`crate::Screens`].
    early: Guest,
    /// With `true` for the box around it.
    said: HashSet<(&'static str, bool)>,
    log: Vec<String>,
}

#[derive(Default)]
struct Guest {
    /// Views that had the id of a spot when they were made, and the one they have now.
    views: HashMap<i32, Option<Spot>>,
    /// Lists with such a view: where in Rust's list it stands, in order.
    lists: HashMap<i32, Vec<Child>>,
    /// Boxes made around such a view.
    boxes: HashMap<i32, Boxed>,
    /// Lists that draw a part of their rows: nothing is left out of them.
    partly: HashSet<i32>,
    /// What Java has is not known: nothing is hidden any more.
    off: bool,
}

/// A view without an id, made in the same batch as its list with a view of ours in it. Known from
/// the start, so its whole list is known too.
#[derive(Clone)]
struct Boxed {
    /// What Rust has in it; `None` when an edit did not fit.
    kids: Option<Vec<i32>>,
    /// It has got an id: it is more than a box.
    named: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Child {
    at: usize,
    id: i32,
    /// Java's list lacks it.
    gone: bool,
}

impl Hidden {
    /// The app's table of view properties. Without it, or without the two names, nothing is
    /// hidden.
    pub fn set_names(&mut self, table: &[String]) -> Result<(), String> {
        let place = |name: &str| {
            let mut at = (table.iter().enumerate()).filter(|(_, n)| *n == name);
            match (at.next().map(|(i, _)| u16::try_from(i)), at.next()) {
                (Some(Ok(at)), None) => Ok(at),
                _ => Err(format!("not once in the table: {name}")),
            }
        };
        self.names = Some(Names {
            id: place("accessibilityId")?,
            first: place("first")?,
        });
        Ok(())
    }

    /// Lines for the log since the last call.
    pub fn take_log(&mut self) -> Vec<String> {
        std::mem::take(&mut self.log)
    }

    /// The guest is destroyed, and its number may be given to another.
    pub fn closed(&mut self, guest: i64) {
        self.guests.remove(&guest);
    }

    /// Java did not get the last batch as [`Hidden::on_ops`] gave it.
    pub fn failed(&mut self, guest: Option<i64>) {
        *self.guest(guest) = Guest {
            off: true,
            ..Guest::default()
        };
        self.log
            .push("hide: Java did not take our drawing, nothing is hidden any more".into());
    }

    fn guest(&mut self, guest: Option<i64>) -> &mut Guest {
        match guest {
            None => &mut self.early,
            Some(id) => (self.guests.entry(id)).or_insert_with(|| std::mem::take(&mut self.early)),
        }
    }

    /// A batch of operations from Rust: the batch to send instead, or `None` to send it as it
    /// came. `wanted` is what the user hides now.
    pub fn on_ops(&mut self, guest: Option<i64>, batch: &[u8], wanted: &[Spot]) -> Option<Vec<u8>> {
        let names = self.names?;
        let g = self.guest(guest);
        if g.off || (wanted.is_empty() && g.lists.is_empty() && g.boxes.is_empty()) {
            return None;
        }
        // Most batches end here, unread.
        let has = |text: &str| memmem::find(batch, text.as_bytes()).is_some();
        let new = wanted.iter().any(|spot| has(spot.id));
        let known = (g.views.keys().chain(g.lists.keys()).chain(g.boxes.keys()))
            .any(|id| memmem::find(batch, &id.to_le_bytes()).is_some());
        if !new && !known && !g.differs(wanted) {
            return None;
        }
        // What makes Java's lists the ones Rust believes in.
        let back = g.flipped(&[]);
        let Some(ops) = ops::decode(batch) else {
            if back.is_empty() {
                // Java has all there is, but where our views stand now is not known.
                g.views.clear();
                g.lists.clear();
                g.boxes.clear();
                return None;
            }
            return self.give_up(guest, batch, &back, "a batch cannot be read");
        };
        let mut splice = Splice {
            batch,
            done: 0,
            out: Vec::new(),
        };
        // What the user has switched since the last batch.
        let switched = g.flips(wanted);
        if !switched.is_empty() {
            splice.put(1, 1, &switched);
        }
        let settings = has(LOGOUT);
        let spot = |name: &str| {
            let mut spots = wanted.iter().copied();
            spots.find(|spot| spot.id == name && (settings || !spot.in_settings))
        };
        let boxes = boxes(&ops, names, |id, new| match new {
            Some(name) => spot(name).is_some_and(|spot| !spot.in_settings),
            None => matches!(g.views.get(&id), Some(Some(spot)) if !spot.in_settings),
        });
        for (range, op) in &ops {
            match op {
                Op::Create { id, props, .. } => {
                    g.boxes.remove(id);
                    if boxes.contains(id) {
                        g.boxes.insert(*id, Boxed::new());
                    }
                    let name = ops::find(props, names.id).and_then(Value::str);
                    match name.and_then(spot) {
                        Some(spot) => g.views.insert(*id, Some(spot)),
                        None => g.views.remove(id),
                    };
                    if ops::find(props, names.first).is_some() {
                        g.partly.insert(*id);
                    }
                }
                Op::Update { id, props } => {
                    let Some(name) = ops::find(props, names.id).map(Value::str) else {
                        continue;
                    };
                    let view = g.views.get_mut(id).map(|now| *now = name.and_then(spot));
                    let around = (g.boxes.get_mut(id)).map(|it| it.named = name.is_some());
                    if view.or(around).is_some() {
                        let ops = g.flips(wanted);
                        if !ops.is_empty() {
                            splice.put(range.end, range.end, &ops);
                        }
                    }
                }
                Op::Children { id, ids } => {
                    let mut kids = Vec::new();
                    for (at, kid) in ids.iter().enumerate() {
                        kids.extend(g.child(*id, *kid, at, wanted));
                    }
                    if kids.iter().any(|kid| kid.gone) {
                        let left = |kid: &&i32| !kids.iter().any(|k| k.gone && k.id == **kid);
                        let ids = ids.iter().filter(left).copied().collect();
                        splice.put(range.start, range.end, &[Op::Children { id: *id, ids }]);
                    }
                    g.stands(*id, kids);
                    let back = g.boxed(*id, wanted, |_| Some(ids.clone()));
                    if !back.is_empty() {
                        splice.put(range.end, range.end, &back);
                    }
                }
                Op::ChildEdits { id, edits } => {
                    let old = g.lists.get(id).map_or(&[][..], Vec::as_slice);
                    let child = |kid, at| g.child(*id, kid, at, wanted);
                    let (kids, new) = translate(old, edits, child);
                    if new != *edits {
                        let op = Op::ChildEdits {
                            id: *id,
                            edits: new,
                        };
                        splice.put(range.start, range.end, &[op]);
                    }
                    g.stands(*id, kids);
                    let back = g.boxed(*id, wanted, |old| ops::edited(old, edits));
                    if !back.is_empty() {
                        splice.put(range.end, range.end, &back);
                    }
                }
                // A deleted view may still be counted in a list until Rust changes that too.
                Op::Delete { ids } => {
                    for id in ids {
                        g.views.remove(id);
                        g.lists.remove(id);
                        g.boxes.remove(id);
                        g.partly.remove(id);
                    }
                }
                // What Java does with it is not known. The whole batch then goes as Rust meant it:
                // it may be about the operations before it.
                Op::Named { id, ids } if g.follows(*id, ids, wanted) => {
                    let why = "operation 12 on a list with a view we hide";
                    return self.give_up(guest, batch, &back, why);
                }
                // What is in it is not known any more. It stands in its list now, and stays.
                Op::Named { id, .. } => {
                    g.boxes.remove(id);
                }
                Op::Other => {}
            }
        }
        let gone = (g.lists.values().flatten()).filter(|kid| kid.gone);
        let spots = gone.filter_map(|kid| match g.boxes.get(&kid.id) {
            Some(around) => {
                let first = around.kids.as_ref()?.first()?;
                Some((g.views.get(first).copied()??.id, true))
            }
            None => Some((g.views.get(&kid.id).copied()??.id, false)),
        });
        for (id, around) in spots.collect::<Vec<_>>() {
            if self.said.insert((id, around)) {
                let what = if around { "the box around " } else { "" };
                self.log.push(format!("hide: {what}{id} is left out"));
            }
        }
        splice.finish()
    }

    /// `batch` behind `back`, which puts all views back, and nothing is hidden any more.
    fn give_up(
        &mut self,
        guest: Option<i64>,
        batch: &[u8],
        back: &[Op<'_>],
        why: &str,
    ) -> Option<Vec<u8>> {
        *self.guest(guest) = Guest {
            off: true,
            ..Guest::default()
        };
        self.log
            .push(format!("hide: {why}, nothing is hidden any more"));
        let mut splice = Splice {
            batch,
            done: 0,
            out: Vec::new(),
        };
        if !back.is_empty() {
            // Behind the version byte.
            splice.put(1, 1, back);
        }
        splice.finish()
    }
}

impl Boxed {
    fn new() -> Boxed {
        Boxed {
            kids: Some(Vec::new()),
            named: false,
        }
    }
}

/// The views to be followed as a [`Boxed`]: made in this batch without an id, not to scroll, and
/// given one of ours in it. `ours` gets a view and, if it is made here too, the id it has then.
fn boxes(
    ops: &[(std::ops::Range<usize>, Op<'_>)],
    names: Names,
    ours: impl Fn(i32, Option<&str>) -> bool,
) -> HashSet<i32> {
    let mut made = HashMap::new();
    for (_, op) in ops {
        if let Op::Create { id, props, .. } = op {
            let name = ops::find(props, names.id).and_then(Value::str);
            let plain = name.is_none() && ops::find(props, names.first).is_none();
            made.insert(*id, (name.unwrap_or_default(), plain));
        }
    }
    let ours = |id: &i32| ours(*id, made.get(id).map(|(name, _)| *name));
    let around = |list: &i32| made.get(list).is_some_and(|(_, plain)| *plain);
    let lists = ops.iter().filter_map(|(_, op)| match op {
        Op::Children { id, ids } if around(id) => ids.iter().any(ours).then_some(*id),
        Op::ChildEdits { id, edits } if around(id) => {
            let mut new = edits.iter().flat_map(|edit| &edit.ins);
            new.any(ours).then_some(*id)
        }
        _ => None,
    });
    lists.collect()
}

impl Guest {
    /// Whether `list` has one of our views in it, or one of `ids` is a view to be left out.
    fn follows(&self, list: i32, ids: &[i32], wanted: &[Spot]) -> bool {
        let hidden = |id: &i32| {
            let spot = self.views.get(id).copied().flatten();
            let gone = |kid: &Child| kid.gone && kid.id == *id;
            spot.is_some_and(|spot| wanted.contains(&spot))
                || self.empty(*id, wanted)
                || self.lists.values().flatten().any(gone)
        };
        self.lists.contains_key(&list) || ids.iter().any(hidden)
    }

    /// The operations of [`Guest::flips`], with nothing changed here.
    fn flipped(&self, wanted: &[Spot]) -> Vec<Op<'static>> {
        let mut copy = Guest {
            views: self.views.clone(),
            lists: self.lists.clone(),
            boxes: self.boxes.clone(),
            partly: self.partly.clone(),
            off: self.off,
        };
        copy.flips(wanted)
    }

    /// Whether the view is to be hidden in `list`; `None` for one that is not there any more.
    fn hides(&self, list: i32, view: i32, wanted: &[Spot]) -> Option<bool> {
        let asked = if self.boxes.contains_key(&view) {
            self.empty(view, wanted)
        } else {
            let spot = self.views.get(&view)?;
            spot.is_some_and(|spot| wanted.contains(&spot))
        };
        Some(asked && !self.partly.contains(&list))
    }

    /// Whether `view` is a box with something in it, all of which is hidden. One with nothing in
    /// it stays: what comes into it is not known.
    fn empty(&self, view: i32, wanted: &[Spot]) -> bool {
        let Some(Boxed { kids, named: false }) = self.boxes.get(&view) else {
            return false;
        };
        let hidden = |id: &i32| {
            let spot = self.views.get(id).copied().flatten();
            spot.is_some_and(|spot| !spot.in_settings && wanted.contains(&spot))
        };
        (kids.as_ref()).is_some_and(|kids| !kids.is_empty() && kids.iter().all(hidden))
    }

    /// Rust has changed the list `view`. If that is a box, it goes or comes back.
    fn boxed(
        &mut self,
        view: i32,
        wanted: &[Spot],
        change: impl FnOnce(&[i32]) -> Option<Vec<i32>>,
    ) -> Vec<Op<'static>> {
        let Some(around) = self.boxes.get_mut(&view) else {
            return Vec::new();
        };
        around.kids = around.kids.take().and_then(|old| change(&old));
        self.flips(wanted)
    }

    /// The view as a child that comes into `list`, if it is one of ours.
    fn child(&self, list: i32, view: i32, at: usize, wanted: &[Spot]) -> Option<Child> {
        let gone = self.hides(list, view, wanted)?;
        Some(Child { at, id: view, gone })
    }

    fn stands(&mut self, list: i32, kids: Vec<Child>) {
        if kids.is_empty() {
            self.lists.remove(&list);
        } else {
            self.lists.insert(list, kids);
        }
    }

    /// Whether [`Guest::flips`] has something to do.
    fn differs(&self, wanted: &[Spot]) -> bool {
        self.lists.iter().any(|(list, kids)| {
            let other = |kid: &Child| self.hides(*list, kid.id, wanted) == Some(!kid.gone);
            kids.iter().any(other)
        })
    }

    /// Takes the views out of Java's lists, or puts them back, as `wanted` says.
    fn flips(&mut self, wanted: &[Spot]) -> Vec<Op<'static>> {
        let mut ops = Vec::new();
        let mut lists = std::mem::take(&mut self.lists);
        for (list, kids) in &mut lists {
            let mut before = 0;
            for kid in kids {
                let gone = self.hides(*list, kid.id, wanted).unwrap_or(kid.gone);
                if gone != kid.gone {
                    kid.gone = gone;
                    let edit = Edit {
                        keep: kid.at - before,
                        del: usize::from(gone),
                        ins: if gone { Vec::new() } else { vec![kid.id] },
                    };
                    ops.push(Op::ChildEdits {
                        id: *list,
                        edits: vec![edit],
                    });
                }
                before += usize::from(kid.gone);
            }
        }
        self.lists = lists;
        ops
    }
}

/// Edits of Rust's list as edits of Java's, which lacks those of `old` that are gone, and where
/// our views stand in Rust's list afterwards. `child` says what a view that comes in is to us.
fn translate(
    old: &[Child],
    edits: &[Edit],
    child: impl Fn(i32, usize) -> Option<Child>,
) -> (Vec<Child>, Vec<Edit>) {
    let mut old = old.iter().copied().peekable();
    let mut kids = Vec::new();
    let mut new = Vec::with_capacity(edits.len());
    // How far we are in Rust's list as it was and as it becomes.
    let (mut from, mut to) = (0usize, 0usize);
    for edit in edits {
        let mut out = edit.clone();
        while let Some(kid) = old.next_if(|kid| kid.at < from + edit.keep) {
            out.keep -= usize::from(kid.gone);
            let at = kid.at - from + to;
            kids.push(Child { at, ..kid });
        }
        from += edit.keep;
        to += edit.keep;
        while let Some(kid) = old.next_if(|kid| kid.at < from + edit.del) {
            out.del -= usize::from(kid.gone);
        }
        from += edit.del;
        out.ins.clear();
        for id in &edit.ins {
            let kid = child(*id, to);
            if !kid.is_some_and(|kid| kid.gone) {
                out.ins.push(*id);
            }
            kids.extend(kid);
            to += 1;
        }
        new.push(out);
    }
    // What the edits do not reach stays.
    kids.extend(old.map(|kid| Child {
        at: kid.at - from + to,
        ..kid
    }));
    (kids, new)
}

#[cfg(test)]
#[path = "hide_tests.rs"]
mod tests;
