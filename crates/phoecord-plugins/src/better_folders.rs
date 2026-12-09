//! BetterFolders: server folders kept apart from the loose servers (Vencord: BetterFolders).
//!
//! Adapted from Vencord `src/plugins/betterFolders/index.tsx` (GPL-3.0-or-later, Copyright (c)
//! 2022 Vendicated and contributors; authors juby, AutumnVN, Nuckyz). Vencord shows the servers
//! of open folders in a second sidebar of their own, beside the server list.
//!
//! Phoenix draws one rail and PhoeCord cannot add a second one, so the part kept is the folders
//! set apart: the loader (task 2.3.19) shows every folder at the top of the rail, above the loose
//! servers, each keeping its place among the folders, its servers and whether it is open
//! ([`order`]). The servers' own order is not changed. Not ported: the second sidebar, closing
//! the other folders when one opens, and the rest of Vencord's settings, which act on that
//! sidebar. No settings.
//!
//! **The order the client keeps, and the one the account keeps (P.5).** The rail is drawn from
//! the server folders of the account's settings (`PreloadedUserSettings.guild_folders`, field
//! 14: a list of `GuildFolder`s, a loose server being one without an `id`). The plugin puts the
//! folders first in the settings the client is given ([`folders_first`]: `READY`, the
//! `/users/@me/settings-proto/1` answers, `USER_SETTINGS_PROTO_UPDATE`), so the order the
//! client keeps is the one it shows, and a drag moves what the user sees. When the client saves
//! its folders (`PATCH /users/@me/settings-proto/1`), the account gets back its own mix of
//! folders and loose servers ([`restore`]): the folders, then the servers, in the client's new
//! order, each put into the places that kind had in the account's last order; what does not fit
//! goes at the end. So the order of the account, which other clients show, is not changed by the
//! plugin, only by what the user moved. Field numbers as published in dolfies/discord-protos
//! (MIT); settings that do not parse are left as they are. This works without the loader's rail
//! hook too (on a build where it is not located).

use crate::state::{dispatch_data_mut, is_one_of};
use crate::volume_booster::{base64, proto};
use phoecord_core::{Event, EventKind, Host, Manifest, Plugin, Val, Verdict};
use std::sync::{Mutex, PoisonError};

const PLUGIN_ID: &str = "better_folders";
const ROUTE: &str = "/users/@me/settings-proto/1";
const EVENTS: &[&str] = &["READY", "USER_SETTINGS_PROTO_UPDATE"];
/// `PreloadedUserSettings.guild_folders`, `GuildFolders.folders`, `GuildFolder.id`.
const GUILD_FOLDERS: u64 = 14;
const FOLDERS: u64 = 1;
const FOLDER_ID: u64 = 2;

/// What one rail entry is, as far as the order goes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Entry {
    Folder,
    Server,
}

/// The rail's entries in their new order, as indexes into `entries`: folders first, each group
/// in the client's order. `None` when nothing moves.
pub fn order(entries: &[Entry]) -> Option<Vec<usize>> {
    let folders = (0..entries.len()).filter(|&i| entries[i] == Entry::Folder);
    let servers = (0..entries.len()).filter(|&i| entries[i] != Entry::Folder);
    let out: Vec<usize> = folders.chain(servers).collect();
    (out.iter().enumerate().any(|(i, &j)| i != j)).then_some(out)
}

/// What one `GuildFolder` is: a folder has an `id`, a loose server has none.
fn kind(folder: &[u8]) -> Option<Entry> {
    let has_id = proto::fields(folder)?.iter().any(|f| f.number == FOLDER_ID);
    Some(if has_id { Entry::Folder } else { Entry::Server })
}

/// `GuildFolders` with its folders as `arrange` puts them (given their kinds); the
/// other fields stay where they were. `None` if it does not parse.
fn rearrange(
    folders_msg: &[u8],
    arrange: &mut dyn FnMut(&[Entry]) -> Vec<usize>,
) -> Option<Vec<u8>> {
    let parts = proto::fields(folders_msg)?;
    let items: Vec<&[u8]> = parts
        .iter()
        .filter(|f| f.number == FOLDERS && f.wire == proto::LEN)
        .map(|f| f.data)
        .collect();
    let kinds = items.iter().map(|f| kind(f)).collect::<Option<Vec<_>>>()?;
    let new = arrange(&kinds);
    if new.iter().copied().eq(0..items.len()) {
        return Some(folders_msg.to_vec());
    }
    let mut out = Vec::with_capacity(folders_msg.len());
    let mut next = new.into_iter();
    let mut placed = false;
    for f in &parts {
        if f.number == FOLDERS && f.wire == proto::LEN {
            // The folders go where the first one was, together.
            if !placed {
                for i in next.by_ref() {
                    proto::put_message(&mut out, FOLDERS, items[i]);
                }
                placed = true;
            }
        } else {
            out.extend_from_slice(f.raw);
        }
    }
    Some(out)
}

/// The account's order put back: the client's folders and servers, each kind in the client's
/// order, into the places that kind had in `account` (the kinds of the account's last order);
/// what does not fit at the end, folders first. As indexes into `client`.
pub fn restore(account: &[Entry], client: &[Entry]) -> Vec<usize> {
    let mut folders = (0..client.len()).filter(|&i| client[i] == Entry::Folder);
    let mut servers = (0..client.len()).filter(|&i| client[i] == Entry::Server);
    let mut out: Vec<usize> = account
        .iter()
        .filter_map(|k| match k {
            Entry::Folder => folders.next(),
            Entry::Server => servers.next(),
        })
        .collect();
    out.extend(folders);
    out.extend(servers);
    out
}

/// `settings` (`PreloadedUserSettings`) with the folders first; the kinds of the order it had,
/// when it has folders. `None` if it does not parse.
pub fn folders_first(settings: &[u8]) -> Option<(Vec<u8>, Option<Vec<Entry>>)> {
    let mut seen = None;
    let out = proto::map_messages(settings, |n| n == GUILD_FOLDERS, &mut |_, gf| {
        rearrange(gf, &mut |kinds| {
            seen = Some(kinds.to_vec());
            order(kinds).unwrap_or_else(|| (0..kinds.len()).collect())
        })
    })?;
    Some((out, seen))
}

/// `settings` with the account's mix of folders and servers put back ([`restore`]).
pub fn account_order(settings: &[u8], account: &[Entry]) -> Option<Vec<u8>> {
    proto::map_messages(settings, |n| n == GUILD_FOLDERS, &mut |_, gf| {
        rearrange(gf, &mut |kinds| restore(account, kinds))
    })
}

pub struct BetterFolders {
    manifest: Manifest,
    /// The kinds of the account's last order, as the plugin last saw it come in.
    account: Mutex<Option<Vec<Entry>>>,
}

impl BetterFolders {
    pub fn new() -> BetterFolders {
        let mut m = Manifest::new(
            PLUGIN_ID,
            "BetterFolders",
            env!("CARGO_PKG_VERSION"),
            "Server folders at the top of the server list",
        );
        m.authors = vec!["juby".into(), "AutumnVN".into(), "Nuckyz".into()];
        m.vencord = Some("BetterFolders".into());
        BetterFolders {
            manifest: m,
            account: Mutex::new(None),
        }
    }

    fn account(&self) -> std::sync::MutexGuard<'_, Option<Vec<Entry>>> {
        self.account.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The base64 settings in `value` given to the client: folders first. Whether it changed.
    fn coming_in(&self, value: &mut Val) -> bool {
        let Some(settings) = value.as_str().and_then(base64::decode) else {
            return false;
        };
        let Some((new, seen)) = folders_first(&settings) else {
            return false;
        };
        if let Some(kinds) = seen {
            *self.account() = Some(kinds);
        }
        if new == settings {
            return false;
        }
        *value = Val::Str(base64::encode(&new));
        true
    }

    /// The base64 settings in `value` the client sends: the account's order put back.
    fn going_out(&self, value: &mut Val) -> bool {
        let Some(account) = self.account().clone() else {
            return false;
        };
        let Some(settings) = value.as_str().and_then(base64::decode) else {
            return false;
        };
        let Some(new) = account_order(&settings, &account) else {
            return false;
        };
        if new == settings {
            return false;
        }
        *value = Val::Str(base64::encode(&new));
        true
    }
}

fn verdict(changed: bool) -> Verdict {
    if changed {
        Verdict::Changed
    } else {
        Verdict::Pass
    }
}

impl Default for BetterFolders {
    fn default() -> Self {
        Self::new()
    }
}

impl Plugin for BetterFolders {
    fn manifest(&self) -> &Manifest {
        &self.manifest
    }

    fn wants(&self, event: &EventKind) -> bool {
        match event {
            EventKind::RestRequest { method, route } => *method == "PATCH" && *route == ROUTE,
            EventKind::RestResponse { method, route } => {
                matches!(*method, "GET" | "PATCH") && *route == ROUTE
            }
            EventKind::Dispatch { name } => is_one_of(name, EVENTS),
            _ => false,
        }
    }

    fn wants_gateway(&self) -> bool {
        true
    }

    fn on_event(&self, _: &mut dyn Host, event: Event<'_>) -> Verdict {
        match event {
            Event::RestRequest {
                method: "PATCH",
                route: ROUTE,
                body: Some(body),
            } => verdict(body.get_mut("settings").is_some_and(|s| self.going_out(s))),
            Event::RestResponse {
                method: "GET" | "PATCH",
                route: ROUTE,
                status: 200..=299,
                body,
            } => verdict(body.get_mut("settings").is_some_and(|s| self.coming_in(s))),
            Event::Dispatch { name, payload, .. } => {
                let data = dispatch_data_mut(payload);
                let settings = match name {
                    "READY" => data.get_mut("user_settings_proto"),
                    // Type 1 is `PreloadedUserSettings`.
                    "USER_SETTINGS_PROTO_UPDATE" => data
                        .get_mut("settings")
                        .filter(|s| s.get("type").and_then(Val::as_i64) == Some(1))
                        .and_then(|s| s.get_mut("proto")),
                    _ => None,
                };
                verdict(settings.is_some_and(|s| self.coming_in(s)))
            }
            _ => Verdict::Pass,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use Entry::{Folder as F, Server as S};

    #[test]
    fn folders_go_first_and_each_group_keeps_its_order() {
        assert_eq!(order(&[S, F, S, F]), Some(vec![1, 3, 0, 2]));
        assert_eq!(order(&[F, S, S]), None, "already first");
        assert_eq!(order(&[S, S]), None);
        assert_eq!(order(&[]), None);
    }

    /// A loose server: a `GuildFolder` with one guild and no id.
    fn server(guild: u64) -> Vec<u8> {
        let mut ids = Vec::new();
        ids.extend_from_slice(&guild.to_le_bytes());
        let mut out = Vec::new();
        proto::put_message(&mut out, 1, &ids);
        out
    }

    /// A folder: guilds, and an `Int64Value` id.
    fn folder(id: u8, guilds: &[u64]) -> Vec<u8> {
        let ids: Vec<u8> = guilds.iter().flat_map(|g| g.to_le_bytes()).collect();
        let mut out = Vec::new();
        proto::put_message(&mut out, 1, &ids);
        proto::put_message(&mut out, 2, &[0x08, id]);
        out
    }

    /// `PreloadedUserSettings` with another field, then `guild_folders` holding `items` and a
    /// `guild_positions`.
    fn settings(items: &[&[u8]]) -> Vec<u8> {
        let mut gf = Vec::new();
        for item in items {
            proto::put_message(&mut gf, 1, item);
        }
        proto::put_message(&mut gf, 2, &7u64.to_le_bytes());
        let mut out = Vec::new();
        proto::put_message(&mut out, 13, &[0x08, 0x01]);
        proto::put_message(&mut out, 14, &gf);
        out
    }

    #[test]
    fn the_account_gets_its_own_mix_back_with_what_the_user_moved() {
        assert_eq!(restore(&[S, F, S, F], &[F, F, S, S]), [2, 0, 3, 1]);
        // A new folder (two servers fewer, one folder more): what does not fit goes last.
        assert_eq!(restore(&[S, F, S, S], &[F, F, S]), [2, 0, 1]);
        assert_eq!(restore(&[], &[S, F]), [1, 0]);
    }

    #[test]
    fn the_client_gets_folders_first_and_the_account_its_order_back() {
        let (s1, s2, f1, f2) = (
            server(11),
            server(12),
            folder(1, &[21, 22]),
            folder(2, &[23]),
        );
        let account = settings(&[&s1, &f1, &s2, &f2]);
        let (shown, kinds) = folders_first(&account).unwrap();
        assert_eq!(shown, settings(&[&f1, &f2, &s1, &s2]));
        assert_eq!(kinds.as_deref(), Some(&[S, F, S, F][..]));
        // Saved unchanged: the account's own order, byte for byte.
        assert_eq!(account_order(&shown, &[S, F, S, F]).unwrap(), account);
        // The user dragged folder 2 above folder 1 and server 12 above server 11.
        let moved = settings(&[&f2, &f1, &s2, &s1]);
        assert_eq!(
            account_order(&moved, &[S, F, S, F]).unwrap(),
            settings(&[&s2, &f2, &s1, &f1])
        );
        // Settings with no folders, or that do not parse, are left as they are.
        let plain = {
            let mut out = Vec::new();
            proto::put_message(&mut out, 13, &[0x08, 0x01]);
            out
        };
        assert_eq!(folders_first(&plain), Some((plain.clone(), None)));
        assert_eq!(folders_first(&[0xff]), None);
    }

    #[test]
    fn ready_and_the_settings_patch_are_rewritten() {
        let p = BetterFolders::new();
        let (s1, f1) = (server(11), folder(1, &[21]));
        let account = settings(&[&s1, &f1]);
        // Nothing seen yet: the client's PATCH is sent as it is.
        let mut body = Val::map();
        body.set("settings", Val::Str(base64::encode(&settings(&[&f1, &s1]))));
        let mut h = crate::testutil::Rec::default();
        assert!(p.wants(&EventKind::RestRequest {
            method: "PATCH",
            route: ROUTE
        }));
        let patch = |p: &BetterFolders, h: &mut crate::testutil::Rec, body: &mut Val| {
            p.on_event(
                h,
                Event::RestRequest {
                    method: "PATCH",
                    route: ROUTE,
                    body: Some(body),
                },
            )
        };
        assert_eq!(patch(&p, &mut h, &mut body), Verdict::Pass);
        // READY: folders first for the client.
        let mut ready = Val::map();
        let mut d = Val::map();
        d.set("user_settings_proto", Val::Str(base64::encode(&account)));
        ready.set("d", d);
        assert!(p.wants(&EventKind::Dispatch { name: "READY" }));
        let v = p.on_event(
            &mut h,
            Event::Dispatch {
                name: "READY",
                payload: &mut ready,
                extra: &mut Vec::new(),
            },
        );
        assert_eq!(v, Verdict::Changed);
        assert_eq!(
            ready.str_at(&["d", "user_settings_proto"]),
            Some(base64::encode(&settings(&[&f1, &s1])).as_str())
        );
        // The PATCH now gets the account's order back.
        assert_eq!(patch(&p, &mut h, &mut body), Verdict::Changed);
        assert_eq!(
            body.str_at(&["settings"]),
            Some(base64::encode(&account).as_str())
        );
    }
}
