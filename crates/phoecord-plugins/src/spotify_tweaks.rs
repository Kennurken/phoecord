//! SpotifyTweaks: Spotify keeps playing while you talk in voice, and your activity keeps showing
//! what you listen to while you are idle.
//!
//! No Vencord original in its official list; a 2.4.23 port of the reused code's plugin (behaviour
//! and setting keys kept). Phoenix pauses Spotify after 30 s of talking in voice, and its presence
//! builder drops the Spotify activity once you go idle. Both are changed in the client's code by
//! the loader, one instruction each, found by the structural locators
//! (`phoecord_loader::hooks::tweaks`); this plugin is the switch and its settings, and reacts to
//! no traffic.
//!
//! Settings (`[plugins.spotify_tweaks]`, off by default): `keepPlayingInVoice` (`true`),
//! `keepActivityWhenIdle` (`true`). Read when the client starts: a change needs a client restart.

use phoecord_core::{Event, EventKind, Host, Manifest, Plugin, Verdict};

const PLUGIN_ID: &str = "spotify_tweaks";

pub struct SpotifyTweaks {
    manifest: Manifest,
}

impl SpotifyTweaks {
    pub fn new() -> SpotifyTweaks {
        let mut m = Manifest::new(
            PLUGIN_ID,
            "SpotifyTweaks",
            env!("CARGO_PKG_VERSION"),
            "Keeps Spotify playing while you talk in voice and keeps its activity while you are idle (Phoenix)",
        );
        m.authors = vec!["Cheterin Group".into()];
        SpotifyTweaks { manifest: m }
    }
}

impl Default for SpotifyTweaks {
    fn default() -> Self {
        Self::new()
    }
}

impl Plugin for SpotifyTweaks {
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
        let p = SpotifyTweaks::new();
        assert_eq!(p.manifest().id, PLUGIN_ID);
        assert!(!p.wants(&EventKind::Dispatch { name: "READY" }));
    }
}
