//! SendAndForget: forwarding a message to one channel or DM leaves you where you are.
//!
//! No Vencord original in its official list; a 2.4.23 port of the reused code's plugin (behaviour
//! kept). After a forward to exactly one channel, Phoenix's forward dialog opens that channel; a
//! forward to several leaves the current one open. The loader makes the function that switches
//! channel after a forward return at once, one instruction found by the structural locators
//! (`phoecord_loader::hooks::tweaks`); this plugin is the switch, and reacts to no traffic.
//!
//! No settings (`[plugins.send_and_forget]`, off by default). Read when the client starts: turning
//! it on or off needs a client restart.

use phoecord_core::{Event, EventKind, Host, Manifest, Plugin, Verdict};

const PLUGIN_ID: &str = "send_and_forget";

pub struct SendAndForget {
    manifest: Manifest,
}

impl SendAndForget {
    pub fn new() -> SendAndForget {
        let mut m = Manifest::new(
            PLUGIN_ID,
            "SendAndForget",
            env!("CARGO_PKG_VERSION"),
            "Stays in the current channel after forwarding a message to one channel or DM (Phoenix)",
        );
        m.authors = vec!["Cheterin Group".into()];
        SendAndForget { manifest: m }
    }
}

impl Default for SendAndForget {
    fn default() -> Self {
        Self::new()
    }
}

impl Plugin for SendAndForget {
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
        let p = SendAndForget::new();
        assert_eq!(p.manifest().id, PLUGIN_ID);
        assert!(!p.wants(&EventKind::Dispatch { name: "READY" }));
    }
}
