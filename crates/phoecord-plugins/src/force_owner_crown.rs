//! ForceOwnerCrown: the owner's crown in the member list on every server (Vencord:
//! ForceOwnerCrown).
//!
//! Adapted from Vencord `src/plugins/forceOwnerCrown/index.ts` (GPL-3.0-or-later, Copyright (c)
//! 2022 Vendicated and contributors; authors D3SOX, Nickyux). Discord leaves the crown off the
//! owner's name on large servers; Vencord always shows it.
//!
//! Here the plugin feeds [`shared_names`] (who owns which server, from the gateway); [`crown`]
//! says whether a name gets the crown. The loader draws it on the member list's rows (task
//! 2.3.13), whose server is the one the client's server list has open (the loader's
//! `hooks::open_server`); while that is not known no crown is drawn. No settings. Traffic is
//! never changed.

use crate::names::{Names, Place, shared_names};
use phoecord_core::{Event, EventKind, Host, Manifest, Plugin, Verdict};
use std::sync::Arc;

const PLUGIN_ID: &str = "force_owner_crown";

/// Whether `user`'s name at `place` on server `guild` gets the owner's crown: in the member list,
/// for the server's owner.
pub fn crown(names: &Names, place: Place, guild: Option<u64>, user: u64) -> bool {
    place == Place::MemberList && guild.is_some_and(|g| names.is_owner(g, user))
}

pub struct ForceOwnerCrown {
    manifest: Manifest,
    names: Arc<Names>,
}

impl ForceOwnerCrown {
    pub fn new() -> ForceOwnerCrown {
        ForceOwnerCrown::with_model(shared_names())
    }

    /// The plugin, keeping what it learns in `names`.
    pub fn with_model(names: Arc<Names>) -> ForceOwnerCrown {
        let mut m = Manifest::new(
            PLUGIN_ID,
            "ForceOwnerCrown",
            env!("CARGO_PKG_VERSION"),
            "The owner's crown in the member list on every server",
        );
        m.authors = vec!["D3SOX".into(), "Nickyux".into()];
        m.vencord = Some("ForceOwnerCrown".into());
        ForceOwnerCrown { manifest: m, names }
    }
}

impl Default for ForceOwnerCrown {
    fn default() -> Self {
        Self::new()
    }
}

impl Plugin for ForceOwnerCrown {
    fn manifest(&self) -> &Manifest {
        &self.manifest
    }

    fn wants(&self, event: &EventKind) -> bool {
        match event {
            EventKind::Dispatch { name } => crate::state::is_one_of(name, crate::names::EVENTS),
            _ => false,
        }
    }

    /// The names come from the gateway: without this the loader never decodes it and the
    /// model stays empty.
    fn wants_gateway(&self) -> bool {
        true
    }

    fn on_event(&self, _host: &mut dyn Host, event: Event<'_>) -> Verdict {
        if let Event::Dispatch { name, payload, .. } = event {
            self.names.observe(name, payload);
        }
        Verdict::Pass
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::j;

    #[test]
    fn the_owner_gets_the_crown_in_the_member_list_only() {
        let names = Names::default();
        names.observe(
            "GUILD_CREATE",
            &j(r#"{"id":"10","owner_id":"20","roles":[]}"#),
        );
        assert!(crown(&names, Place::MemberList, Some(10), 20));
        assert!(!crown(&names, Place::MemberList, Some(10), 21));
        assert!(!crown(&names, Place::Chat, Some(10), 20));
        assert!(!crown(&names, Place::MemberList, None, 20));
    }

    #[test]
    fn the_member_lists_server_is_not_guessed_from_what_the_client_sends() {
        // Discord 2.0.x subscribes several servers at once and asks for nothing when a cached
        // server is opened again: the requests it sends say nothing reliable about the list shown.
        let plugin = ForceOwnerCrown::with_model(Arc::new(Names::default()));
        assert!(!plugin.wants(&EventKind::Send { op: 14 }));
        assert!(!plugin.wants(&EventKind::Send { op: 37 }));
        assert!(plugin.wants(&EventKind::Dispatch {
            name: "GUILD_CREATE"
        }));
    }
}
