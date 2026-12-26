# A new Discord for Android

What happens when Discord brings out a new version for Android (5.4.6): how we notice it, what is checked, and what a user sees before we have looked.

## Who notices

`.github/workflows/android-watch.yml` reads the Stable version from Discord's page in the Play Store twice an hour, opens an issue for a new one and posts it in #discord-apk-builds. It cannot get the APKs, so the rest is done by hand. APKs come from a phone with the store's Discord, never from a third-party site.

## Checking it

1. On a phone or emulator that got this version from the Play Store, take its APKs, all of them:

   ```sh
   adb shell pm path com.discord          # prints one line per APK
   adb pull <each path without "package:"> new-discord/
   ```

   They have to be Discord's own. A Discord with PhoeCord in it is refused.

2. Ask whether PhoeCord fits:

   ```sh
   cargo run -p phoecord-android-check -- new-discord
   ```

   The answer is text for the issue. It ends with 0 when PhoeCord fits, 1 when it does not, 2 when the APKs could not be read.

3. If it fits, install it with the installer and see it work in Phoenix: `adb logcat -s PhoeCord` says `alive` and `engine ready`, the PhoeCord row is in Discord's settings, `/phoecord plugins` answers, NoTrack works. Only then add the version to `signatures/android-tried.txt` and close the issue as completed: the channel is told.

4. If it does not fit, put the text into the issue. It names what is missing.

## What is looked for

Everything the loader looks up when Discord starts. The names are in one place, `phoecord-android-bridge/src/needs.rs`, for the loader and the check alike.

| What | Where | Without it |
|:---|:---|:---|
| `libapp.so` that needs `liblog.so` exactly once | the APK with the arm64 libraries | does not fit |
| The table of names, with the 10 we use | `classes*.dex` of `base.apk` | does not fit |
| `GuestHost` with `invoke` and `turnFailed`, `WasmRuntime` with its two natives | the same | does not fit |
| The two exports behind the natives | `liblibdiscord_wasm_host.so` | does not fit |
| The table of views, with the names our page uses, and `GuestHost.applyOps` | `classes*.dex` of `base.apk` | fits, but without the settings page |

It is a check of what is there, not of what it does. A build can have everything and still behave differently, so only `android-tried.txt` says that PhoeCord works.

## What a user sees

The installer runs the same check on the copied APKs, before it patches them and before the phone gets anything.

| Result | The installer |
|:---|:---|
| Fits, and the version is in `android-tried.txt` | installs |
| Fits, not tried yet | installs, and says that it has not been tried on this version |
| Fits, but without the settings page | installs, and says that plugins are switched with `/phoecord` |
| Does not fit | stops, and says which Discord it is and what is missing. The Discord on the phone stays, also when only an update of PhoeCord was asked for |

The list is part of the installer, so a version added to it is known from the next release on.

Not covered: whether Discord's own update of `libapp.so` inside the app reaches a patched copy, and what it does to the loader. Nobody has seen it yet; it needs an account with Phoenix.
