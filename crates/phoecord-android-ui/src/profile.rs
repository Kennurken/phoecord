//! 5.4.3: a section of ours at the end of a profile (ReviewDB), a header and a text.
//!
//! **Whose profile.** The numbers in the addresses of the picture and the banner Discord has drawn
//! at its top say it: `…/avatars/<user>/…`, `…/users/<user>/avatars/…`. It is what the user sees,
//! so it holds however many profiles are opened how quickly. If they name nobody (somebody
//! without a picture of their own), or two users, **there is no section**: the reviews of somebody
//! else would be worse.
//!
//! **Where.** `profile-scroll` > a stack > a column: the banner first, the content last. In the
//! content the picture is first, and the last view of its last view holds the sections. Most are a
//! column that begins with a header; others, as the note only the user sees, are left as they are.
//! Without any with a header, or laid out in any other way, the profile stays Discord's.
//!
//! **What it looks like.** Copies of the views of one of Discord's sections on the way to its
//! text, with our words. They stand last, so Rust's edits of the list, which count from the front,
//! stay right.
//!
//! **Later.** The section is drawn with the profile, in Rust's own batch. When there is more to
//! say only the texts of our two views change ([`Profiles::update`]). It goes with Discord's.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::ops::Range;
use std::thread::{self, ThreadId};

use memchr::memmem;

use crate::look::Drawn;
use crate::menu::writable;
use crate::ops::{self, Op, Props, Value, find};
use crate::{Log, Ranged, Splice};

/// Our views in profiles are numbered from here, apart from those of the other parts.
const FIRST_ID: i32 = 0x7000_0000;
const SCROLL: &str = "profile-scroll";
const BANNER: &str = "profile-banner";
/// A profile with tabs is laid out in another way.
const TAB: &str = "profile-tab";
const OURS: &str = "phoecord.profile.reviews";

/// What our section says.
#[derive(Clone, Debug, PartialEq)]
pub struct Section {
    pub header: String,
    pub text: String,
}

/// Each guest with its open profiles, as in [`crate::Screens`].
#[derive(Default)]
pub struct Profiles {
    names: Option<Names>,
    guests: HashMap<i64, Guest>,
    early: Guest,
    log: Log,
}

#[derive(Default)]
struct Guest {
    open: Vec<Open>,
    /// Users a section was drawn for since [`Profiles::take_opened`].
    opened: Vec<u64>,
    /// How many numbers from [`FIRST_ID`] on are used.
    used: i32,
}

/// A profile with our section.
struct Open {
    user: u64,
    /// What holds the sections.
    sections: i32,
    /// It and all it is in.
    above: HashSet<i32>,
    /// Views whose address says whose profile it is.
    pictures: HashSet<i32>,
    root: i32,
    ids: Vec<i32>,
    header: i32,
    text: i32,
    shown: Section,
    /// The one Rust drew it on.
    thread: ThreadId,
    /// It is not known whether it is still there: nothing of it is changed any more.
    lost: bool,
}

/// The numbers of the names used here.
struct Names {
    a11y_id: u16,
    a11y_label: u16,
    height: u16,
    max_lines: u16,
    on: u16,
    role: u16,
    text: u16,
    uri: u16,
    width: u16,
}

impl Names {
    fn from_table(table: &[String]) -> Result<Names, String> {
        let mut wrong = Vec::new();
        let mut need = |name: &'static str| {
            let mut at = table.iter().enumerate().filter(|(_, n)| *n == name);
            match (at.next().map(|(i, _)| u16::try_from(i)), at.next()) {
                (Some(Ok(number)), None) => number,
                _ => {
                    wrong.push(name);
                    0
                }
            }
        };
        let names = Names {
            a11y_id: need("accessibilityId"),
            a11y_label: need("accessibilityLabel"),
            height: need("height"),
            max_lines: need("maxLines"),
            on: need("on"),
            role: need("role"),
            text: need("text"),
            uri: need("uri"),
            width: need("width"),
        };
        if wrong.is_empty() {
            Ok(names)
        } else {
            Err(format!("not once in the table: {}", wrong.join(", ")))
        }
    }
}

/// The user an address of a picture or a banner names.
fn user_of(uri: &str) -> Option<u64> {
    let path = uri.strip_prefix("https://")?.split(['?', '#']).next()?;
    let parts: Vec<&str> = path.split('/').collect();
    let number = match parts[..] {
        [_, "avatars" | "banners", user, _] => user,
        [_, "guilds", _, "users", user, "avatars" | "banners", _] => user,
        _ => return None,
    };
    let digits = number.len() >= 15 && number.bytes().all(|b| b.is_ascii_digit());
    digits.then(|| number.parse().ok())?
}

impl Profiles {
    /// As [`crate::Screens::set_names`]. Until it is given nothing is done.
    pub fn set_names(&mut self, table: &[String]) -> Result<(), String> {
        self.names = Some(Names::from_table(table)?);
        Ok(())
    }

    /// Lines for the log since the last call.
    pub fn take_log(&mut self) -> Vec<String> {
        std::mem::take(&mut self.log.lines)
    }

    /// The last batch of [`Profiles::on_ops`] did not reach Java, which got Rust's own instead.
    pub fn failed(&mut self, guest: i64) {
        if let Some(guest) = self.guests.get_mut(&guest) {
            guest.open.clear();
            guest.opened.clear();
        }
    }

    /// The last batch of [`Profiles::update`] did not reach Java.
    pub fn lost(&mut self, guest: i64) {
        let open = self.guests.get_mut(&guest).map(|guest| &mut guest.open);
        open.into_iter().flatten().for_each(|open| open.lost = true);
        self.log
            .say("profile: Java did not take our change, the section stays as it is".into());
    }

    /// The guest is destroyed, and its number may be given to another.
    pub fn closed(&mut self, guest: i64) {
        self.guests.remove(&guest);
    }

    /// The users whose profiles got a section since the last call.
    pub fn take_opened(&mut self, guest: i64) -> Vec<u64> {
        let guest = self.guests.get_mut(&guest);
        guest.map_or_else(Vec::new, |guest| std::mem::take(&mut guest.opened))
    }

    /// A batch from Rust: the one to send instead, or `None` to send it as it came. `active`: the
    /// plugin is on. `section` says what stands in the profile of a user at first; `None`: no
    /// section there.
    pub fn on_ops(
        &mut self,
        guest: Option<i64>,
        batch: &[u8],
        active: bool,
        section: impl FnOnce(u64) -> Option<Section>,
    ) -> Option<Vec<u8>> {
        let names = self.names.as_ref()?;
        let g = match guest {
            None => &mut self.early,
            Some(id) => (self.guests.entry(id)).or_insert_with(|| std::mem::take(&mut self.early)),
        };
        let opens = active && memmem::find(batch, SCROLL.as_bytes()).is_some();
        // Most batches end here, unread.
        if g.open.is_empty() && !opens {
            return None;
        }
        let Some(ops) = ops::decode(batch) else {
            g.open.iter_mut().for_each(|open| open.lost = true);
            self.log
                .say("profile: a batch cannot be read, no section in it".into());
            return None;
        };
        let mut puts = g.keep(names, &ops);
        if opens {
            match g.draw(names, &ops, section) {
                Ok(put) => puts.extend(put),
                Err(why) => self.log.say(format!("profile: {why}, no section")),
            }
        }
        puts.sort_by_key(|(place, _)| place.start);
        let mut splice = Splice {
            batch,
            done: 0,
            out: Vec::new(),
        };
        for (place, ops) in puts {
            splice.put(place.start, place.end, &ops);
        }
        splice.finish()
    }

    /// The guests with a section that says something else than `section` says now.
    pub fn outdated(&self, section: impl Fn(u64) -> Option<Section>) -> Vec<i64> {
        let old = |guest: &Guest| guest.open.iter().any(|open| open.later(&section).is_some());
        let guests = self.guests.iter().filter(|(_, guest)| old(guest));
        guests.map(|(id, _)| *id).collect()
    }

    /// The batch that makes the sections of `guest` say what `section` says. To be sent as those
    /// of [`crate::Screens::run`]; when it cannot be, [`Profiles::lost`] has to know.
    pub fn update(
        &mut self,
        guest: i64,
        section: impl Fn(u64) -> Option<Section>,
    ) -> Option<Vec<u8>> {
        let (names, g) = (self.names.as_ref()?, self.guests.get_mut(&guest)?);
        let mut ops = Vec::new();
        for open in &mut g.open {
            let Some(new) = open.later(&section) else {
                continue;
            };
            if open.thread != thread::current().id() {
                // Ours could cross with Rust's on the way to Java.
                open.lost = true;
                self.log
                    .say("profile: Discord draws from another thread, no change".into());
                continue;
            }
            for (id, text) in [(open.header, &new.header), (open.text, &new.text)] {
                let props = vec![(names.text, Value::Str(text.clone().into()))];
                ops.push(Op::Update { id, props });
            }
            open.shown = new;
        }
        (!ops.is_empty()).then(|| ops::encode(&ops))
    }
}

impl Open {
    /// What it should say, if that is something else than it does.
    fn later(&self, section: &impl Fn(u64) -> Option<Section>) -> Option<Section> {
        if self.lost {
            return None;
        }
        section(self.user).filter(|new| *new != self.shown)
    }
}

/// Operations in the place of these bytes of a batch.
type Put<'a> = (Range<usize>, Vec<Op<'a>>);

impl Guest {
    /// Keeps our sections where they are while Rust changes the profiles, and lets them go with
    /// them.
    fn keep<'a>(&mut self, names: &Names, ops: &[Ranged<'a>]) -> Vec<Put<'a>> {
        let mut puts = Vec::new();
        for (place, op) in ops {
            match op {
                Op::Children { id, ids } => {
                    if let Some(open) = self.open.iter().find(|open| open.sections == *id) {
                        let ids = ids.iter().copied().chain([open.root]).collect();
                        puts.push((place.clone(), vec![Op::Children { id: *id, ids }]));
                    }
                }
                Op::Delete { ids } => {
                    let gone = |open: &mut Open| ids.iter().any(|id| open.above.contains(id));
                    let ours = self.open.extract_if(.., gone).flat_map(|open| open.ids);
                    let ours: Vec<i32> = ours.collect();
                    if !ours.is_empty() {
                        let ids = ids.iter().copied().chain(ours).collect();
                        puts.push((place.clone(), vec![Op::Delete { ids }]));
                    }
                }
                // The number is used again: the profile went in a batch that was not read.
                Op::Create { id, .. } => self.open.retain(|open| !open.above.contains(id)),
                Op::Update { id, props } => {
                    let named = find(props, names.uri).and_then(Value::str);
                    let named = named.and_then(user_of);
                    for open in &mut self.open {
                        if open.pictures.contains(id) && named.is_some_and(|it| it != open.user) {
                            // Another profile in the same views. What ours says goes at least.
                            let bare = |id| Op::Update {
                                id,
                                props: vec![(names.text, Value::Str("".into()))],
                            };
                            open.lost = true;
                            let end = place.end..place.end;
                            puts.push((end, vec![bare(open.header), bare(open.text)]));
                        }
                    }
                }
                _ => {}
            }
        }
        puts
    }

    /// Puts our section into the profile this batch draws, or says why not. `Ok(None)`: it draws
    /// none, or nobody wants a section there.
    fn draw<'a>(
        &mut self,
        names: &Names,
        ops: &[Ranged<'a>],
        section: impl FnOnce(u64) -> Option<Section>,
    ) -> Result<Option<Put<'a>>, &'static str> {
        let drawn = Drawn::new(ops.iter().map(|(_, op)| op));
        let name = |id: i32| drawn.prop(id, names.a11y_id).and_then(Value::str);
        let mut scrolls = drawn.creates.keys().filter(|id| name(**id) == Some(SCROLL));
        let Some(scroll) = scrolls.next().copied() else {
            return Ok(None);
        };
        if scrolls.next().is_some() {
            return Err("two are drawn at once");
        }
        let mut views = drawn.creates.keys();
        if views.any(|id| name(*id).is_some_and(|name| name.starts_with(TAB))) {
            return Err("it has tabs");
        }
        if drawn.creates.keys().any(|id| *id >= FIRST_ID) {
            return Err("Discord uses our numbers");
        }
        let place = Place::find(names, &drawn, scroll)?;
        let look = Look::find(names, &drawn, place.sections)?;
        // The last word on the list of sections, behind which ours comes.
        let of_ours = |op: &Op<'_>| match op {
            Op::Children { id, .. } | Op::ChildEdits { id, .. } | Op::Named { id, .. } => {
                *id == place.sections
            }
            _ => false,
        };
        let last = ops.iter().rev().find(|(_, op)| of_ours(op));
        let (Some((at, last)), Some(kids)) = (last, drawn.kids.get(&place.sections)) else {
            return Err("its sections are not known");
        };
        if matches!(last, Op::Named { .. }) {
            return Err("its sections are not known");
        }
        let Some(section) = section(place.user) else {
            return Ok(None);
        };

        let mut copy = Copy {
            names,
            drawn: &drawn,
            next: FIRST_ID.saturating_add(self.used),
            ops: Vec::new(),
            ids: Vec::new(),
        };
        let header = copy.text(look.header, &section.header);
        let text = copy.text(look.text, &section.text);
        let mut inner = text;
        for id in &look.boxes {
            inner = copy.make(*id, vec![inner], None);
        }
        let root = copy.make(look.section, vec![header, inner], Some(OURS));
        self.used = copy.next - FIRST_ID;
        let (mut put, ids) = (copy.ops, copy.ids);
        put.push(Op::Children {
            id: place.sections,
            ids: kids.iter().copied().chain([root]).collect(),
        });
        let from = match last {
            Op::Children { .. } => at.start,
            _ => at.end,
        };
        self.opened.push(place.user);
        self.open.push(Open {
            user: place.user,
            sections: place.sections,
            above: place.above,
            pictures: place.pictures,
            root,
            ids,
            header,
            text,
            shown: section,
            thread: thread::current().id(),
            lost: false,
        });
        Ok(Some((from..at.end, put)))
    }
}

/// Where the section goes, and whose profile it is.
struct Place {
    user: u64,
    pictures: HashSet<i32>,
    sections: i32,
    above: HashSet<i32>,
}

impl Place {
    fn find(names: &Names, drawn: &Drawn<'_, '_>, scroll: i32) -> Result<Place, &'static str> {
        const OTHER: &str = "it is laid out in another way";
        let kind = |id: i32| drawn.creates.get(&id).map(|(kind, _)| *kind);
        let kids = |id: i32| drawn.kids.get(&id).map_or(&[][..], Vec::as_slice);
        let only = |id: i32, wanted: &str| match kids(id) {
            [kid] if kind(*kid) == Some(wanted) => Ok(*kid),
            _ => Err(OTHER),
        };
        if kind(scroll) != Some("scroll") {
            return Err(OTHER);
        }
        let column = only(only(scroll, "stack")?, "view")?;
        let last_view = |id: i32| {
            let last = kids(id).last().copied();
            last.filter(|id| kind(*id) == Some("view")).ok_or(OTHER)
        };
        let first_stack = |id: i32| {
            let first = kids(id).first().copied();
            first.filter(|id| kind(*id) == Some("stack")).ok_or(OTHER)
        };
        let banner = first_stack(column)?;
        let content = last_view(column)?;
        let picture = first_stack(content)?;
        let sections = last_view(last_view(content)?)?;
        let is_banner = |id: &i32| {
            let name = drawn.prop(*id, names.a11y_id).and_then(Value::str);
            name.is_some_and(|name| name.starts_with(BANNER))
        };
        if !drawn.below(banner).iter().any(is_banner) {
            return Err(OTHER);
        }

        let mut users = BTreeSet::new();
        let mut pictures = HashSet::new();
        for id in drawn.below(banner).into_iter().chain(drawn.below(picture)) {
            let uri = drawn.prop(id, names.uri).and_then(Value::str);
            if let Some(uri) = uri {
                pictures.insert(id);
                users.extend(user_of(uri));
            }
        }
        let user = match (users.pop_first(), users.pop_first()) {
            (Some(user), None) => user,
            (Some(_), Some(_)) => return Err("its pictures name two users"),
            _ if pictures.is_empty() => return Err("it has no address of a picture"),
            _ => return Err("its picture names nobody"),
        };

        let mut above = HashSet::new();
        let mut next = Some(sections);
        // Each view once, so this ends.
        while let Some(id) = next.filter(|id| drawn.creates.contains_key(id) && above.insert(*id)) {
            next = drawn.parents.get(&id).copied();
        }
        Ok(Place {
            user,
            pictures,
            sections,
            above,
        })
    }
}

/// The views of Discord's ours are copies of.
struct Look {
    section: i32,
    header: i32,
    text: i32,
    /// What the text is in, up to the section, the innermost first.
    boxes: Vec<i32>,
}

impl Look {
    fn find(names: &Names, drawn: &Drawn<'_, '_>, sections: i32) -> Result<Look, &'static str> {
        let mut best: Option<Look> = None;
        let mut headed = false;
        let all = drawn.kids.get(&sections).map_or(&[][..], Vec::as_slice);
        for section in all {
            let kind = drawn.creates.get(section).map(|(kind, _)| *kind);
            let kids = drawn.kids.get(section).map_or(&[][..], Vec::as_slice);
            let Some((header, rest)) = kids.split_first().filter(|_| kind == Some("view")) else {
                continue;
            };
            let role = drawn.prop(*header, names.role).and_then(Value::str);
            if role != Some("header") || !plain(names, drawn, *header) {
                continue;
            }
            headed = true;
            for id in rest.iter().flat_map(|id| drawn.below(*id)) {
                let Some(boxes) = boxes(names, drawn, *section, id) else {
                    continue;
                };
                if best.as_ref().is_none_or(|b| boxes.len() < b.boxes.len()) {
                    best = Some(Look {
                        section: *section,
                        header: *header,
                        text: id,
                        boxes,
                    });
                }
            }
        }
        best.ok_or(if headed {
            "no section has a plain text"
        } else {
            "no section begins with a header"
        })
    }
}

/// Whether `id` is a text whose words are in `text` and nowhere else, so that ours can take their
/// place.
fn plain(names: &Names, drawn: &Drawn<'_, '_>, id: i32) -> bool {
    let Some((kind, props)) = drawn.creates.get(&id) else {
        return false;
    };
    let words = find(props, names.text).and_then(Value::str);
    let parts = |(key, value): &(u16, Value<'_>)| {
        *key != names.on && matches!(value, Value::List(_) | Value::Record(_) | Value::Other)
    };
    *kind == "text"
        && words.is_some_and(|words| !words.is_empty())
        && !drawn.kids.contains_key(&id)
        && !props.iter().any(parts)
}

/// The views between the text `id` and `section`, if ours may be as long as it likes in them.
fn boxes(names: &Names, drawn: &Drawn<'_, '_>, section: i32, id: i32) -> Option<Vec<i32>> {
    let free = |id: i32| {
        let size = |key| drawn.prop(id, key);
        let fixed = |value: Option<&Value<'_>>| {
            matches!(value, Some(Value::F64(_) | Value::I32(_) | Value::I64(_)))
        };
        !fixed(size(names.height)) && !fixed(size(names.width))
    };
    if !plain(names, drawn, id) || !free(id) {
        return None;
    }
    let (mut found, mut at) = (Vec::new(), *drawn.parents.get(&id)?);
    while at != section {
        let kind = drawn.creates.get(&at)?.0;
        if kind != "view" || !free(at) || found.len() > 8 {
            return None;
        }
        found.push(at);
        at = *drawn.parents.get(&at)?;
    }
    Some(found)
}

/// Makes our views, children first.
struct Copy<'n, 'd, 'o, 'a> {
    names: &'n Names,
    drawn: &'d Drawn<'o, 'a>,
    next: i32,
    ops: Vec<Op<'a>>,
    ids: Vec<i32>,
}

impl<'a> Copy<'_, '_, '_, 'a> {
    fn put(&mut self, like: i32, more: Props<'a>, kids: Vec<i32>) -> i32 {
        let id = self.next;
        self.next += 1;
        self.ids.push(id);
        // Ours listens to nothing, has no name of Discord's and shows all of its text.
        let n = self.names;
        let not = [n.a11y_id, n.a11y_label, n.on, n.max_lines];
        let (kind, mut props) = match self.drawn.creates.get(&like) {
            Some((kind, props)) => (*kind, (*props).clone()),
            None => ("view", Props::new()),
        };
        props.retain(|(key, value)| {
            // Nor is it a button for a screen reader.
            let button = *key == n.role && value.str() != Some("header");
            !button && !not.contains(key) && find(&more, *key).is_none() && writable(value)
        });
        props.extend(more);
        self.ops.push(Op::Create { id, kind, props });
        if !kids.is_empty() {
            self.ops.push(Op::Children { id, ids: kids });
        }
        id
    }

    fn make(&mut self, like: i32, kids: Vec<i32>, name: Option<&'static str>) -> i32 {
        let name = name.map(|name| (self.names.a11y_id, Value::Str(name.into())));
        self.put(like, name.into_iter().collect(), kids)
    }

    fn text(&mut self, like: i32, words: &str) -> i32 {
        let words = Value::Str(words.to_string().into());
        self.put(like, vec![(self.names.text, words)], Vec::new())
    }
}

#[cfg(test)]
#[path = "profile_tests.rs"]
mod tests;
