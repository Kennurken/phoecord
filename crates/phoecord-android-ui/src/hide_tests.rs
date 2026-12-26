//! Rust and Java here are two models of lists of children: what Java has must always be what Rust
//! believes, without what is hidden.

use super::*;
use crate::ops::{decode, edited, encode};

const GIFT: Spot = Spot {
    id: "composer.gift",
    in_settings: false,
};
const VOICE: Spot = Spot {
    id: "Record Voice Message",
    in_settings: false,
};
const SHOP: Spot = Spot {
    id: "Shop",
    in_settings: true,
};
const ID: u16 = 1;
const FIRST: u16 = 2;
const GUEST: Option<i64> = Some(7);
/// The list of children in most tests.
const BAR: i32 = 100;

fn hidden() -> Hidden {
    let mut hidden = Hidden::default();
    let table = ["text", "accessibilityId", "first"].map(String::from);
    hidden.set_names(&table).unwrap();
    hidden
}

fn view(id: i32, name: &'static str) -> Op<'static> {
    let props = vec![(0, Value::Str("a".into())), (ID, Value::Str(name.into()))];
    let kind = "view";
    Op::Create { id, kind, props }
}

fn named(id: i32, name: &'static str) -> Op<'static> {
    let props = vec![(ID, Value::Str(name.into()))];
    Op::Update { id, props }
}

fn children(id: i32, ids: &[i32]) -> Op<'static> {
    let ids = ids.to_vec();
    Op::Children { id, ids }
}

fn edit(keep: usize, del: usize, ins: &[i32]) -> Edit {
    let ins = ins.to_vec();
    Edit { keep, del, ins }
}

fn edits(id: i32, edits: &[Edit]) -> Op<'static> {
    let edits = edits.to_vec();
    Op::ChildEdits { id, edits }
}

/// Lists of children, with the checks Java would make.
#[derive(Default)]
struct Views {
    lists: HashMap<i32, Vec<i32>>,
    made: HashSet<i32>,
}

impl Views {
    fn draw(&mut self, batch: &[u8]) {
        for (_, op) in decode(batch).expect("a batch that can be read") {
            match op {
                Op::Create { id, .. } => {
                    self.made.insert(id);
                }
                Op::Update { id, .. } => assert!(self.made.contains(&id), "no view {id}"),
                Op::Children { id, ids } => {
                    assert!(ids.iter().all(|id| self.made.contains(id)));
                    self.lists.insert(id, ids);
                }
                Op::ChildEdits { id, edits } => {
                    let list = self.lists.entry(id).or_default();
                    *list = edited(list, &edits).expect("edits that fit the list");
                    assert!(list.iter().all(|id| self.made.contains(id)));
                }
                Op::Delete { ids } => {
                    for id in ids {
                        assert!(self.made.remove(&id), "no view {id}");
                        self.lists.remove(&id);
                    }
                }
                Op::Named { .. } | Op::Other => {}
            }
        }
    }
}

struct Pair {
    hidden: Hidden,
    rust: Views,
    java: Views,
}

impl Pair {
    fn new() -> Pair {
        Pair {
            hidden: hidden(),
            rust: Views::default(),
            java: Views::default(),
        }
    }

    /// Sends a batch; `true` when it was changed on the way.
    fn send(&mut self, wanted: &[Spot], ops: &[Op<'_>]) -> bool {
        let batch = encode(ops);
        self.rust.draw(&batch);
        let changed = self.hidden.on_ops(GUEST, &batch, wanted);
        self.java.draw(changed.as_ref().unwrap_or(&batch));
        changed.is_some()
    }

    fn bar(&self) -> &[i32] {
        &self.java.lists[&BAR]
    }
}

/// Plus 1, gift 2, text 3, voice 4.
fn composer() -> Vec<Op<'static>> {
    vec![
        view(1, "composer.attachments"),
        view(2, "composer.gift"),
        view(3, "composer"),
        view(4, "Record Voice Message"),
        view(BAR, "composer-controls-frame"),
        children(BAR, &[1, 2, 3, 4]),
    ]
}

#[test]
fn a_hidden_button_is_made_and_changed_but_on_no_list() {
    let mut p = Pair::new();
    assert!(p.send(&[GIFT], &composer()));
    assert_eq!(p.bar(), [1, 3, 4]);
    assert!(p.java.made.contains(&2));
    // The rest of the batch is as it was.
    let batch = encode(&composer());
    let new = hidden().on_ops(GUEST, &batch, &[GIFT]).unwrap();
    let end = batch.len() - encode(&[children(BAR, &[1, 2, 3, 4])]).len() + 1;
    assert_eq!(new[..end], batch[..end]);
    assert_eq!(p.hidden.take_log(), ["hide: composer.gift is left out"]);

    // Changes of it are Java's to draw on nothing.
    let text = Op::Update {
        id: 2,
        props: vec![(0, Value::Str("b".into()))],
    };
    assert!(!p.send(&[GIFT], &[text]));
    // Typing: Rust takes the buttons away and puts them back, by their places.
    assert!(p.send(&[GIFT], &[edits(BAR, &[edit(0, 2, &[])])]));
    assert_eq!(p.bar(), [3, 4]);
    assert!(p.send(&[GIFT], &[edits(BAR, &[edit(0, 0, &[1, 2])])]));
    assert_eq!(p.bar(), [1, 3, 4]);
    // Behind it a place in Rust's list is another one in Java's.
    assert!(p.send(&[GIFT], &[view(5, "send"), edits(BAR, &[edit(3, 1, &[5])])]));
    assert_eq!(p.bar(), [1, 3, 5]);
    assert_eq!(p.rust.lists[&BAR], [1, 2, 3, 5]);
    // It goes with the rest.
    let all = Op::Delete {
        ids: vec![BAR, 1, 2, 3, 4, 5],
    };
    p.send(&[GIFT], &[all]);
    assert!(p.java.made.is_empty());
    let g = &p.hidden.guests[&7];
    assert!(g.views.is_empty() && g.lists.is_empty());
    assert!(p.hidden.take_log().is_empty(), "said once");
}

#[test]
fn a_button_that_becomes_send_is_there_at_once() {
    let mut p = Pair::new();
    p.send(&[GIFT, VOICE], &composer());
    assert_eq!(p.bar(), [1, 3]);
    assert!(p.send(&[GIFT, VOICE], &[named(4, "send")]));
    assert_eq!(p.bar(), [1, 3, 4]);
    assert!(p.send(&[GIFT, VOICE], &[named(4, "Record Voice Message")]));
    assert_eq!(p.bar(), [1, 3]);
    // Without any id it is not what the user hides.
    let nothing = Op::Update {
        id: 4,
        props: vec![(ID, Value::Null)],
    };
    assert!(p.send(&[GIFT, VOICE], &[nothing]));
    assert_eq!(p.bar(), [1, 3, 4]);
}

#[test]
fn a_switch_works_at_the_next_batch() {
    let mut p = Pair::new();
    let other = [view(50, "other")];
    p.send(&[GIFT, VOICE], &composer());
    assert!(p.send(&[VOICE], &other));
    assert_eq!(p.bar(), [1, 2, 3]);
    assert!(p.send(&[], &[view(51, "other")]));
    assert_eq!(p.bar(), [1, 2, 3, 4]);
    // Still known, so it can go again.
    assert!(p.send(&[GIFT, VOICE], &[view(52, "other")]));
    assert_eq!(p.bar(), [1, 3]);
    assert!(!p.send(&[GIFT, VOICE], &[view(53, "other")]));
    // One that was drawn before anything was hidden stays until it is drawn anew.
    let mut p = Pair::new();
    assert!(!p.send(&[], &composer()));
    assert!(p.hidden.guests[&7].views.is_empty());
    assert!(!p.send(&[GIFT], &other));
    assert_eq!(p.bar(), [1, 2, 3, 4]);
}

#[test]
fn a_row_goes_only_from_the_list_of_settings() {
    let rows = |last| vec![view(1, "Shop"), view(2, last), children(BAR, &[1, 2])];
    let mut p = Pair::new();
    assert!(!p.send(&[SHOP], &rows("other")));
    assert_eq!(p.bar(), [1, 2]);
    let mut p = Pair::new();
    assert!(p.send(&[SHOP], &rows(LOGOUT)));
    assert_eq!(p.bar(), [2]);
}

#[test]
fn only_the_whole_id_counts_and_only_in_its_property() {
    let text = Op::Create {
        id: 2,
        kind: "text",
        props: vec![(0, Value::Str("composer.gift".into()))],
    };
    let mut p = Pair::new();
    let ops = [view(1, "composer.gift.icon"), text, children(BAR, &[1, 2])];
    assert!(!p.send(&[GIFT], &ops));
}

#[test]
fn a_list_that_draws_a_part_of_its_rows_is_left_alone() {
    let list = Op::Create {
        id: BAR,
        kind: "scroll",
        props: vec![(FIRST, Value::I32(0))],
    };
    let mut p = Pair::new();
    let ops = [view(1, "composer.gift"), list, children(BAR, &[1])];
    assert!(!p.send(&[GIFT], &ops));
    assert!(!p.send(&[GIFT], &[view(2, "a"), edits(BAR, &[edit(1, 0, &[2])])]));
    assert_eq!(p.bar(), [1, 2]);
}

#[test]
fn before_a_batch_that_cannot_be_read_all_comes_back() {
    let mut p = Pair::new();
    p.send(&[GIFT, VOICE], &composer());
    p.hidden.take_log();
    // One that has nothing to do with it goes by.
    assert_eq!(p.hidden.on_ops(GUEST, &[1, 99], &[GIFT, VOICE]), None);
    let mut unread = encode(&[edits(BAR, &[edit(4, 0, &[])])]);
    unread.push(99);
    let new = p.hidden.on_ops(GUEST, &unread, &[GIFT, VOICE]).unwrap();
    let tail = &unread[1..];
    assert!(new.ends_with(tail));
    p.java.draw(&new[..new.len() - tail.len()]);
    assert_eq!(p.bar(), [1, 2, 3, 4]);
    assert_eq!(p.hidden.take_log().len(), 1);
    // And stays.
    assert!(!p.send(&[GIFT, VOICE], &composer()));
}

/// Nothing was hidden, so nothing had to come back; but the places may be others now.
#[test]
fn after_a_batch_that_cannot_be_read_no_old_place_counts() {
    let mut p = Pair::new();
    p.send(&[GIFT], &composer());
    p.send(&[], &[view(50, "other")]);
    assert_eq!(p.bar(), [1, 2, 3, 4]);
    let change = [edits(BAR, &[edit(0, 1, &[])])];
    let mut unread = encode(&change);
    unread.push(99);
    assert_eq!(p.hidden.on_ops(GUEST, &unread, &[]), None);
    p.rust.draw(&encode(&change));
    p.java.draw(&encode(&change));
    // Before, this took the text field away.
    p.send(&[GIFT], &[view(51, "other")]);
    assert_eq!(p.bar(), [2, 3, 4]);
}

/// Nobody knows what Java does with operation 12.
#[test]
fn operation_12_on_what_is_hidden_brings_all_back() {
    let named = |id, ids: &[i32]| Op::Named {
        id,
        ids: ids.to_vec(),
    };
    let fresh = [view(9, "composer.gift"), edits(BAR, &[edit(0, 0, &[9])])];
    let on = [
        // On the list, whatever it names.
        vec![named(BAR, &[3])],
        // On another one, about a hidden view.
        vec![named(200, &[3, 2])],
        // About one this batch brings, behind a change of the same list.
        [&fresh[..], &[named(200, &[9])]].concat(),
        // Behind a switch of the user's.
        vec![edits(BAR, &[edit(4, 0, &[])]), named(BAR, &[])],
    ];
    for (at, ops) in on.iter().enumerate() {
        let mut p = Pair::new();
        p.send(&[GIFT, VOICE], &composer());
        p.hidden.take_log();
        let batch = encode(ops);
        let wanted = if at == 3 {
            vec![GIFT]
        } else {
            vec![GIFT, VOICE]
        };
        let new = p.hidden.on_ops(GUEST, &batch, &wanted).unwrap();
        // Rust's own batch, whole, behind the views.
        assert!(new.ends_with(&batch[1..]), "{at}");
        let front = &new[..new.len() - batch.len() + 1];
        p.java.draw(front);
        assert_eq!(p.bar(), [1, 2, 3, 4], "{at}");
        let log = p.hidden.take_log();
        assert_eq!(log.len(), 1, "{log:?}");
        assert!(log[0].contains("operation 12"), "{log:?}");
        // Nothing more in this guest, and another one has its own.
        p.java.draw(&batch);
        p.rust.draw(&batch);
        assert!(!p.send(&[GIFT, VOICE], &composer()));
        let other = p.hidden.on_ops(Some(8), &encode(&composer()), &[GIFT]);
        assert!(other.is_some());
    }

    // The first batch already: there is nothing to put back.
    let mut p = Pair::new();
    let ops = [composer(), vec![named(BAR, &[1, 2, 3, 4])]].concat();
    assert!(!p.send(&[GIFT], &ops));
    assert_eq!(p.bar(), [1, 2, 3, 4]);
    assert_eq!(p.hidden.take_log().len(), 1);
}

#[test]
fn another_operation_12_goes_by() {
    let named = |id, ids: &[i32]| Op::Named {
        id,
        ids: ids.to_vec(),
    };
    let mut p = Pair::new();
    p.send(&[GIFT], &composer());
    p.hidden.take_log();
    // The chat's list, and views of the bar that are not hidden.
    assert!(!p.send(&[GIFT], &[named(200, &[201, 202])]));
    assert!(!p.send(&[GIFT], &[named(200, &[1, 3])]));
    // In one batch with a change of the bar it stays as it is.
    let one = named(200, &[201]);
    let ops = [edits(BAR, &[edit(3, 1, &[])]), one.clone()];
    let new = p.hidden.on_ops(GUEST, &encode(&ops), &[GIFT]).unwrap();
    assert!(new.ends_with(&encode(&[one])[1..]));
    p.java.draw(&new);
    assert_eq!(p.bar(), [1, 3]);
    assert!(p.hidden.take_log().is_empty());
}

#[test]
fn guests_are_apart_and_the_first_batches_belong_to_the_first() {
    let mut h = hidden();
    let batch = encode(&composer());
    assert!(h.on_ops(None, &batch, &[GIFT]).is_some());
    let change = encode(&[edits(BAR, &[edit(2, 1, &[])])]);
    assert!(h.on_ops(GUEST, &change, &[GIFT]).is_some());
    assert!(h.on_ops(Some(8), &change, &[GIFT]).is_none());
    h.closed(7);
    assert!(h.on_ops(GUEST, &change, &[GIFT]).is_none());
    h.failed(GUEST);
    assert!(h.on_ops(GUEST, &batch, &[GIFT]).is_none());
    assert!(h.on_ops(Some(8), &batch, &[GIFT]).is_some());
}

#[test]
fn without_the_names_nothing_is_hidden() {
    let mut h = Hidden::default();
    assert!(h.set_names(&["first".into()]).is_err());
    assert_eq!(h.on_ops(GUEST, &encode(&composer()), &[GIFT]), None);
}

/// The row the live app has: a box with the plus, one with the field, one with gift and emoji, one
/// with the voice button, which `send` comes into.
const ROW: i32 = 200;

fn plain(id: i32) -> Op<'static> {
    Op::Create {
        id,
        kind: "view",
        props: Vec::new(),
    }
}

fn boxed() -> Vec<Op<'static>> {
    let mut ops = composer();
    ops.truncate(4);
    ops.push(view(5, "composer.expressions"));
    for (id, kids) in [(11, &[1][..]), (12, &[3]), (13, &[2, 5]), (14, &[4])] {
        ops.extend([plain(id), children(id, kids)]);
    }
    ops.extend([plain(ROW), children(ROW, &[11, 12, 13, 14])]);
    ops
}

#[test]
fn a_box_goes_with_all_that_is_in_it_and_comes_back_for_send() {
    let both = [GIFT, VOICE];
    let mut p = Pair::new();
    p.send(&both, &boxed());
    // That of the gift has the emoji in it too.
    assert_eq!(p.java.lists[&ROW], [11, 12, 13]);
    assert_eq!(p.java.lists[&13], [5]);
    let log = p.hidden.take_log();
    assert_eq!(log.len(), 3, "{log:?}");
    assert!(log.contains(&"hide: the box around Record Voice Message is left out".into()));
    // Another view comes into it.
    p.send(&both, &[view(6, "send"), edits(14, &[edit(0, 1, &[6])])]);
    assert_eq!(p.java.lists[&ROW], [11, 12, 13, 14]);
    assert_eq!(p.java.lists[&14], [6]);
    // Away again, in two batches: with nothing in it the box stays.
    p.send(&both, &[edits(14, &[edit(0, 1, &[])])]);
    assert_eq!(p.java.lists[&ROW], [11, 12, 13, 14]);
    p.send(&both, &[edits(14, &[edit(0, 0, &[4])])]);
    assert_eq!(p.java.lists[&ROW], [11, 12, 13]);
    // Both in it for a while, as while one fades out.
    p.send(&both, &[edits(14, &[edit(1, 0, &[6])])]);
    assert_eq!(p.java.lists[&ROW], [11, 12, 13, 14]);
    p.send(&both, &[children(14, &[4])]);
    assert_eq!(p.java.lists[&ROW], [11, 12, 13]);
    // The same view under another id.
    p.send(&both, &[named(4, "send")]);
    assert_eq!(p.java.lists[&ROW], [11, 12, 13, 14]);
    assert_eq!(p.java.lists[&14], [4]);
    p.send(&both, &[named(4, "Record Voice Message")]);
    assert_eq!(p.java.lists[&ROW], [11, 12, 13]);
    // Rust's places behind a hidden box.
    p.send(&both, &[plain(15), edits(ROW, &[edit(4, 0, &[15])])]);
    assert_eq!(p.java.lists[&ROW], [11, 12, 13, 15]);
    // The user's switch, and all of it deleted.
    p.send(&[GIFT], &[plain(16)]);
    assert_eq!(p.java.lists[&ROW], [11, 12, 13, 14, 15]);
    p.send(&both, &[plain(17)]);
    assert_eq!(p.java.lists[&ROW], [11, 12, 13, 15]);
    let ids = p.rust.made.iter().copied().collect();
    p.send(&both, &[Op::Delete { ids }]);
    let g = &p.hidden.guests[&7];
    assert!(g.views.is_empty() && g.lists.is_empty() && g.boxes.is_empty());
}

#[test]
fn a_box_goes_whichever_list_comes_first() {
    let mut p = Pair::new();
    let makes = [view(4, "Record Voice Message"), plain(14), plain(ROW)];
    let lists = [children(ROW, &[14]), edits(14, &[edit(0, 0, &[4])])];
    p.send(&[VOICE], &[&makes[..], &lists].concat());
    assert!(p.java.lists[&ROW].is_empty());
    assert_eq!(p.rust.lists[&ROW], [14]);
}

#[test]
fn only_a_plain_box_known_from_the_start_goes() {
    let list = Op::Create {
        id: 14,
        kind: "scroll",
        props: vec![(FIRST, Value::I32(0))],
    };
    let voice = view(4, "Record Voice Message");
    let around = [children(14, &[4]), plain(ROW), children(ROW, &[14])];
    for own in [view(14, "composer-voice"), list] {
        let mut p = Pair::new();
        let ops = [&[voice.clone(), own][..], &around].concat();
        p.send(&[VOICE], &ops);
        assert_eq!(p.java.lists[&ROW], [14]);
    }
    // An id it gets later.
    let mut p = Pair::new();
    p.send(&[VOICE], &boxed());
    p.send(&[VOICE], &[named(14, "composer-voice")]);
    assert_eq!(p.java.lists[&ROW], [11, 12, 13, 14]);
    // One made before there was something to hide in it.
    let mut p = Pair::new();
    p.send(&[VOICE], &[plain(14), plain(ROW), children(ROW, &[14])]);
    p.send(&[VOICE], &[voice, children(14, &[4])]);
    assert_eq!(p.java.lists[&ROW], [14]);
    assert!(p.java.lists[&14].is_empty());
    // A row of Settings: what a group of them looks like without any is not known.
    let mut p = Pair::new();
    let ops = [view(4, "Shop"), plain(14), view(5, LOGOUT)];
    p.send(&[SHOP], &[&ops[..], &around].concat());
    assert_eq!(p.java.lists[&ROW], [14]);
}

#[test]
fn a_hidden_box_comes_back_before_what_is_not_understood() {
    let twelve = |id, ids: &[i32]| Op::Named {
        id,
        ids: ids.to_vec(),
    };
    let mut unread = encode(&[edits(ROW, &[edit(4, 0, &[])])]);
    unread.push(99);
    let on = [
        unread,
        encode(&[twelve(ROW, &[])]),
        encode(&[twelve(14, &[])]),
        encode(&[twelve(300, &[14])]),
    ];
    for batch in on {
        let mut p = Pair::new();
        p.send(&[VOICE], &boxed());
        let new = p.hidden.on_ops(GUEST, &batch, &[VOICE]).unwrap();
        assert!(new.ends_with(&batch[1..]));
        p.java.draw(&new[..new.len() - batch.len() + 1]);
        assert_eq!(p.java.lists[&ROW], [11, 12, 13, 14]);
        assert_eq!(p.java.lists[&14], [4]);
    }
    // On a box that stands there it only ends what is known of the box.
    let mut p = Pair::new();
    p.send(&[VOICE], &boxed());
    p.send(&[VOICE], &[view(6, "send"), children(14, &[6])]);
    assert!(!p.send(&[VOICE], &[twelve(14, &[6])]));
    p.send(&[VOICE], &[children(14, &[4])]);
    assert_eq!(p.java.lists[&ROW], [11, 12, 13, 14]);
}

/// Random boxes in a row, with random things in them: a box that has anything in it the user does
/// not hide is there, and one with only hidden things is not.
#[test]
fn whatever_comes_into_a_box_is_seen() {
    let names = ["composer.gift", "Record Voice Message", "send", "other"];
    let mut hid = 0;
    for seed in 1..=300 {
        let mut dice = Dice(seed * 0x9e37_79b9);
        let mut p = Pair::new();
        let wanted = [GIFT, VOICE];
        let mut now: HashMap<i32, &str> = HashMap::new();
        // A view made under another id is not followed: it stays, whatever it is called later.
        let mut ours = HashSet::new();
        // Boxes that had something of ours in them from the start.
        let mut known = HashSet::new();
        let mut next = 1000;
        p.send(&wanted, &[plain(ROW), children(ROW, &[])]);
        for _ in 0..40 {
            let mut ops = Vec::new();
            let row = p.rust.lists[&ROW].clone();
            let mut fresh = |ops: &mut Vec<Op<'static>>, dice: &mut Dice| {
                next += 1;
                let name = names[dice.below(4)];
                ops.push(view(next, name));
                now.insert(next, name);
                if names[..2].contains(&name) {
                    ours.insert(next);
                }
                next
            };
            let count = dice.below(3);
            let kids: Vec<i32> = (0..count).map(|_| fresh(&mut ops, &mut dice)).collect();
            if row.is_empty() || dice.below(3) == 0 {
                let id = 10_000 + kids.first().copied().unwrap_or(next + 5000);
                if p.rust.made.contains(&id) {
                    continue;
                }
                if kids.iter().any(|id| names[..2].contains(&now[id])) {
                    known.insert(id);
                }
                ops.push(plain(id));
                let at = dice.below(row.len() + 1);
                let mut lists = vec![children(id, &kids), edits(ROW, &[edit(at, 0, &[id])])];
                if dice.below(2) == 0 {
                    lists.reverse();
                }
                ops.extend(lists);
            } else {
                let at = dice.below(row.len());
                let list = &p.rust.lists[&row[at]];
                match dice.below(4) {
                    0 => ops.push(edits(ROW, &[edit(at, 1, &[])])),
                    1 => ops.push(children(row[at], &kids)),
                    2 if !list.is_empty() => {
                        let id = list[dice.below(list.len())];
                        let name = names[dice.below(4)];
                        ops.push(named(id, name));
                        now.insert(id, name);
                    }
                    _ => {
                        let keep = dice.below(list.len() + 1);
                        let del = dice.below(list.len() - keep + 1);
                        ops.push(edits(row[at], &[edit(keep, del, &kids)]));
                    }
                }
            }
            p.send(&wanted, &ops);
            let hidden = |id: &i32| ours.contains(id) && names[..2].contains(&now[id]);
            let mut expected = p.rust.lists[&ROW].clone();
            expected.retain(|id| {
                let kids = &p.rust.lists[id];
                let all = !kids.is_empty() && kids.iter().all(hidden);
                hid += usize::from(all && known.contains(id));
                !(all && known.contains(id))
            });
            assert_eq!(p.java.lists[&ROW], expected, "seed {seed}");
            for id in &expected {
                let mut kids = p.rust.lists[id].clone();
                kids.retain(|id| !hidden(id));
                assert_eq!(p.java.lists[id], kids, "seed {seed}");
            }
        }
    }
    assert!(hid > 1000, "{hid}");
}

/// A generator of numbers that are the same at each run.
struct Dice(u64);

impl Dice {
    fn below(&mut self, n: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 % n as u64) as usize
    }
}

/// Random edits, names and switches: Java's lists are always Rust's without what is hidden.
#[test]
fn whatever_rust_does_java_has_the_rest() {
    let names = ["composer.gift", "Record Voice Message", "send", "other"];
    for seed in 1..=300 {
        let mut dice = Dice(seed * 0x9e37_79b9);
        let mut p = Pair::new();
        let mut wanted = vec![GIFT, VOICE];
        let mut now: HashMap<i32, &str> = HashMap::new();
        let mut next = 1000;
        p.send(&wanted, &[view(BAR, "bar"), children(BAR, &[])]);
        for _ in 0..40 {
            if dice.below(6) == 0 {
                let all = [vec![], vec![GIFT], vec![VOICE], vec![GIFT, VOICE]];
                wanted = all[dice.below(4)].clone();
            }
            let mut ops = Vec::new();
            for _ in 0..=dice.below(2) {
                let list = p.rust.lists[&BAR].clone();
                let mut fresh = |ops: &mut Vec<Op<'static>>, dice: &mut Dice| {
                    next += 1;
                    let name = names[dice.below(4)];
                    ops.push(view(next, name));
                    now.insert(next, name);
                    next
                };
                let mut list = ops.iter().fold(list, |list, op| match op {
                    Op::Children { ids, .. } => ids.clone(),
                    Op::ChildEdits { edits, .. } => edited(&list, edits).unwrap(),
                    _ => list,
                });
                match dice.below(4) {
                    0 => {
                        let id = fresh(&mut ops, &mut dice);
                        list.insert(dice.below(list.len() + 1), id);
                        ops.push(children(BAR, &list));
                    }
                    1 if !list.is_empty() => {
                        let id = list[dice.below(list.len())];
                        let name = names[dice.below(4)];
                        ops.push(named(id, name));
                        now.insert(id, name);
                    }
                    _ => {
                        let mut left = list.len();
                        let mut steps = Vec::new();
                        for _ in 0..=dice.below(3) {
                            let keep = dice.below(left + 1);
                            let del = dice.below((left - keep).min(2) + 1);
                            left -= keep + del;
                            let count = dice.below(3);
                            let ins: Vec<i32> =
                                (0..count).map(|_| fresh(&mut ops, &mut dice)).collect();
                            steps.push(edit(keep, del, &ins));
                        }
                        ops.push(edits(BAR, &steps));
                    }
                }
            }
            p.send(&wanted, &ops);
            // An id the user did not hide when the view got it is not remembered.
            let known = &p.hidden.guests[&7].views;
            for (id, spot) in known {
                assert!(spot.is_none_or(|spot| spot.id == now[id]), "seed {seed}");
            }
            let is_gone = |id: &i32| {
                let spot = known.get(id).copied().flatten();
                spot.is_some_and(|spot| wanted.contains(&spot))
            };
            let mut expected = p.rust.lists[&BAR].clone();
            expected.retain(|id| !is_gone(id));
            assert_eq!(p.bar(), expected, "seed {seed}");
        }
    }
}
