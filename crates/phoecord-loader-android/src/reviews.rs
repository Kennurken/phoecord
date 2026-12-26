//! 5.4.3: what ReviewDB's section says at the end of a profile. Where it goes and whose profile it
//! is are the business of `phoecord_android_ui::Profiles`; the reviews are read by the desktop's
//! plugin (`phoecord_plugins::review_db`), on the thread that may wait, only for a profile that got
//! a section.

use std::time::Instant;

use phoecord_android_ui::Section;
use phoecord_plugins::review_db::{Found, PLUGIN_ID, ProfileReview, profile_tag, shared_reviews};
use phoecord_transport::Engine;

/// Reviews shown, and characters of one and of a name.
const SHOWN: usize = 5;
const LONGEST: usize = 200;
const LONGEST_NAME: usize = 40;

pub fn on(engine: &Engine) -> bool {
    engine.cfg().is_enabled(PLUGIN_ID)
}

/// What stands in the profile of `user` now; `None`: no section there. One's own profile gets
/// none, and before the client has said who that is nobody's does.
pub fn section(engine: &Engine, user: u64) -> Option<Section> {
    if !on(engine) {
        return None;
    }
    let own = {
        let account = engine.shared.account.lock().ok()?;
        account.user_id.is_none_or(|own| own == user) || account.known_ids.contains(&user)
    };
    (!own).then(|| say(shared_reviews().found(user)))
}

/// Has the reviews of `user` read, unless they are still fresh.
pub fn ask(engine: &Engine, user: u64) {
    let (timers, tag) = (&engine.shared.timers, profile_tag(user));
    timers.cancel(PLUGIN_ID, &tag);
    // Too many are waiting: it is asked for when the profile is next opened.
    let _ = timers.schedule(PLUGIN_ID, 0, &tag, Instant::now());
}

fn say(found: Option<Found>) -> Section {
    let (count, text) = match found {
        None => (None, "Loading…".into()),
        Some(Found::Nothing) => (None, "The reviews could not be loaded".into()),
        Some(Found::OptedOut) => (None, "This user has opted out of ReviewDB".into()),
        Some(Found::Reviews { count, reviews }) if reviews.is_empty() => {
            // All of them may be by people one has blocked.
            ((count > 0).then_some(count), "No reviews".into())
        }
        Some(Found::Reviews { count, reviews }) => {
            let lines: Vec<String> = reviews.iter().take(SHOWN).map(line).collect();
            (Some(count), lines.join("\n"))
        }
    };
    Section {
        header: count.map_or("Reviews".into(), |count| format!("Reviews ({count})")),
        text,
    }
}

fn line(review: &ProfileReview) -> String {
    let author = short(&review.author, LONGEST_NAME);
    format!("{author}: {}", short(&review.text, LONGEST))
}

/// On one line, and cut.
fn short(text: &str, longest: usize) -> String {
    let words: Vec<&str> = text.split_whitespace().collect();
    let text = words.join(" ");
    match text.char_indices().nth(longest) {
        Some((end, _)) => format!("{}…", &text[..end]),
        None => text,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_first_reviews_each_on_one_line() {
        let review = |text: &str| ProfileReview {
            author: "ann".into(),
            text: text.into(),
        };
        let mut reviews = vec![review("nice\n\nperson"), review(&"ж".repeat(300))];
        reviews.extend((0..9).map(|n| review(&n.to_string())));
        let said = say(Some(Found::Reviews { count: 61, reviews }));
        assert_eq!(said.header, "Reviews (61)");
        let lines: Vec<&str> = said.text.lines().collect();
        assert_eq!(lines.len(), SHOWN);
        assert_eq!(lines[0], "ann: nice person");
        assert_eq!(lines[1], format!("ann: {}…", "ж".repeat(LONGEST)));
    }

    #[test]
    fn without_reviews_it_says_why() {
        let text = |found| say(found).text;
        let none = Found::Reviews {
            count: 0,
            reviews: Vec::new(),
        };
        assert_eq!(say(Some(none)).header, "Reviews");
        let all = [None, Some(Found::Nothing), Some(Found::OptedOut)].map(text);
        assert!(all[0].contains("Loading") && all[1].contains("could not"));
        assert!(all[2].contains("opted out"));
    }
}
