//! ReviewDB's section in a profile (5.4.3) on its way through the calls. What the profile needs to
//! look like is tested in `phoecord-android-ui`.

use super::*;
use phoecord_plugins::review_db::{Found, ProfileReview, shared_reviews};

const USER: u64 = 100_000_000_000_000_003;

fn key(name: &str) -> [u8; 2] {
    drawing::key(name).to_le_bytes()
}

fn create(id: i32, kind: &str, props: &[(&str, &str)]) -> Vec<u8> {
    let mut out = drawing::create(id, kind, None);
    out.truncate(out.len() - 2);
    out.extend((props.len() as u16).to_le_bytes());
    for (name, value) in props {
        out.extend(key(name));
        out.push(6);
        out.extend((value.len() as u32).to_le_bytes());
        out.extend(value.as_bytes());
    }
    out
}

fn profile() -> Vec<u8> {
    let uri = format!("https://cdn.discordapp.com/avatars/{USER}/a.webp?size=160");
    let mut out = vec![1];
    let mut view = |id: i32, kind: &str, props: &[(&str, &str)], kids: &[i32]| {
        out.extend(create(id, kind, props));
        if !kids.is_empty() {
            out.extend(drawing::children(id, kids));
        }
    };
    view(
        10,
        "view",
        &[("accessibilityId", "profile-banner-color")],
        &[],
    );
    view(11, "stack", &[], &[10]);
    view(12, "image", &[("uri", &uri)], &[]);
    view(13, "stack", &[], &[12]);
    view(14, "text", &[("role", "header"), ("text", "Bio")], &[]);
    view(15, "text", &[("text", "hello")], &[]);
    view(16, "view", &[], &[14, 15]);
    view(17, "view", &[], &[16]);
    view(18, "view", &[], &[17]);
    view(19, "view", &[], &[13, 18]);
    view(20, "view", &[], &[11, 19]);
    view(21, "stack", &[], &[20]);
    view(
        22,
        "scroll",
        &[("accessibilityId", "profile-scroll")],
        &[21],
    );
    out
}

fn says(text: &str) -> Option<Section> {
    Some(Section {
        header: "Reviews".into(),
        text: text.into(),
    })
}

fn holds(bytes: &[u8], text: &str) -> bool {
    bytes.windows(text.len()).any(|w| w == text.as_bytes())
}

/// Discord draws a profile; what Java gets.
fn opened(s: &Setup, host: jobject) -> Vec<u8> {
    let names: Vec<String> = Screens::wanted_names().map(String::from).collect();
    s.calls.show_page(&names).unwrap();
    s.vm.received();
    assert!(s.invoke(host, &[&DRAWING, &profile()[..]].concat()));
    let mut got = s.vm.received();
    assert_eq!(got.len(), 1);
    got.remove(0)
}

/// One round of the thread that has read the reviews, on this one.
fn read(s: &Setup) {
    s.calls.asking.set(Some(Instant::now()));
    // SAFETY: the fake's env.
    unsafe { s.calls.next_asking(s.vm.env()) };
}

#[test]
fn the_reviews_come_into_the_open_profile() {
    let s = setup();
    let host = s.known_host(1);
    *lock(&s.script.reviews) = says("loading");
    let got = opened(&s, host);
    drawing::named(&got, "phoecord.profile.reviews");
    assert!(holds(&got, "loading"));
    assert_eq!(*lock(&s.script.wanted), [USER]);

    read(&s);
    assert_eq!(s.vm.tasks(host), 0, "nothing new to say");
    *lock(&s.script.reviews) = says("ann: nice");
    read(&s);
    assert!(s.vm.received().is_empty(), "not from that thread");
    assert_eq!(s.vm.tasks(host), 1, "a turn is asked for");
    s.run(host, 1);
    let got = s.vm.received();
    assert_eq!(got.len(), 1);
    assert!(got[0].starts_with(&DRAWING) && holds(&got[0], "ann: nice"));
    s.dispatch(1, &batch(&[b"theirs"]));
    assert!(s.vm.received().is_empty(), "once");
    assert_eq!(s.vm.references(), (1, 1));
}

#[test]
fn inside_a_call_it_waits_for_the_next_turn() {
    let s = setup();
    let host = s.known_host(1);
    *lock(&s.script.reviews) = says("loading");
    opened(&s, host);
    *lock(&s.script.reviews) = says("late");
    calling(|| s.dispatch(1, &batch(&[b"theirs"])));
    assert!(s.vm.received().is_empty());
    assert_eq!(s.vm.tasks(host), 1);
    s.run(host, 1);
    assert_eq!(s.vm.received().len(), 1);

    // The guest goes: nobody is asked for a turn any more.
    *lock(&s.script.reviews) = says("too late");
    s.destroy(1);
    read(&s);
    assert_eq!(s.vm.tasks(host), 0);
}

#[test]
fn switched_off_the_profile_is_discords() {
    let s = setup();
    let host = s.known_host(1);
    assert_eq!(opened(&s, host), [&DRAWING, &profile()[..]].concat());
    assert!(lock(&s.script.wanted).is_empty());
}

/// What the section says with the real plugin and its real switch.
#[test]
fn only_somebody_elses_profile_and_only_with_the_plugin_on() {
    use phoecord_android_bridge::Asks;

    let files = std::env::temp_dir().join(format!("phoecord-reviews-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&files);
    let engine = || engine::new(&files, false, Arc::new(Asks::new(|_, _| false)), |_, _| {});
    let off = engine().unwrap();
    off.shared.account.lock().unwrap().user_id = Some(9);
    assert_eq!(reviews::section(&off, USER), None);
    off.shared.persist_enabled("review_db", true).unwrap();

    let on = engine().unwrap();
    assert_eq!(reviews::section(&on, USER), None, "not signed in yet");
    on.shared.account.lock().unwrap().user_id = Some(9);
    assert_eq!(reviews::section(&on, 9), None, "one's own");
    let text = |user| reviews::section(&on, user).unwrap().text;
    assert_eq!(text(USER), "Loading…");
    let review = ProfileReview {
        author: "ann".into(),
        text: "nice".into(),
    };
    let found = Found::Reviews {
        count: 1,
        reviews: vec![review],
    };
    shared_reviews().set(USER, found);
    assert_eq!(text(USER), "ann: nice");
    // Asked for twice, read once.
    reviews::ask(&on, USER);
    reviews::ask(&on, USER);
    assert_eq!(on.shared.timers.pending("review_db"), 1);
    std::fs::remove_dir_all(&files).unwrap();
}
