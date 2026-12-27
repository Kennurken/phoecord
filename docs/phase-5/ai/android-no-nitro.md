# Phoenix without Nitro on Android (5.1.5)

**Off since 1.6.5** (`FORCE_PHOENIX` in `src/lib.rs`). A signed-in account without Nitro gets "No
Access" in Phoenix ([#1445](https://github.com/Nanda070/phoecord/issues/1445), 361205 in the
emulator, 2026-12-27): that part is still unsolved, Phoenix's own access check, likely the same
`client_access` crate the desktop loader already patches. "Switch Back" is fixed the same day: see
"The reader respects an explicit choice" below. Everything else is about the patch itself.

## The "No Access" screen itself (2026-12-27/28, open)

A signed-in account without Nitro that lands in Phoenix sees a full-screen "No Access" takeover
with only "Switch Back" on it (that part is fixed, see "The reader respects an explicit choice"
below). Two days of static reverse-engineering on `libapp.so` 361205 (Ghidra, down to a specific
try/fallback call and a generic Serde-style deserialiser) and then live tracing with `frida`
(hooking the found chain, then a thread-filtered `Stalker.follow()` across the whole screen-build
pass, 1922 call targets captured) both independently confirm the same thing: **that whole static
chain is real code, correctly read, but not live on this path.** Desktop's own `client_access`
locators also find nothing in this binary (0 matches, confirmed twice) — Nanda ruled that lead out
2026-12-27.

**Ruled out, don't re-chase:** the render function's own selector bit (a generic `OnceLock`-style
cache read by 30+ unrelated functions, picks wording only); the vtable "table" the render chain
traces back to (a 1887-entry linker-placed generic pool, not a meaningful enum); the two OnceCell
wrapper functions and their memoization boilerplate (standard-library code shared by every
`OnceCell` in the binary); all four of desktop's `client_access` string locators; an experiment-id
compare near the render call (zero matches across 310 of this account's real assignments);
anything reachable by hooking or call-graph-tracing the try/fallback function found in the "Phoenix
proper vs No Access" dispatch — it fires zero times on an already-signed-in warm boot.

**Open:** which exact field/bit decides eligibility. A `premium_type`-shaped `User` deserialiser
was located (`0x3cb6544` in the Ghidra addressing, matches Discord's real `User` struct field order)
but which struct offset its parsed byte lands in, and what reads that offset, was not resolved by
hand. The account's own gateway session (confirmed via a passive bridge probe) establishes
completely normally — nothing in the traffic correlates with the screen appearing, so this is a
local decision made from data already delivered, not a live ask at render time.

**Next, concretely:** stop hunting for a call to hook; watch *memory* instead — a live `Component`
struct pointer with a plausible enum discriminant as its first word was already found during the
trace above, armed early enough (before the gateway connection opens) a write-watch on its
resolved field should beat more call-graph tracing. Separately, per Nanda's own third branch: drop
RE on `libapp.so` and check the Kotlin↔Rust bridge or the gateway/`READY` processing side directly —
desktop's own `fake_nitro.rs` does exactly this shape of trick already (rewrites
`user.premium_type` in the gateway payload before any client code reads it,
`crates/phoecord-plugins/src/fake_nitro.rs:404-422`); the Android answer is very likely the same
trick, one level earlier than any UI-render patch can reach.

Four separate live-instrumentation attempts crashed this build this week before a root cause was
found (Frida's `Stalker` was instrumenting ART/JIT threads, not just native ones — fixed by
attaching from inside a native-side hook instead of polling). Full addresses, byte offsets, Ghidra
script names and the whole session-by-session trail are in the private
[`phoecord-recon`](https://github.com/Nanda070/phoecord-recon) repo,
[`android-no-access-2026-12-28.md`](https://github.com/Nanda070/phoecord-recon/blob/main/android-no-access-2026-12-28.md).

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

- A signed-in account, with or without Nitro: whether the old client's JS ever writes
  `launch_client` back to `legacy` once it itself starts (every run here never reached that code at
  all, since the patch answers `"phoenix"` before anything asks the old client to decide).
- Any experiment or server check inside Phoenix once it is actually talking to the gateway: every
  run here went no further than the loader, NoTrack and the settings page.
- A real phone, with and without root. The emulator's `adb root` (first check only) has no
  equivalent there, but the `classes.dex` patch itself needs none.
- Other builds than 359024 and 361205.
- The site's own `/android` page, past CI (above).
