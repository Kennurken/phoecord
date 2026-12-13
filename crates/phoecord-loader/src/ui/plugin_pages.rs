//! The windows of the plugins whose window is a page of PhoeCord's settings section instead
//! (Experiments and BetterSessions, as Vencord keeps both in Discord's settings,
//! ImplicitRelationships, whose Friends tab has no hook on Phoenix 0.1.0.2498, and QuestMaster,
//! whose dashboard Vencord opens from its settings): the plugin
//! still builds a [`Modal`]; it is kept here and `ui::section` lays it out as the page. Opening
//! the page's row asks the plugin for it, and a button of the page answers as the modal's would.

use crate::ui::modal::Outgoing;
use phoecord_core::{CloseReason, Modal};
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, OnceLock, PoisonError};
use std::time::{Duration, Instant};

/// Experiments' plugin id.
pub const EXPERIMENTS: &str = "experiments";
/// BetterSessions' plugin id.
pub const SESSIONS: &str = "better_sessions";
/// ImplicitRelationships' plugin id.
pub const IMPLICIT: &str = "implicit_relationships";
/// QuestMaster's plugin id.
pub const QUESTS: &str = "quest_master";
/// Each page's plugin and its `MenuKind::SettingsPage` entry.
const PAGES: [(&str, &str); 4] = [
    (EXPERIMENTS, "experiments"),
    (SESSIONS, "sessions"),
    (IMPLICIT, "implicit"),
    (QUESTS, "page"),
];

/// How long a page waits for its plugin's window before it says there is no answer: longer than
/// the 15 s a Discord request may take.
pub const PATIENCE: Duration = Duration::from_secs(20);

/// The page whose window was asked for and has not come, and when it was asked.
static AWAITED: Mutex<Option<(String, Instant)>> = Mutex::new(None);

/// Sends a plugin the click that opens its page: `(plugin, entry)`.
pub type Open = Arc<dyn Fn(&'static str, &'static str) + Send + Sync>;
/// Sends plugins what the user did with their windows.
pub type Say = Arc<dyn Fn(Vec<Outgoing>) + Send + Sync>;

static HOST: OnceLock<(Open, Say)> = OnceLock::new();
static WINDOWS: Mutex<BTreeMap<String, Modal>> = Mutex::new(BTreeMap::new());

fn awaited() -> std::sync::MutexGuard<'static, Option<(String, Instant)>> {
    AWAITED.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Whether the draw should go on asking for frames: a page waits for its window. A second past
/// [`PATIENCE`], so the frame that says there is no answer is drawn too.
pub fn loading() -> bool {
    still_loading(awaited().as_ref().map(|(_, at)| at.elapsed()))
}

fn still_loading(waited: Option<Duration>) -> bool {
    waited.is_some_and(|w| w < PATIENCE + Duration::from_secs(1))
}

/// Whether `plugin`'s page has waited too long for its window.
pub fn gave_up(plugin: &str) -> bool {
    awaited()
        .as_ref()
        .is_some_and(|(id, at)| id == plugin && at.elapsed() >= PATIENCE)
}

fn windows() -> std::sync::MutexGuard<'static, BTreeMap<String, Modal>> {
    WINDOWS.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Who opens the pages and hears their buttons; the first call counts.
pub fn connect(open: Open, say: Say) {
    let _ = HOST.set((open, say));
}

/// Keeps `modal` when `plugin`'s windows are pages; whether it did.
pub fn take(plugin: &str, modal: &Modal) -> bool {
    let page = PAGES.iter().any(|(id, _)| *id == plugin);
    if page {
        awaited().take_if(|(id, _)| id == plugin);
        windows().insert(plugin.to_string(), modal.clone());
    }
    page
}

/// The plugin closed its window; whether a page had one.
pub fn drop_window(plugin: &str) -> bool {
    windows().remove(plugin).is_some()
}

/// The window `plugin`'s page shows.
pub fn window(plugin: &str) -> Option<Modal> {
    windows().get(plugin).cloned()
}

/// A row of the settings sidebar was clicked: `plugin` is its page's, if it is a plugin's. The
/// windows of the pages left are closed (BetterSessions then counts its sessions as seen), and
/// the opened page's is asked for. Whether one was asked for.
pub fn selected(plugin: Option<&str>) -> bool {
    let Some((open, say)) = HOST.get() else {
        return false;
    };
    let mut closed = Vec::new();
    windows().retain(|id, modal| {
        let keep = Some(id.as_str()) == plugin;
        if !keep {
            closed.push(Outgoing::Closed {
                plugin: id.clone(),
                modal: modal.id.clone(),
                reason: CloseReason::Button,
            });
        }
        keep
    });
    if !closed.is_empty() {
        say(closed);
    }
    let asked = PAGES.iter().find(|(id, _)| Some(*id) == plugin);
    // A window already there is shown while the new one comes.
    *awaited() = asked
        .filter(|(id, _)| !windows().contains_key(*id))
        .map(|(id, _)| (id.to_string(), Instant::now()));
    match asked {
        Some(&(id, entry)) => {
            open(id, entry);
            true
        }
        None => false,
    }
}

/// What the plugin hears for the button `action` of its window with `fields` filled in.
fn said(plugin: &str, modal: &str, action: &str, fields: Vec<(String, String)>) -> Vec<Outgoing> {
    let mut out: Vec<Outgoing> = fields
        .into_iter()
        .map(|(field, value)| Outgoing::Field {
            plugin: plugin.to_string(),
            modal: modal.to_string(),
            field,
            value,
        })
        .collect();
    out.push(Outgoing::Action {
        plugin: plugin.to_string(),
        modal: modal.to_string(),
        action: action.to_string(),
    });
    out
}

/// A button of `plugin`'s page was clicked; whether the plugin was told.
pub fn press(plugin: &str, action: &str, fields: Vec<(String, String)>) -> bool {
    let (Some((_, say)), Some(modal)) = (HOST.get(), window(plugin)) else {
        return false;
    };
    say(said(plugin, &modal.id, action, fields));
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_pages_plugins_windows_are_kept() {
        let modal = Modal::new("sessions", "Sessions");
        assert!(!take("custom_rpc", &modal));
        assert!(take(SESSIONS, &modal));
        assert_eq!(window(SESSIONS), Some(modal));
        assert!(drop_window(SESSIONS));
        assert_eq!(window(SESSIONS), None);
    }

    #[test]
    fn a_page_stops_waiting() {
        assert!(!still_loading(None));
        assert!(still_loading(Some(Duration::ZERO)));
        assert!(still_loading(Some(PATIENCE)));
        assert!(!still_loading(Some(PATIENCE * 2)));
        assert!(!gave_up(EXPERIMENTS));
    }

    #[test]
    fn a_button_says_the_fields_first() {
        let out = said(
            EXPERIMENTS,
            "w",
            "search",
            vec![("filter".into(), "x".into())],
        );
        assert!(matches!(&out[0], Outgoing::Field { field, value, .. }
            if field == "filter" && value == "x"));
        assert!(matches!(&out[1], Outgoing::Action { action, .. } if action == "search"));
    }
}
