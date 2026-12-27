# Phoenix without Nitro on Android (5.1.5)

The first-by-hand check: is the switch alone enough, does the old client set it back, is there a
second check inside Phoenix or on the server. Done on 359.24 Stable, Android 15 arm64 emulator on
an Apple Silicon Mac, `main`'s patcher and loader rebuilt for this check.

## What was done

No account signed in at all. A fresh install of the patched build, `adb root` (the emulator's own
image only, see below), writing `discord_fat_client`'s `launch_client` to `phoenix` by hand:

```xml
<map>
    <boolean name="moved_back_to_phoenix" value="true" />
    <string name="launch_client">phoenix</string>
</map>
```

## What was seen

| Question | Answer |
|:--|:--|
| Is the switch alone enough | **Yes.** `com.discord/.main.MainActivity` resolved straight to `com.discord/.nativeapp.MainActivity` (Phoenix), no sign-in, no Nitro, nothing else written |
| Our loader | `alive`, `engine ready, on the bridge`, settings page ready, NoTrack answered `/science`, all in the first launch |
| A second check inside Phoenix | **None found.** `PhoenixLaunch.q(context)` (the gate, read in `android-361205.md`) is `launch_client == "phoenix"` **and** `t.a()` (the capability probe: does `liblog.so`'s `BaseDexClassLoader` resolve `libdiscord_wasm_host`, i.e. does this build and split ship the Phoenix host). Neither call asks a server or reads an account field; both are answered from the SharedPreferences file and the APK's own libraries |
| A second check on the server | Not reached: Phoenix started before any sign-in, so nothing here could have asked one. A signed-in account may still hit something the trial has not seen (an experiment lookup inside Phoenix itself, for one) |
| Does the old client set it back | Not seen in two restarts: `last_launch_client` stayed `phoenix`, `phoenix_crash_loop_count` stayed `0`. No crash happened, so the three-strikes fallback in `PhoenixLaunch.q` (reads `phoenix_welcome_pending` and the crash count) was never exercised either |
| Crashes | None in three cold starts |

**`setClient`/`setRollout` of `PhoenixLaunchModule` (the old client's own React Native bridge),
read in `android-361205.md`, are the only place an account's eligibility (Nitro, a rollout
percentage, an experiment by id) is ever checked.** The native gate (`PhoenixLaunch.a`, `.q`, `.u`)
only ever reads the SharedPreferences string back; nothing downstream of it re-verifies who wrote
that string or why.

## Without root: a `classes.dex` patch of the reader itself

The first check used `adb root`, which only the Android emulator's own developer image allows. A
real phone has none, and neither `adb backup`/`restore` (`base.apk`'s manifest has
`android:allowBackup="false"`) nor the patcher itself (the app's private data directory does not
exist before the first launch) can seed the preference file on one.

Nanda's yes (2026-12-26, in the PhoeCord Discord chat and `#1440`'s own comment, which first laid
out the method and the cost) moved this to a `classes.dex` patch instead: `PhoenixLaunch.a(Context)`
— the one reader everything that decides Phoenix goes through (above) — is patched in place to
always answer `"phoenix"`, without reading the preference at all.

- The method's own `code_item` is overwritten with `const-string v0, "phoenix"` then
  `return-object v0`, padded with `nop` up to its own `insns_size`: nothing resizes the file, which
  would shift every offset after it.
- The dex header's checksum (Adler-32) and signature (SHA-1) are rewritten to match; ART checks
  both at load.
- Found by what it does, not by address or name: the one method of `PhoenixLaunch` that takes a
  `Context`, gives a `String` and loads `"launch_client"`. The obfuscator calls it `a` on 359024
  and `b` on 361205. Optional
  everywhere it is used, `None` and not an error on a build that does not have it, the same as any
  other Discord update some locator of ours has not caught up with yet.

One copy, `phoecord-android-patcher::dex::force_phoenix`, called by both of the patcher's ways
out: `files.rs` (CLI, desktop installer) and `one.rs` (a browser's in-memory merge, built as
WebAssembly for `phoecord-android-web`). Nothing in it depends on anything beyond `ring`, already
a dependency for signing, so it needed no change to build for a browser.

**Never stops an install it does not fit.** `force_phoenix` answers `Ok(false)`, never an error,
for every reason this particular build might not fit the patch: no such class, no such method,
more than one answer (ambiguous, left alone), the method too small for the two new instructions,
a `try` block in it (a handler could lead into the `nop`s and off the end of the method once
`const-string`'s real body is gone, which ART's verifier refuses — `PhoenixLaunch.a` has none on
359024, checked structurally), or no `"phoenix"` string to point at. A caller always goes on with
the APK's own, untouched copy of that `classes.dex` either way. `patch` and `merge` both have a
test with a real, well-formed dex that still does not fit, confirming the whole job still
succeeds and the entry passes through byte-for-byte unchanged — the first version of this patch
let these cases raise an error that `?` carried all the way up, which a Discord update that moved
this one method even slightly would have turned into nobody being able to install PhoeCord at
all.

**Checked on 359.24 Stable, fresh install, no account signed in, no `adb root`, nothing written by
hand:** `com.discord/.main.MainActivity` resolves straight to `com.discord/.nativeapp.MainActivity`
on a cold start. The loader comes up (`alive`, `engine ready, on the bridge`, settings page ready),
NoTrack answers `/science`. Stable across more cold restarts. No crash, no `FATAL EXCEPTION`, no
`AndroidRuntime` line in `logcat` on any start, checked again after the patcher's own rewrite onto
bytes (#1441) and again after the fixes above.

**Checked on 361.5 Alpha (361205) too, 2026-12-27**, in the same emulator, with the app's data
cleared, nobody signed in, nothing written by hand: four cold starts of four open
`com.discord/.nativeapp.MainActivity`, the loader is up, NoTrack answers `/science`, no crash. The
patcher before this change left the same APKs in the old client (`.main.MainDefault`). Two things
are different from 359024:

- `MainApplication.attachBaseContext` reads the preference itself, past the patched reader, and so
  loads React Native's native libraries early. Discord logs that as an error on every start
  (`FatClientStartup`: "SoLoader was initialized (started at attach: true)"); Phoenix starts all
  the same.
- Our settings page logs once per start, in some starts, that a batch of drawing operations cannot
  be read ("operation 13 after Some(9)"). 359024 does not. Whether the page works on 361205 is not
  known: it is behind the sign-in.

**Not checked here: whether the site's own `/android` page still builds.** Linking
`phoecord-android-web` for `wasm32-unknown-unknown` needs a `clang` whose own build knows that
target (`CC_wasm32_unknown_unknown=clang` in CI); the Mac this was written on only has Apple's
system `clang`, which does not, and the same link failure (missing `ring_core_0_17_14__*` symbols)
reproduces identically on a clean `main` with none of this PR's changes. CI is the first real
check of the wasm build.

## Not checked

- A signed-in account, with or without Nitro: whether the old client's JS ever writes
  `launch_client` back to `legacy` once it itself starts (every run here never reached that code at
  all, since the patch answers `"phoenix"` before anything asks the old client to decide).
- Any experiment or server check inside Phoenix once it is actually talking to the gateway: every
  run here went no further than the loader, NoTrack and the settings page.
- A real phone, with and without root. The emulator's `adb root` (first check only) has no
  equivalent there, but the `classes.dex` patch itself needs none.
- Other builds than 359024 and 361205.
- The site's own `/android` page, past CI (above).
