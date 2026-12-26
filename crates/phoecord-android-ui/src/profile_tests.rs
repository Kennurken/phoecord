//! Profiles made by hand in the form the recorder described for 359.24. What Discord really draws,
//! and how ours looks in it, only a device shows.

use super::*;
use crate::ops::{Edit, encode};
use std::collections::BTreeMap;

const GUEST: i64 = 77;
const USER: u64 = 100_000_000_000_000_001;
const OTHER: u64 = 100_000_000_000_000_002;
const SHEET: i32 = 1;
const SECTIONS: i32 = 40;
/// How far the numbers of a second profile are from those of the first.
const NEXT: i32 = 1000;

const TABLE: [&str; 10] = [
    "nothing",
    "accessibilityId",
    "accessibilityLabel",
    "height",
    "maxLines",
    "on",
    "role",
    "text",
    "uri",
    "width",
];

fn table() -> Vec<String> {
    TABLE.map(String::from).to_vec()
}

fn key(name: &str) -> u16 {
    TABLE.iter().position(|n| *n == name).unwrap() as u16
}

fn word(text: &str) -> Value<'static> {
    Value::Str(text.to_string().into())
}

fn avatar(user: u64) -> String {
    format!("https://cdn.discordapp.com/avatars/{user}/a_0f.webp?size=160")
}

fn profiles() -> Profiles {
    let mut profiles = Profiles::default();
    profiles.set_names(&table()).unwrap();
    profiles
}

fn says(text: &str) -> Section {
    Section {
        header: "Reviews".into(),
        text: text.into(),
    }
}

/// The views of a profile, children first, all numbers `more` higher.
struct Page {
    more: i32,
    ops: Vec<Op<'static>>,
}

impl Page {
    fn view(
        &mut self,
        id: i32,
        kind: &'static str,
        props: &[(&str, Value<'static>)],
        kids: &[i32],
    ) {
        let id = id + self.more;
        let props = props.iter().map(|(name, value)| (key(name), value.clone()));
        let props = props.collect();
        self.ops.push(Op::Create { id, kind, props });
        if !kids.is_empty() {
            let ids = kids.iter().map(|kid| kid + self.more).collect();
            self.ops.push(Op::Children { id, ids });
        }
    }

    fn header(&mut self, id: i32, text: &str) {
        let props = [("role", word("header")), ("text", word(text))];
        self.view(id, "text", &props, &[]);
    }

    fn change(&mut self, id: i32, to: Op<'static>) {
        let of = |op: &Op<'_>| match (op, &to) {
            (Op::Create { id, .. }, Op::Create { .. })
            | (Op::Children { id, .. }, Op::Children { .. }) => Some(*id),
            _ => None,
        };
        let at = self.ops.iter().position(|op| of(op) == Some(id)).unwrap();
        self.ops[at] = to;
    }
}

fn page(more: i32, uri: &str) -> Page {
    let mut p = Page {
        more,
        ops: Vec::new(),
    };
    let named = |name: &str| ("accessibilityId", word(name));
    p.view(3, "view", &[named("profile-banner-color")], &[]);
    p.view(4, "stack", &[], &[3]);
    p.view(5, "view", &[], &[]);
    p.view(6, "image", &[("uri", word(uri))], &[]);
    p.view(7, "stack", &[], &[6]);
    p.view(8, "view", &[], &[]);
    // Bio: words in parts, which ours cannot stand for.
    p.header(41, "Bio");
    let parts = Value::List(vec![word("a"), word("b")]);
    p.view(42, "text", &[("text", word("ab")), ("nothing", parts)], &[]);
    // Nor for one with a fixed height.
    let fixed = [("text", word("add")), ("height", Value::F64(20.0))];
    p.view(50, "text", &fixed, &[]);
    p.view(43, "view", &[], &[41, 42, 50]);
    // Member Since: a picture and a text in a row.
    p.header(44, "Member Since");
    p.view(45, "image", &[("uri", word("res://ic"))], &[]);
    let since = [
        ("text", word("1 Jan 2020")),
        ("maxLines", Value::I32(1)),
        ("on", Value::List(vec![word("press")])),
        ("accessibilityLabel", word("since")),
        ("role", word("button")),
    ];
    p.view(46, "text", &since, &[]);
    p.view(47, "view", &[("width", word("fill"))], &[45, 46]);
    p.view(48, "view", &[("nothing", Value::F64(8.0))], &[44, 47]);
    // Note: a button without a header. Its text is nearer than any other, but not to be copied.
    p.view(49, "text", &[("text", word("Note"))], &[]);
    p.view(
        51,
        "view",
        &[named("Note"), ("role", word("button"))],
        &[49],
    );
    p.view(SECTIONS, "view", &[], &[43, 48, 51]);
    p.view(9, "view", &[], &[]);
    p.view(10, "view", &[], &[9, SECTIONS]);
    p.view(11, "view", &[], &[7, 8, 10]);
    p.view(12, "view", &[], &[4, 5, 11]);
    p.view(13, "stack", &[], &[12]);
    p.view(2, "scroll", &[named("profile-scroll")], &[13]);
    p.view(SHEET, "sheet", &[], &[2]);
    p
}

/// Java's views: the text and the children of each.
#[derive(Default)]
struct Java(BTreeMap<i32, (Option<String>, Vec<i32>)>);

impl Java {
    fn apply(&mut self, batch: &[u8]) {
        for (_, op) in ops::decode(batch).expect("a batch Java can read") {
            let said = |props: &Props<'_>| {
                let text = find(props, key("text")).and_then(Value::str);
                text.map(String::from)
            };
            match op {
                Op::Create { id, props, .. } => {
                    let old = self.0.insert(id, (said(&props), Vec::new()));
                    assert!(old.is_none(), "{id} twice");
                }
                Op::Update { id, props } => {
                    let view = self.0.get_mut(&id).expect("updated");
                    view.0 = said(&props).or(view.0.take());
                }
                Op::Children { id, ids } => {
                    assert!(ids.iter().all(|id| self.0.contains_key(id)));
                    self.0.get_mut(&id).expect("a parent").1 = ids;
                }
                Op::ChildEdits { id, edits } => {
                    let view = self.0.get_mut(&id).expect("a parent");
                    view.1 = ops::edited(&view.1, &edits).expect("edits that fit");
                }
                Op::Delete { ids } => {
                    for id in ids {
                        assert!(self.0.remove(&id).is_some(), "{id} is not there");
                    }
                }
                _ => {}
            }
        }
    }

    /// What our views say, from the last of the sections.
    fn ours(&self, more: i32) -> Vec<String> {
        let last = self.0[&(SECTIONS + more)].1.last();
        let mut below: Vec<i32> = last.copied().into_iter().collect();
        assert!(below[0] >= FIRST_ID, "ours is last");
        let mut at = 0;
        while let Some(id) = below.get(at) {
            below.extend(&self.0[id].1);
            at += 1;
        }
        let said = below.iter().filter_map(|id| self.0[id].0.clone());
        said.collect()
    }

    fn count(&self) -> usize {
        self.0.range(FIRST_ID..).count()
    }
}

/// Rust draws `ops`; what Java gets.
fn draw(p: &mut Profiles, java: &mut Java, ops: &[Op<'_>]) -> bool {
    let batch = encode(ops);
    let new = p.on_ops(Some(GUEST), &batch, true, |_| Some(says("Loading")));
    java.apply(new.as_deref().unwrap_or(&batch));
    new.is_some()
}

/// Why no section comes into this one.
fn refused(page: &Page) -> String {
    let mut p = profiles();
    let batch = encode(&page.ops);
    let asked = |user| panic!("{user} is not certain");
    assert_eq!(p.on_ops(Some(GUEST), &batch, true, asked), None);
    assert!(p.take_opened(GUEST).is_empty());
    let mut log = p.take_log();
    assert_eq!(log.len(), 1, "{log:?}");
    log.remove(0)
}

#[test]
fn the_section_is_drawn_with_the_profile_and_filled_later() {
    let (mut p, mut java) = (profiles(), Java::default());
    assert!(draw(&mut p, &mut java, &page(0, &avatar(USER)).ops));
    assert_eq!(java.ours(0), ["Reviews", "Loading"]);
    assert_eq!(p.take_opened(GUEST), [USER]);
    assert!(p.take_opened(GUEST).is_empty());

    let now = |user| (user == USER).then(|| says("ann: nice\nbob: kind"));
    let same = |_| Some(says("Loading"));
    assert!(p.outdated(same).is_empty() && p.update(GUEST, same).is_none());
    assert_eq!(p.outdated(now), [GUEST]);
    let batch = p.update(GUEST, now).unwrap();
    java.apply(&batch);
    assert_eq!(java.ours(0), ["Reviews", "ann: nice\nbob: kind"]);
    assert!(p.outdated(now).is_empty());
    assert!(p.take_log().is_empty());
}

#[test]
fn ours_listens_to_nothing_and_has_no_name_of_discords() {
    let mut p = profiles();
    let batch = encode(&page(0, &avatar(USER)).ops);
    let new = p.on_ops(Some(GUEST), &batch, true, |_| Some(says("x")));
    let new = new.unwrap();
    let mut ours = 0;
    for (_, op) in ops::decode(&new).unwrap() {
        if let Op::Create { id, props, .. } = op
            && id >= FIRST_ID
        {
            ours += 1;
            for name in ["on", "accessibilityLabel", "maxLines"] {
                assert_eq!(find(&props, key(name)), None, "{name}");
            }
            let role = find(&props, key("role"));
            assert!(role.is_none_or(|role| *role == word("header")));
            let name = find(&props, key("accessibilityId"));
            assert!(name.is_none_or(|name| *name == word(OURS)));
        }
    }
    // The box, the header, the row and the text in it, without Discord's picture.
    assert_eq!(ours, 4);
}

#[test]
fn blocks_without_a_header_stay_where_they_are() {
    // The note first, in the middle and last; a picture and an empty view among them.
    for ids in [
        vec![51, 43, 48],
        vec![43, 51, 48],
        vec![45, 48, 8, 51],
        vec![48, 51],
    ] {
        let mut page = page(0, &avatar(USER));
        let id = SECTIONS;
        page.change(
            SECTIONS,
            Op::Children {
                id,
                ids: ids.clone(),
            },
        );
        let (mut p, mut java) = (profiles(), Java::default());
        assert!(draw(&mut p, &mut java, &page.ops), "{ids:?}");
        assert_eq!(java.ours(0), ["Reviews", "Loading"]);
        let all = &java.0[&SECTIONS].1;
        assert_eq!(all[..all.len() - 1], ids);
        // Made of "Member Since" and its row, not of the note.
        assert_eq!(java.count(), 4);
        assert!(p.take_log().is_empty());
    }
}

#[test]
fn it_stays_last_and_goes_with_the_profile() {
    let (mut p, mut java) = (profiles(), Java::default());
    draw(&mut p, &mut java, &page(0, &avatar(USER)).ops);
    let before = java.0.len();
    let (id, kind) = (60, "view");
    let made = Op::Create {
        id,
        kind,
        props: Vec::new(),
    };
    let ids = vec![id, 43, 48, 51];
    let whole = Op::Children { id: SECTIONS, ids };
    assert!(draw(&mut p, &mut java, &[made, whole]));
    assert_eq!(java.ours(0), ["Reviews", "Loading"]);
    // Rust counts without ours.
    let edits = vec![Edit {
        keep: 0,
        del: 1,
        ins: Vec::new(),
    }];
    let edit = Op::ChildEdits {
        id: SECTIONS,
        edits,
    };
    let gone = Op::Delete { ids: vec![id] };
    assert!(!draw(&mut p, &mut java, &[edit, gone]));
    assert_eq!(java.ours(0), ["Reviews", "Loading"]);
    assert_eq!(java.0.len(), before);

    let theirs = java.0.range(..FIRST_ID).map(|(id, _)| *id).collect();
    assert!(draw(&mut p, &mut java, &[Op::Delete { ids: theirs }]));
    assert!(java.0.is_empty(), "nothing of ours is left");
    assert!(p.outdated(|_| Some(says("late"))).is_empty());
}

#[test]
fn two_open_profiles_each_have_their_own() {
    let (mut p, mut java) = (profiles(), Java::default());
    draw(&mut p, &mut java, &page(0, &avatar(USER)).ops);
    draw(&mut p, &mut java, &page(NEXT, &avatar(OTHER)).ops);
    assert_eq!(p.take_opened(GUEST), [USER, OTHER]);
    let batch = p.update(GUEST, |user| Some(says(&user.to_string())));
    java.apply(&batch.unwrap());
    assert_eq!(java.ours(0)[1], USER.to_string());
    assert_eq!(java.ours(NEXT)[1], OTHER.to_string());
    // One closes, and a third opens in the same batch, in views with the numbers of the first.
    let theirs = java.0.range(..NEXT).map(|(id, _)| *id).collect();
    let mut ops = vec![Op::Delete { ids: theirs }];
    ops.extend(page(0, &avatar(USER + 5)).ops);
    draw(&mut p, &mut java, &ops);
    assert_eq!(java.ours(0)[1], "Loading");
    assert_eq!(java.ours(NEXT)[1], OTHER.to_string());
    assert_eq!(java.count(), 8);
}

#[test]
fn without_certainty_whose_it_is_there_is_none() {
    let nobody = refused(&page(0, "https://cdn.discordapp.com/embed/avatars/3.png"));
    assert!(nobody.contains("names nobody"), "{nobody}");
    assert!(refused(&page(0, "res://avatar")).contains("names nobody"));

    let mut two = page(0, &avatar(USER));
    let banner = format!("https://cdn.discordapp.com/banners/{OTHER}/b.webp");
    two.change(
        3,
        Op::Create {
            id: 3,
            kind: "image",
            props: vec![
                (key("accessibilityId"), word("profile-banner-image")),
                (key("uri"), word(&banner)),
            ],
        },
    );
    assert!(refused(&two).contains("two users"));
    for (uri, user) in [
        (avatar(USER), Some(USER)),
        (
            format!("https://cdn.discordapp.com/guilds/5/users/{USER}/avatars/a.webp"),
            Some(USER),
        ),
        (
            "https://cdn.discordapp.com/avatar-decoration-presets/a_1.png".into(),
            None,
        ),
        ("https://cdn.discordapp.com/avatars/12/a.png".into(), None),
        (avatar(USER).replace("https", "http"), None),
    ] {
        assert_eq!(user_of(&uri), user, "{uri}");
    }
}

#[test]
fn views_that_show_another_profile_lose_what_ours_said() {
    let (mut p, mut java) = (profiles(), Java::default());
    draw(&mut p, &mut java, &page(0, &avatar(USER)).ops);
    let to = |user| Op::Update {
        id: 6,
        props: vec![(key("uri"), word(&avatar(user)))],
    };
    assert!(!draw(&mut p, &mut java, &[to(USER)]));
    assert!(draw(&mut p, &mut java, &[to(OTHER)]));
    assert_eq!(java.ours(0), ["", ""]);
    assert!(p.outdated(|_| Some(says("late"))).is_empty());
}

#[test]
fn a_profile_laid_out_in_another_way_stays_discords() {
    let uri = avatar(USER);
    let mut tabs = page(0, &uri);
    let named = vec![(key("accessibilityId"), word("profile-tab-wishlist"))];
    tabs.change(
        5,
        Op::Create {
            id: 5,
            kind: "view",
            props: named,
        },
    );
    assert!(refused(&tabs).contains("tabs"));

    let mut other = page(0, &uri);
    let ids = vec![12, 5];
    other.change(13, Op::Children { id: 13, ids });
    assert!(refused(&other).contains("another way"));

    // Only the note, and a view that is no section.
    let mut bare = page(0, &uri);
    let ids = vec![9, 51];
    bare.change(SECTIONS, Op::Children { id: SECTIONS, ids });
    assert!(refused(&bare).contains("no section begins with a header"));

    let mut plain = page(0, &uri);
    let ids = vec![43, 51];
    plain.change(SECTIONS, Op::Children { id: SECTIONS, ids });
    assert!(refused(&plain).contains("no section has a plain text"));

    let mut numbers = page(0, &uri);
    numbers.ops.push(Op::Create {
        id: FIRST_ID,
        kind: "view",
        props: Vec::new(),
    });
    assert!(refused(&numbers).contains("our numbers"));
}

#[test]
fn off_or_unwanted_means_nothing_is_touched() {
    let batch = encode(&page(0, &avatar(USER)).ops);
    let mut p = profiles();
    assert_eq!(p.on_ops(Some(GUEST), &batch, false, |_| panic!()), None);
    // One's own profile.
    assert_eq!(p.on_ops(Some(GUEST), &batch, true, |_| None), None);
    assert!(p.take_opened(GUEST).is_empty() && p.take_log().is_empty());
    // Before the names are known.
    let mut p = Profiles::default();
    assert_eq!(p.on_ops(Some(GUEST), &batch, true, |_| panic!()), None);
    assert!(p.set_names(&[]).unwrap_err().contains("uri"));
}

#[test]
fn after_what_is_not_understood_nothing_more_is_changed() {
    let new = |_: u64| Some(says("late"));
    let opened = || {
        let (mut p, mut java) = (profiles(), Java::default());
        draw(&mut p, &mut java, &page(0, &avatar(USER)).ops);
        assert_eq!(p.outdated(new), [GUEST]);
        (p, java)
    };
    let (mut p, _) = opened();
    assert_eq!(p.on_ops(Some(GUEST), &[1, 99], true, |_| None), None);
    assert!(p.update(GUEST, new).is_none());

    let (mut p, _) = opened();
    let other = thread::scope(|s| s.spawn(|| p.update(GUEST, new)).join().unwrap());
    assert!(other.is_none() && p.outdated(new).is_empty());

    let (mut p, _) = opened();
    p.lost(GUEST);
    assert!(p.outdated(new).is_empty());
    let (mut p, _) = opened();
    p.failed(GUEST);
    assert!(p.take_opened(GUEST).is_empty() && p.outdated(new).is_empty());
    let (mut p, _) = opened();
    p.closed(GUEST);
    assert!(p.outdated(new).is_empty());
}
