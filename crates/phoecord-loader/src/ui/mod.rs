//! UI hooks inside Phoenix (Phase 2, stage 2.3): the pure parts, tested on plain data.
//!
//! `account` (2.3.17) picks the plugin switches `hooks::account` puts on the account panel.
//! `context_menu` (2.3.5, 2.3.11) is wired into a live hook (`hooks::context_menu`).
//! `toolbox` (2.3.23) is what `hooks::toolbox` pins over the title bar.
//! `message_logger` (2.3.4) is what a message row shows for a logged message; its hook is
//! `hooks::message_row`.
//! `overlay` (2.3.21) is the content of PhoeCord's overlay over the whole client (toasts and
//! notices); its hook (`hooks::overlay`) writes the cards' text after the root view's element.
//! `settings` (2.3.3) is the PhoeCord settings tab as plain data: the page, its controls and the
//! edits written to `config.toml`. `settings_view` flattens it into the lines of text and the
//! switch rows that `hooks::settings_page` draws inside Phoenix (`hooks::switch`,
//! `hooks::settings_host`).
//! `packages` (2.3.3) installs and removes local WASM packages from that tab: the confirm and
//! remove dialogs as plain data, the store calls, and loading the result into the engine.
//! `profile` (2.3.14) is what plugins add to a profile, as data, with its view-render hook
//! (`hooks::profile` on Phoenix, which writes it as unstyled text).
//! `translation` (2.4.9) is the lines under a translated message, drawn by `hooks::message_row`.
//! `labels` (2.4.9) names, in PhoeCord's strings, what the top plugins' models hand a UI.
//! `themes` (2.3.22) is the themes page in that same settings tab: list, preview, switch and
//! import, over `themes/*.toml` and `crate::theme`; needs no Phoenix function of its own.
//! `phoecord_page`, `plugins_page`, `themes_page` and `backup` (2.3.24) are the four pages of
//! PhoeCord's own settings section as plain data; `system` (open a folder or link, restart the
//! client) and `file_dialog` are what they ask of Windows. `section` lays the four pages out
//! and says what a click does; `hooks::section_draw` draws them.

#[cfg(feature = "dll")]
pub mod account;
pub mod actions;
#[cfg(feature = "dll")]
pub mod backup;
pub mod clock;
pub mod context_menu;
#[cfg(all(feature = "dll", windows))]
pub mod file_dialog;
pub mod kit;
#[cfg(feature = "dll")]
pub mod labels;
pub mod message_logger;
pub mod motion;
#[cfg(feature = "dll")]
pub mod overlay;
#[cfg(feature = "dll")]
pub mod packages;
#[cfg(feature = "dll")]
pub mod phoecord_page;
#[cfg(feature = "dll")]
pub mod plugins_page;
#[cfg(feature = "dll")]
pub mod profile;
#[cfg(feature = "dll")]
pub mod profile_ui;
#[cfg(feature = "dll")]
pub mod row_ui;
#[cfg(feature = "dll")]
pub mod section;
#[cfg(feature = "dll")]
pub mod settings;
#[cfg(feature = "dll")]
pub mod settings_view;
#[cfg(feature = "dll")]
pub mod system;
pub mod themes;
#[cfg(feature = "dll")]
pub mod themes_page;
#[cfg(feature = "dll")]
pub mod toolbox;
#[cfg(feature = "dll")]
pub mod translation;
#[cfg(feature = "dll")]
pub mod voice;
