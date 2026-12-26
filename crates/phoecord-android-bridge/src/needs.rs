//! What the loader looks up by name in Discord's Java and in the library beside it. Kept here, not
//! in the loader, so that `phoecord-android-check` asks a new build for exactly the same.

use std::ffi::CStr;

/// A method's name and its JNI signature.
pub type Method = (&'static CStr, &'static CStr);

/// Java's side of one running Phoenix.
pub const GUEST_HOST: &CStr = c"com.discord.nativeapp.leyline.bridge.GuestHost";
/// Rust to Java: a call.
pub const INVOKE: Method = (c"invoke", c"([B)[B");
/// What Java calls when a call into Rust went wrong.
pub const TURN_FAILED: Method = (c"turnFailed", c"()V");
/// Rust to Java: drawing operations. Only the settings page needs it.
pub const APPLY_OPS: Method = (c"applyOps", c"([BI)V");

/// The class with the natives we take the place of.
pub const WASM_RUNTIME: &CStr = c"com.discord.nativeapp.leyline.bridge.WasmRuntime";
/// Java to Rust: a batch of events.
pub const DISPATCH: Method = (c"nativeDispatch", c"(J[B)Z");
pub const DESTROY: Method = (c"nativeDestroy", c"(J)V");

/// The library that exports the two natives.
pub const HOST_LIBRARY: &str = "liblibdiscord_wasm_host.so";
pub const DISPATCH_EXPORT: &CStr =
    c"Java_com_discord_nativeapp_leyline_bridge_WasmRuntime_nativeDispatch";
pub const DESTROY_EXPORT: &CStr =
    c"Java_com_discord_nativeapp_leyline_bridge_WasmRuntime_nativeDestroy";
