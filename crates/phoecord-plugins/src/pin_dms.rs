//! PinDMs: pinned DMs at the top of the DM list (Vencord: PinDMs).
//!
//! Adapted from Vencord `src/plugins/pinDms/index.tsx` (GPL-3.0-or-later, Copyright (c) 2022
//! Vendicated and contributors; authors Ven, Aria). Vencord keeps a list of pinned DM channels,
//! adds "Pin DM" / "Unpin DM" to a DM's context menu and draws the pinned ones in their own
//! section above the other DMs.
//!
//! Here the plugin keeps the pinned channels in [`shared_pins`] (and in its key/value store, so
//! they survive a restart; Vencord's older `pinnedDMs` setting, a list of ids, seeds it when the
//! store has none). Its "Pin DM" and "Unpin DM" entries are in Phoenix's user menu and act on the
//! DM the menu was opened in (a menu opened on a server does nothing). The loader (task 2.3.19)
//! moves the pinned DMs to the top of the list in pin order ([`order`]) and puts a pin after
//! their name. Not ported: Vencord's own section header, categories and collapsing; a pinned DM
//! the client does not list (closed) is not added, since Phoenix draws such a row empty.

use phoecord_core::{
    Event, EventKind, Host, Manifest, MenuEntry, MenuKind, Plugin, UiEvent, Val, Verdict,
};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError};

pub const PLUGIN_ID: &str = "pin_dms";
const MENU_PIN: &str = "pin_dm";
const MENU_UNPIN: &str = "unpin_dm";
/// The key/value store's key of the pinned channels, a list of ids as strings.
pub const KV_PINNED: &str = "pinned";
/// Vencord's older setting: the pinned channel ids, comma separated.
pub const SETTING_PINNED: &str = "pinnedDMs";
/// The most channels pinned.
const MAX_PINNED: usize = 100;

#[derive(Default)]
struct State {
    loaded: bool,
    ids: Vec<u64>,
    version: u64,
}

/// The pinned DM channels, in pin order.
#[derive(Default)]
pub struct Pins {
    state: Mutex<State>,
}

impl Pins {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The pinned channels, first pinned first.
    pub fn pinned(&self) -> Vec<u64> {
        self.lock().ids.clone()
    }

    pub fn is_pinned(&self, channel: u64) -> bool {
        self.lock().ids.contains(&channel)
    }

    /// Changes each time the pins do: a reader keeps what it built for one version.
    pub fn version(&self) -> u64 {
        self.lock().version
    }

    /// Takes the saved pins, the store's `pinned` (else Vencord's `pinnedDMs` setting), unless
    /// they were read already. The plugin reads them on its first event; the loader (2.3.19)
    /// also does when it puts its list hook in, since in an in-process launch `READY` goes past
    /// before the plugin sees any event. Returns whether it took them.
    pub fn load_saved(&self, kv: Option<Val>, setting: Option<Val>) -> bool {
        if self.lock().loaded {
            return false;
        }
        let ids = kv.or(setting).map(|v| ids_of(&v)).unwrap_or_default();
        self.set(ids);
        true
    }

    fn set(&self, ids: Vec<u64>) {
        let mut state = self.lock();
        state.loaded = true;
        if state.ids != ids {
            state.ids = ids;
            state.version += 1;
        }
    }
}

/// The pins of the built-in plugin, which the loader's list hook reads.
pub fn shared_pins() -> Arc<Pins> {
    static SHARED: OnceLock<Arc<Pins>> = OnceLock::new();
    SHARED.get_or_init(Arc::default).clone()
}

/// The DM list's channels `ids` with the pinned ones first, in pin order; the others keep the
/// client's order. A pinned channel the list does not hold is left out. `None` when nothing
/// moves.
pub fn order(ids: &[u64], pinned: &[u64]) -> Option<Vec<u64>> {
    let first: Vec<u64> = pinned.iter().copied().filter(|p| ids.contains(p)).collect();
    if first.is_empty() || ids.starts_with(&first) {
        return None;
    }
    let mut out = first.clone();
    out.extend(ids.iter().copied().filter(|id| !first.contains(id)));
    Some(out)
}

/// Ids out of a list of strings or numbers, or a text of ids with anything between them.
fn ids_of(v: &Val) -> Vec<u64> {
    let mut out = Vec::new();
    let mut push = |id: u64| {
        if id != 0 && !out.contains(&id) && out.len() < MAX_PINNED {
            out.push(id);
        }
    };
    match v {
        Val::List(items) => items.iter().for_each(|item| match item {
            Val::Str(s) => s.parse().into_iter().for_each(&mut push),
            Val::Int(n) => u64::try_from(*n).into_iter().for_each(&mut push),
            _ => {}
        }),
        Val::Str(s) => s
            .split(|c: char| !c.is_ascii_digit())
            .filter_map(|id| id.parse().ok())
            .for_each(push),
        _ => {}
    }
    out
}

pub struct PinDms {
    manifest: Manifest,
    pins: Arc<Pins>,
}

impl PinDms {
    pub fn new() -> PinDms {
        PinDms::with_model(shared_pins())
    }

    /// The plugin, keeping its pins in `pins`.
    pub fn with_model(pins: Arc<Pins>) -> PinDms {
        let mut m = Manifest::new(
            PLUGIN_ID,
            "PinDMs",
            env!("CARGO_PKG_VERSION"),
            "Pin DMs to the top of the DM list",
        );
        m.authors = vec!["Ven".into(), "Aria".into()];
        m.vencord = Some("PinDMs".into());
        m.menu = vec![
            MenuEntry::new(MENU_PIN, "menu-pin-dm").in_menu(MenuKind::User),
            MenuEntry::new(MENU_UNPIN, "menu-unpin-dm").in_menu(MenuKind::User),
        ];
        PinDms { manifest: m, pins }
    }

    /// Reads the pins from the store (or Vencord's setting) once.
    fn load(&self, host: &dyn Host) {
        if self.pins.lock().loaded {
            return;
        }
        self.pins
            .load_saved(host.kv_get(KV_PINNED), host.setting(SETTING_PINNED));
    }

    fn save(&self, host: &mut dyn Host, ids: Vec<u64>) {
        let list = ids.iter().map(|id| Val::Str(id.to_string())).collect();
        host.kv_set(KV_PINNED, Val::List(list));
        self.pins.set(ids);
    }
}

impl Default for PinDms {
    fn default() -> Self {
        Self::new()
    }
}

impl Plugin for PinDms {
    fn manifest(&self) -> &Manifest {
        &self.manifest
    }

    fn wants(&self, event: &EventKind) -> bool {
        match event {
            // The first event of a session: the pins are read then.
            EventKind::Dispatch { name } => *name == "READY",
            EventKind::Ui { name } => *name == "user_menu_action",
            _ => false,
        }
    }

    /// `READY` is how the pins are read at start.
    fn wants_gateway(&self) -> bool {
        true
    }

    fn on_event(&self, host: &mut dyn Host, event: Event<'_>) -> Verdict {
        self.load(host);
        let Event::Ui(UiEvent::UserMenuAction {
            entry,
            guild_id,
            channel_id,
            ..
        }) = event
        else {
            return Verdict::Pass;
        };
        if entry != MENU_PIN && entry != MENU_UNPIN {
            return Verdict::Pass;
        }
        // A DM's menu: no server, and the channel it was opened in.
        let (None, Some(channel)) = (guild_id, channel_id) else {
            let (title, body) = if entry == MENU_PIN {
                ("menu-pin-dm", "pin-dms-not-a-dm")
            } else {
                ("menu-unpin-dm", "pin-dms-not-a-dm-unpin")
            };
            let (title, body) = (host.t(title, &[]), host.t(body, &[]));
            host.notify(&title, &body);
            return Verdict::Pass;
        };
        let mut ids = self.pins.pinned();
        if entry == MENU_PIN {
            if !ids.contains(&channel) && ids.len() < MAX_PINNED {
                ids.push(channel);
            }
        } else {
            ids.retain(|&id| id != channel);
        }
        self.save(host, ids);
        Verdict::Pass
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::{Rec, j};

    #[test]
    fn pinned_dms_go_first_in_pin_order_and_the_rest_keep_theirs() {
        let ids = [1, 2, 3, 4, 5];
        assert_eq!(order(&ids, &[4, 2]), Some(vec![4, 2, 1, 3, 5]));
        // A pin the list does not hold is left out; nothing to move gives `None`.
        assert_eq!(order(&ids, &[9, 3]), Some(vec![3, 1, 2, 4, 5]));
        assert_eq!(order(&ids, &[9]), None);
        assert_eq!(order(&ids, &[]), None);
        assert_eq!(order(&ids, &[1, 2]), None, "already first");
        assert_eq!(order(&[], &[1]), None);
    }

    fn click(p: &PinDms, h: &mut Rec, entry: &str, guild: Option<u64>, channel: Option<u64>) {
        p.on_event(
            h,
            Event::Ui(UiEvent::UserMenuAction {
                entry,
                user_id: 7,
                guild_id: guild,
                channel_id: channel,
            }),
        );
    }

    #[test]
    fn the_menu_pins_and_unpins_the_dm_it_was_opened_in() {
        let pins = Arc::new(Pins::default());
        let p = PinDms::with_model(pins.clone());
        let mut h = Rec::default();
        assert!(p.wants(&EventKind::Ui {
            name: "user_menu_action"
        }));
        let v0 = pins.version();
        click(&p, &mut h, MENU_PIN, None, Some(30));
        click(&p, &mut h, MENU_PIN, None, Some(10));
        click(&p, &mut h, MENU_PIN, None, Some(30));
        assert_eq!(pins.pinned(), [30, 10]);
        assert!(pins.version() > v0);
        assert_eq!(
            h.kv_get(KV_PINNED),
            Some(j(r#"["30","10"]"#)),
            "kept for the next start"
        );
        click(&p, &mut h, MENU_UNPIN, None, Some(30));
        assert_eq!(pins.pinned(), [10]);
        assert!(pins.is_pinned(10) && !pins.is_pinned(30));
    }

    #[test]
    fn a_menu_outside_a_dm_or_of_another_plugin_changes_nothing() {
        let pins = Arc::new(Pins::default());
        let p = PinDms::with_model(pins.clone());
        let mut h = Rec::default();
        click(&p, &mut h, MENU_PIN, Some(5), Some(30));
        click(&p, &mut h, MENU_PIN, None, None);
        assert!(pins.pinned().is_empty());
        assert_eq!(h.notes.len(), 2, "told why");
        click(&p, &mut h, MENU_UNPIN, Some(5), Some(30));
        assert_eq!(
            h.notes[2].0,
            h.t("menu-unpin-dm", &[]),
            "titled by the entry clicked"
        );
        h.notes.truncate(2);
        click(&p, &mut h, "copy_user_url", None, Some(30));
        assert!(pins.pinned().is_empty());
        assert_eq!(h.notes.len(), 2);
    }

    #[test]
    fn the_pins_are_read_from_the_store_else_from_vencords_setting() {
        let ready = |p: &PinDms, h: &mut Rec| {
            let mut payload = j(r#"{"op":0,"t":"READY","d":{}}"#);
            p.on_event(
                h,
                Event::Dispatch {
                    name: "READY",
                    payload: &mut payload,
                    extra: &mut Vec::new(),
                },
            );
        };
        let pins = Arc::new(Pins::default());
        let p = PinDms::with_model(pins.clone());
        let mut h = Rec::default().with(SETTING_PINNED, Val::Str("12, 34,12".into()));
        ready(&p, &mut h);
        assert_eq!(pins.pinned(), [12, 34]);

        let pins = Arc::new(Pins::default());
        let p = PinDms::with_model(pins.clone());
        let mut h = Rec::default().with(SETTING_PINNED, Val::Str("12".into()));
        h.kv_set(KV_PINNED, j(r#"["56"]"#));
        ready(&p, &mut h);
        assert_eq!(pins.pinned(), [56], "the store wins");
    }

    #[test]
    fn saved_pins_are_taken_once_before_any_event() {
        let pins = Pins::default();
        assert!(pins.load_saved(Some(j(r#"["56","78"]"#)), Some(Val::Str("12".into()))));
        assert_eq!(pins.pinned(), [56, 78], "the store wins");
        let version = pins.version();
        assert!(!pins.load_saved(Some(j(r#"["90"]"#)), None), "read once");
        assert_eq!(pins.version(), version);

        let pins = Arc::new(Pins::default());
        assert!(pins.load_saved(None, Some(Val::Str("12".into()))));
        // The plugin's own first read then keeps them, whatever its host says.
        let p = PinDms::with_model(pins.clone());
        let mut h = Rec::default();
        h.kv_set(KV_PINNED, j(r#"["34"]"#));
        click(&p, &mut h, "copy_user_url", None, Some(30));
        assert_eq!(pins.pinned(), [12]);
    }
}
