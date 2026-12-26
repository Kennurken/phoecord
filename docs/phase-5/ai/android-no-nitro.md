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

## What is not solved: writing the switch without root

This check used `adb root`, which only the Android emulator's own developer image allows. A real
phone has no such thing, so the question for 5.1.5 is not "is the switch enough" (yes) but **how a
user without Nitro gets it written at all**.

- `base.apk`'s manifest has `android:allowBackup="false"`, so `adb backup`/`adb restore` — the
  usual way a non-root user seeds another app's private files — is refused by Android itself.
- The app's private data directory, and `discord_fat_client.xml` inside it, do not exist before
  the very first launch. The patcher runs on the user's computer, before anything is installed: it
  cannot write into a directory Android has not made yet.
- Our own loader cannot write it either: it is `dlopen`'d as `libapp.so`'s renamed dependency, and
  `libapp.so` is only loaded *after* `PhoenixLaunch` has already chosen Phoenix (`android-361205.md`,
  "How Phoenix is chosen and started"). By the time our code runs, the choice this task is about is
  already made.

Nothing here was run against `libdiscord_wasm_host`'s own load order (whether a Java class of ours,
loaded earlier than `PhoenixLaunch`'s own static initialisers, could still write the preference
before the gate is first read on a cold start) or against a `classes.dex` patch of `PhoenixLaunch.a`
(the reader) itself, which would need no file write at all. Both are next steps, not done yet.

## Not checked

- A signed-in account, with or without Nitro: whether the old client's JS ever writes
  `launch_client` back to `legacy` once it itself starts (this run never reached that code at all).
- Any experiment or server check inside Phoenix once it is actually talking to the gateway: this
  run went no further than the loader, NoTrack and the settings page.
- A real phone: the emulator's `adb root` has no equivalent there.
