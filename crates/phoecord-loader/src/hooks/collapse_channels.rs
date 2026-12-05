//! CollapseChannels: the channel column stays at a fixed, narrow width.
//!
//! No Vencord original in its official list; a 2.4.23 port of the reused code's plugin
//! (behaviour kept, no toolbar toggle: the reused code's own GPUI button is not copied, a
//! client restart switches it instead, like every other 2.4.23 switch). The workspace sizes the
//! channel sidebar from `SidebarResize`'s width as the server rail plus 1 px plus the channel
//! column, `column(&RootModel, &App) -> f32` returning `width - rail - 1`
//! (`phoecord_sigs::locate::channel::channel_sidebar`'s `column`, structural). That whole
//! function is replaced with one that always answers [`NARROW`], so the channel column renders
//! at that width regardless of the user's stored sidebar width; `width` itself (which the save-to-
//! settings path also calls) and `publish` (which hands other views the sidebar's total width)
//! are untouched, so nothing here is written back to `config.toml` and no other view sees a
//! narrowed total.
//!
//! Off until `[plugins.collapse_channels] enabled = true`. Read when the client starts: a change
//! needs a client restart.

use phoecord_transport::config::Config;

/// The plugin's table in `config.toml`.
pub const ID: &str = "collapse_channels";

/// Whether the user switched it on.
pub fn wanted(cfg: &Config) -> bool {
    cfg.is_enabled(ID)
}

#[cfg(all(windows, target_arch = "x86_64"))]
pub use install::prepare;

#[cfg(all(windows, target_arch = "x86_64"))]
mod install {
    use crate::hook::{HookError, HookSet};

    /// The channel column's width while collapsed: enough for the rail-width icons a narrow
    /// column still shows, not the name text.
    const NARROW: f32 = 72.0;

    /// Windows x64: `column(root: *const u8, app: *const u8) -> f32`. Win64 returns a float in
    /// `xmm0`, which a plain Rust `extern "C"` function already does.
    type ColumnFn = unsafe extern "C" fn(*const u8, *const u8) -> f32;

    /// Prepares CollapseChannels's detour over the channel column width getter at `target`.
    ///
    /// # Safety
    /// `target` must be the entry of `ChannelSidebar::column`, located by the structural
    /// locator, with enough relocatable bytes at its start.
    pub unsafe fn prepare(set: &mut HookSet, target: usize) -> Result<(), HookError> {
        // SAFETY: forwarded from the caller's contract; `narrow_column` has the signature and
        // ABI of the function it replaces and reads neither argument.
        unsafe { set.add(target as *const (), narrow_column as ColumnFn as *const ()) }.map(drop)
    }

    /// Always answers [`NARROW`]; the original is never called.
    unsafe extern "C" fn narrow_column(_root: *const u8, _app: *const u8) -> f32 {
        NARROW
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    fn config(text: &str) -> Config {
        // Tests run in parallel: each call needs its own directory.
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let dir = std::env::temp_dir().join(format!(
            "phoecord-collapse-channels-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("config.toml");
        std::fs::write(&file, text).unwrap();
        let cfg = Config::load(&file).unwrap();
        std::fs::remove_dir_all(&dir).unwrap();
        cfg
    }

    #[test]
    fn off_by_default() {
        assert!(!wanted(&Config::default()));
        assert!(!wanted(&config("")));
    }

    #[test]
    fn on_when_enabled() {
        assert!(wanted(&config(
            "[plugins.collapse_channels]\nenabled = true"
        )));
    }
}
