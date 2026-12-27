//! Phase 5, 5.1.3 and 5.4.4: PhoeCord's loader put into the user's own Discord for Android.
//!
//! [`patch`] takes all the APKs of one installed Discord: `base.apk` and its splits. In the one
//! that holds `lib/arm64-v8a/libapp.so` (`config.arm64_v8a`) it renames that library's
//! `DT_NEEDED liblog.so` to our own loader's name and adds the loader next to it. Every APK then
//! loses Discord's own signature (it has to, see `android-facts.md`: the result installs under
//! its own key, never as an update to the Play Store copy), is aligned and is signed. All of them
//! get the same key, because Android refuses a split app whose APKs are signed differently; it is
//! made on first use, stays on this computer and is never committed.
//!
//! Nothing here prints or ends the process: `main.rs` is a thin command line over [`patch`], and
//! the desktop installer can call it the same way. No Android SDK and no Java is needed, except
//! for a keystore in the old format of Java 8, see `key.rs`.
//!
//! [`inspect`] tells what an APK from elsewhere is: whose, which version, which split, and signed by
//! whom.
//!
//! [`one`] makes one APK of them all instead, for the page on our site: it works in a browser,
//! without files.
//!
//! What this does **not** do: touch the access gate, or install anything.

mod apk;
mod arsc;
mod bytes;
/// `classes*.dex`'s reader of `launch_client` in `PhoenixLaunch` (5.1.5), the one copy `files.rs` and `one.rs` both
/// use: no dependency beyond `ring`, already here for signing, so it builds for a browser too.
mod dex;
mod edit;
#[cfg(not(target_family = "wasm"))]
mod files;
#[cfg(all(any(test, feature = "fixtures"), not(target_family = "wasm")))]
pub mod fixtures;
#[cfg(not(target_family = "wasm"))]
mod inputs;
mod key;
#[cfg(not(target_family = "wasm"))]
mod keyfile;
mod manifest;
mod needed;
pub mod one;
#[cfg(test)]
mod one_tests;
mod original;
mod pool;
#[cfg(not(target_family = "wasm"))]
mod sdk;
mod sign;
#[cfg(test)]
mod tests;
mod verify;
mod zip_out;

#[cfg(not(target_family = "wasm"))]
pub use files::{Job, Patched, Progress, check, patch, patch_one};
pub use key::{Pair, new_keystore};
#[cfg(not(target_family = "wasm"))]
pub use keyfile::default_path as default_keystore;
#[cfg(not(target_family = "wasm"))]
pub use original::inspect;
pub use original::{Original, Unfit};

/// The SHA-256 of the certificate Discord signs its Android app with. Both the APKs of 359.24 from
/// a phone and <https://discord.com/.well-known/assetlinks.json> name it.
///
/// That file names a second one for `com.discord`:
/// `9903caadd39cb40b6a3ecb33c42cb885651dc4a8eaae27cc66569de86bddfc62`. I have never seen an APK
/// signed with it, so it is not taken for Discord's here. An APK with it ends in the same question
/// as any other: Discord may change its certificate one day, and nobody is locked out by that.
pub const DISCORD_CERTIFICATE: &str =
    "3c39d23cf9367849a5c699395647fe0e5bfea5a1f1f40d8c717ddc70f8bfa113";

/// What `libapp.so`'s `DT_NEEDED` is renamed to; same length as `REPLACED` on purpose (see
/// `needed::rename`), and the file name the loader is added under.
const INJECTED: &str = "libpcl.so";
const REPLACED: &str = "liblog.so";
const TARGET_ENTRY: &str = "lib/arm64-v8a/libapp.so";
const ADDED_ENTRY: &str = "lib/arm64-v8a/libpcl.so";
