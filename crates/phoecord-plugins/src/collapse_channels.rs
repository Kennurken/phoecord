//! CollapseChannels: the channel column stays at a fixed, narrow width.
//!
//! No Vencord original in its official list; a 2.4.23 port of the reused code's plugin
//! (behaviour kept, no in-app toggle button: the reused code's own GPUI button is not copied,
//! a client restart switches it instead). Found by the structural locators
//! (`phoecord_loader::hooks::collapse_channels`): the channel column's width function is
//! replaced as a whole. This plugin is the switch, and reacts to no traffic.
//!
//! No settings (`[plugins.collapse_channels]`, off by default). Read when the client starts:
//! turning it on or off needs a client restart.

use phoecord_core::{Event, EventKind, Host, Manifest, Plugin, Verdict};

const PLUGIN_ID: &str = "collapse_channels";

pub struct CollapseChannels {
    manifest: Manifest,
}

impl CollapseChannels {
    pub fn new() -> CollapseChannels {
        let mut m = Manifest::new(
            PLUGIN_ID,
            "CollapseChannels",
            env!("CARGO_PKG_VERSION"),
            "Keeps the channel column at a fixed, narrow width (Phoenix)",
        );
        m.authors = vec!["Cheterin Group".into()];
        CollapseChannels { manifest: m }
    }
}

impl Default for CollapseChannels {
    fn default() -> Self {
        Self::new()
    }
}

impl Plugin for CollapseChannels {
    fn manifest(&self) -> &Manifest {
        &self.manifest
    }

    /// The loader patches the client; nothing in the traffic changes.
    fn wants(&self, _: &EventKind) -> bool {
        false
    }

    fn on_event(&self, _: &mut dyn Host, _: Event<'_>) -> Verdict {
        Verdict::Pass
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_is_a_switch_only() {
        let p = CollapseChannels::new();
        assert_eq!(p.manifest().id, PLUGIN_ID);
        assert!(!p.wants(&EventKind::Dispatch { name: "READY" }));
    }
}
