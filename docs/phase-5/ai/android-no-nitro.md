# Phoenix without Nitro on Android (5.1.5)

**Off since 1.6.5** (`FORCE_PHOENIX` in `src/lib.rs`). A signed-in account without Nitro gets "No
Access" in Phoenix ([#1445](https://github.com/Nanda070/phoecord/issues/1445), 361205 in the
emulator, 2026-12-27): that part is still unsolved, Phoenix's own access check, likely the same
`client_access` crate the desktop loader already patches. "Switch Back" is fixed the same day: see
"The reader respects an explicit choice" below. Everything else is about the patch itself.

## The "No Access" screen itself (2026-12-27, open)

What was tried, on 361205's `libapp.so` (arm64): `phoecord-sigs`' own `Index` reads this file fine
(`BinaryFile::parse` + `Index::new(image, Isa::Aarch64)`, bypassing `desktop_isa()`'s own gate,
which only names Mach-O for arm64). `.eh_frame_hdr` is there and recovers 5069 real function
bounds, so function-level locators are not out of reach here, unlike `android-361205.md`'s first
reading, which had no such table to work from.

- The screen's own two strings ("No Access", "This account does not have access to Phoenix") are
  each loaded by exactly one function, `0x1122d74`, called from 7 places. Its own boundary (`end`)
  from `.eh_frame_hdr` is almost certainly wrong (1.9 MB), likely two adjacent FDEs merged by our
  own `Image::functions`; its `start` and its 7 callers look sane (found by scanning for direct
  calls to that exact address, which needs no function boundary at all).
- Desktop's own `client_access::enforced`/`access_gate` locators (string-based, `GATE_PAGE`) find
  nothing here: neither `"desktop_access_gate_blocked"` nor `"access gate shown blocked"` is in
  this library, so whatever decides this screen is not that exact code path, even though
  `ClientAccessGate`/`client_access::enforced` (the crate, not these two strings) are both still in
  the binary by name (`strings` on `libapp.so`).
- Two addresses found near the 7 callers (`0x1123dec`, `0x1122614`) looked at first like a
  state-reader and a dispatcher; disassembling them in full shows they are not — a size-keyed
  allocator helper and Drop glue, called from all over the binary. A dead end, not a shortcut.

**Tried live, with `frida` (2026-12-27):** attached to the running, signed-in process (arm64
emulator) and hooked the four functions that load "No Access" to watch which one is actually
called and by whom, a real backtrace instead of guessing from static bytes alone.

- `frida` reads this process fine: `dlopen`'s own export is in `libdl.so`, not `libc.so` on this
  Android (`Module.getGlobalExportByName` finds it either way); a hook on it catches `libapp.so`'s
  own `dlopen` the instant it returns, before anything in it can run unobserved, confirmed by
  reading the bytes at `0x1122d74` from the live process: `stp x29, x30, [sp, #-0x20]!`, a real
  function start, at the address this doc already names.
- One of the four, `0x2a1b7a8`, fires hundreds of times a second during start-up with a different
  small integer in `x0` each time: a generic "resolve this numeric id's localised string" helper,
  not specific to this screen. Left out of the next run as noise.
- The other three (`0xd96d50`, `0x1122d74`, `0x354bbd8`) never fired at all, cold start through
  "No Access" on screen, even hooked before `libapp.so` finished loading. Either they run as part
  of `libapp.so`'s own `.init_array` (before `dlopen` itself returns, so before any hook placed in
  its `onLeave` can see it — not tried: a hook placed in `dlopen`'s `onEnter` instead, which still
  cannot name the function before the library is mapped, so finding the right moment needs
  something else, the linker's own constructor-calling routine for one), or they are not reached
  on this run's path at all and `literal()`'s guess at the right one of four was wrong.
- Hooking all four together once crashed the app outright (killed by the time the screen next
  checked, no crash seen in `logcat` since the process was gone before one could be read): Frida's
  own trampoline needs room to write in the function it hooks, and one of the four may be too
  short or oddly aligned for that. The app came back clean on a plain relaunch with no hooks, nothing
  broken by this. Whichever address goes bad is not known: narrow the four down one at a time (or
  look at its bytes under `phoecord sigs`-style structural reading first) before hooking it live
  again.

`Stalker` tried next, as a safer alternative to hooking function entries directly (no trampoline
written into the target's own code, so nothing it touches can crash from that): followed every
thread for a 3-second window right as the process starts, to see whether the three quiet
candidates run at all, with no function boundary needed to ask that. Following all ~39 threads at
once was too much for this emulator: the app was gone (no crash seen, no logcat; it was just not
running any more) before the window's own three seconds were up, a second crash from the tooling
itself in this session, after the Interceptor one above. Not yet tried: stalking far fewer threads
(the one the UI actually renders on, once which one that is is known some other way), or a shorter
window.

**Stopping here for now.** Two different live-instrumentation techniques have each cost a crash of
the test account's session without landing on the deciding comparison; a third attempt wants a
safer angle first, not another repeat of either. Left for whoever picks this up next: find the
rendering thread by name (`Process.enumerateThreads()` + `thread.name` without stalking everything
at once), catch the constructors in `linker64` itself instead of `dlopen`, read a Stable build
instead of this Alpha one (may inline less), or settle first whether the decision even lives in
`libapp.so` at all — a server answer at the gateway connection would be much harder, since there
would be nothing local left to patch.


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
default to `"phoenix"` where the preference was never set, without reading the preference at all.

- `PhoenixLaunch.a` reads `discord_fat_client`'s `launch_client`, looks the text up among an
  enum's own constants (`PHOENIX("phoenix")`, `LEGACY("legacy")`), and on anything it does not
  recognise — almost always, nothing was ever written — falls back to a static field of that enum,
  loaded by one `sget-object`. The patch changes that one instruction's field index from the
  constant holding `"legacy"` to the one holding `"phoenix"`: two bytes, the rest of the method
  (and its length) untouched.
- The dex header's checksum (Adler-32) and signature (SHA-1) are rewritten to match; ART checks
  both at load.
- The reader is found by what it does, not by address or name: the one method of `PhoenixLaunch`
  that takes a `Context`, gives a `String` and loads `"launch_client"`. The obfuscator calls it `a`
  on 359024 and `b` on 361205.
- Which of the enum's two static fields holds `"phoenix"` is found the same way, not by name
  (those are obfuscated too): the enum's own `<clinit>` builds its constants in declaration order,
  so whichever of the two is set first by a `sput-object` is `PHOENIX` (ordinal 0 in the source).

One copy, `phoecord-android-patcher::dex::force_phoenix`, called by both of the patcher's ways
out: `files.rs` (CLI, desktop installer) and `one.rs` (a browser's in-memory merge, built as
WebAssembly for `phoecord-android-web`). Nothing in it depends on anything beyond `ring`, already
a dependency for signing, so it needed no change to build for a browser.

**Never stops an install it does not fit.** `force_phoenix` answers `Ok(false)`, never an error,
for every reason this particular build might not fit the patch: no such class, no such reader (or
more than one: ambiguous, left alone), no one `sget-object` of an enum's own static field in it,
that enum not having exactly two such fields, or its `<clinit>` not setting them in a clear order.
A caller always goes on with the APK's own, untouched copy of that `classes.dex` either way.
`patch` and `merge` both have a test with a real, well-formed dex that still does not fit,
confirming the whole job still succeeds and the entry passes through byte-for-byte unchanged — the
first version of this patch let these cases raise an error that `?` carried all the way up, which
a Discord update that moved this one method even slightly would have turned into nobody being able
to install PhoeCord at all.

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

## The reader respects an explicit choice (2026-12-27, #1445)

A signed-in account without Nitro found a second problem (361205, emulator, the first body the
patch had): the reader did not read the preference's own value at all, so writing `launch_client`
= `legacy` — what Phoenix's own "Switch Back" button does, and what the old client's JS would do on
its own experiment check — changed nothing: the reader kept answering `"phoenix"` regardless, and
an account stuck on "No Access" had no way out of it short of a clean install.

The patch above is the fix: instead of overwriting the whole method with a constant, it changes
only the one fallback used when the preference is unset or unrecognised. An explicit `legacy` (or
`phoenix`) is read by the reader's own, untouched logic and honoured exactly as before.

**Checked live**, same emulator, a real account signed in without Nitro:
- A fresh install (no explicit preference) still opens Phoenix on every cold start, as before.
- With `launch_client` explicitly `legacy` (written earlier by tapping "Switch Back" on the older,
  broken patch): upgrading to the fixed patcher's build, without clearing the app's data, opens
  `com.discord/.main.MainDefault` (the old client) on the first start after the upgrade and every
  restart after that.
- Erasing the explicit preference by hand (simulating an account that never chose) opens Phoenix
  again, which still answers "No Access" — the engine's own access check, not this reader, and
  still unsolved (see the box at the top). Tapping "Switch Back" there writes `legacy` and the next
  start opens the old client, with no manual edit needed.

**One thing this does not fix: the old client that comes back may ask for a fresh sign-in.**
Checked twice, same real account, signed in to Phoenix only (this build forces Phoenix from the
first cold start, so the old client's own React Native session was never written): both the
upgrade test above and tapping "Switch Back" live land on the old client's own "Welcome to
Discord" screen, not an already signed-in one. `.main.MainDefault` is reached either way — the
fix itself works — but the session is Phoenix's own, kept apart from whatever the old client keeps
(seen already in `android-361205.md`'s reading of the two clients' storage). An account that used
the old client before being forced into Phoenix should already have that session; this was not
checked, since this trial force-starts Phoenix on every fresh install.

Two bytes of one instruction change now, not a whole method, so a `try` block around it is no
longer an obstacle (dropped from the test suite together with the "method too small" case, which
no longer exists either: there is no new body to fit).

## Not checked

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
