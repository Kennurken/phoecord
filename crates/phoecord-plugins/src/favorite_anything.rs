//! FavoriteAnything: favorite a channel, server or user from its menu; `/phoecord favorites`
//! lists them.
//!
//! No Vencord original in its official list; PhoeCord's own plugin, written for 2.4.23. "Toggle
//! Favorite" in the channel, server and user context menus (2.3.11) adds or removes the clicked
//! channel, server or user from one list, kept in [`Host::kv_get`]/[`Host::kv_set`] as
//! `"kind:id"` strings so it survives a restart. `/phoecord favorites` answers with the list, each
//! entry a mention Discord renders on its own (`<#channel>`, `<@user>`); a favorited server's name
//! is fetched once per listing (`GET /guilds/{id}`), falling back to its id when that fails (a
//! left server, or no access).
//!
//! Not ported: a message's own menu (there is no stable "favorite this message" semantics without
//! the reused plugin's own UI, which PhoeCord does not copy) and a star shown on the channel list
//! itself, which needs a client render hook past this task's scope.
//!
//! No settings (`[plugins.favorite_anything]`, off by default).

use crate::commands::{Args, FnCmd, Subcommand};
use phoecord_core::plugin::HostResponse;
use phoecord_core::{
    Event, EventKind, Host, Manifest, MenuEntry, MenuKind, Plugin, UiEvent, Val, Verdict,
};

const PLUGIN_ID: &str = "favorite_anything";
const MENU: &str = "toggle_favorite";
const KV_KEY: &str = "favorites";
const CHANNEL: &str = "channel";
const SERVER: &str = "server";
const USER: &str = "user";

pub struct FavoriteAnything {
    manifest: Manifest,
}

impl FavoriteAnything {
    pub fn new() -> FavoriteAnything {
        FavoriteAnything {
            manifest: {
                let mut m = Manifest::new(
                    PLUGIN_ID,
                    "FavoriteAnything",
                    env!("CARGO_PKG_VERSION"),
                    "Favorite a channel, server or user from its menu",
                );
                m.authors = vec!["Cheterin Group".into()];
                m.menu = vec![
                    MenuEntry::new(MENU, "menu-toggle-favorite")
                        .with_icon("Star")
                        .in_menu(MenuKind::Channel),
                    MenuEntry::new(MENU, "menu-toggle-favorite")
                        .with_icon("Star")
                        .in_menu(MenuKind::Server),
                    MenuEntry::new(MENU, "menu-toggle-favorite")
                        .with_icon("Star")
                        .in_menu(MenuKind::User),
                ];
                m
            },
        }
    }

    /// `/phoecord favorites`. Register it with `Commands::with`.
    pub fn command(&self) -> Box<dyn Subcommand> {
        FnCmd::new(
            PLUGIN_ID,
            "favorites",
            "List your favorited channels, servers and users",
            |host: &mut dyn Host, _: &Args| report(host),
        )
        .boxed()
    }

    fn toggle(&self, host: &mut dyn Host, kind: &str, id: u64) {
        let mut list = load(host);
        let entry = (kind.to_owned(), id);
        let added = if let Some(at) = list.iter().position(|e| *e == entry) {
            list.remove(at);
            false
        } else {
            list.push(entry);
            true
        };
        save(host, &list);
        let title = host.t("favorite_anything-title", &[]);
        let key = if added {
            "favorite_anything-added"
        } else {
            "favorite_anything-removed"
        };
        let text = host.t(key, &[("kind", kind), ("id", &id.to_string())]);
        host.notify(&title, &text);
    }
}

impl Default for FavoriteAnything {
    fn default() -> Self {
        Self::new()
    }
}

/// The favorited `(kind, id)` pairs, from `"kind:id"` strings; a line that does not parse is
/// dropped (an older or hand-edited store).
fn load(host: &dyn Host) -> Vec<(String, u64)> {
    host.kv_get(KV_KEY)
        .map(|v| {
            v.as_list()
                .iter()
                .filter_map(|v| v.as_str())
                .filter_map(|s| s.split_once(':'))
                .filter_map(|(kind, id)| Some((kind.to_owned(), id.parse().ok()?)))
                .collect()
        })
        .unwrap_or_default()
}

fn save(host: &mut dyn Host, list: &[(String, u64)]) {
    let val = Val::List(
        list.iter()
            .map(|(kind, id)| Val::Str(format!("{kind}:{id}")))
            .collect(),
    );
    host.kv_set(KV_KEY, val);
}

/// A server's name, or its id when the lookup fails (left it, or no access).
fn guild_name(host: &mut dyn Host, id: u64) -> String {
    let route = format!("/guilds/{id}");
    match host.rest("GET", &route, None) {
        Ok(HostResponse {
            status: 200..=299,
            body: Some(body),
            ..
        }) => body
            .get("name")
            .and_then(Val::as_str)
            .map(str::to_owned)
            .unwrap_or_else(|| id.to_string()),
        _ => id.to_string(),
    }
}

fn report(host: &mut dyn Host) -> String {
    let list = load(host);
    if list.is_empty() {
        return host.t("favorite_anything-empty", &[]);
    }
    let mut out = format!("**{}**", host.t("favorite_anything-header", &[]));
    for (kind, id) in list {
        let line = match kind.as_str() {
            CHANNEL => format!("<#{id}>"),
            USER => format!("<@{id}>"),
            SERVER => guild_name(host, id),
            _ => id.to_string(),
        };
        out.push_str(&format!("\n- {line}"));
    }
    out
}

impl Plugin for FavoriteAnything {
    fn manifest(&self) -> &Manifest {
        &self.manifest
    }

    fn wants(&self, event: &EventKind) -> bool {
        matches!(
            event,
            EventKind::Ui {
                name: "channel_menu_action" | "server_menu_action" | "user_menu_action"
            }
        )
    }

    fn on_event(&self, host: &mut dyn Host, event: Event<'_>) -> Verdict {
        match event {
            Event::Ui(UiEvent::ChannelMenuAction {
                entry: MENU,
                channel_id,
                ..
            }) => self.toggle(host, CHANNEL, channel_id),
            Event::Ui(UiEvent::ServerMenuAction {
                entry: MENU,
                guild_id,
            }) => self.toggle(host, SERVER, guild_id),
            Event::Ui(UiEvent::UserMenuAction {
                entry: MENU,
                user_id,
                ..
            }) => self.toggle(host, USER, user_id),
            _ => {}
        }
        Verdict::Pass
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::Rec;

    fn click_channel(p: &FavoriteAnything, h: &mut Rec, id: u64) {
        p.on_event(
            h,
            Event::Ui(UiEvent::ChannelMenuAction {
                entry: MENU,
                channel_id: id,
                guild_id: None,
            }),
        );
    }

    #[test]
    fn toggles_add_then_remove() {
        let p = FavoriteAnything::new();
        let mut h = Rec::default();
        click_channel(&p, &mut h, 42);
        assert_eq!(load(&h), [(CHANNEL.to_owned(), 42)]);
        assert!(h.notes[0].1.contains("42"), "{:?}", h.notes);
        click_channel(&p, &mut h, 42);
        assert!(load(&h).is_empty());
    }

    #[test]
    fn report_lists_mentions_and_empty_message() {
        let p = FavoriteAnything::new();
        let mut h = Rec::default();
        assert_eq!(report(&mut h), h.t("favorite_anything-empty", &[]));
        click_channel(&p, &mut h, 7);
        p.on_event(
            &mut h,
            Event::Ui(UiEvent::UserMenuAction {
                entry: MENU,
                user_id: 9,
                guild_id: None,
                channel_id: None,
            }),
        );
        let text = report(&mut h);
        assert!(text.contains("<#7>"), "{text}");
        assert!(text.contains("<@9>"), "{text}");
    }

    #[test]
    fn wants_only_the_three_menu_events() {
        let p = FavoriteAnything::new();
        assert!(p.wants(&EventKind::Ui {
            name: "channel_menu_action"
        }));
        assert!(p.wants(&EventKind::Ui {
            name: "server_menu_action"
        }));
        assert!(p.wants(&EventKind::Ui {
            name: "user_menu_action"
        }));
        assert!(!p.wants(&EventKind::Ui {
            name: "menu_action"
        }));
        assert!(!p.wants(&EventKind::Dispatch { name: "READY" }));
    }
}
