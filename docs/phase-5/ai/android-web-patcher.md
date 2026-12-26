# PhoeCord on Android without a computer (5.4.8)

The page `phoecord.dev/android`, opened on the phone, downloads Discord's own files, adds `libpcl.so`, and gives back one signed APK. Everything happens in the browser. Nothing is uploaded, and no patched Discord is on any server of mine.

How far each statement goes: **tested** (I ran it), **read** (in code or official pages), **guessed** (neither).

## Decisions

| What | Why |
|:--|:--|
| The desktop's patcher as WebAssembly, not a second one in JavaScript | One set of checks and tests |
| One APK out of base, `config.arm64_v8a`, one density and, if there is one, the language | A browser can't install several APKs at once, and Android's installer opens only one file |
| Two ways: beside the normal Discord (`dev.phoecord.discord`, first and recommended) or instead of it (`com.discord`) | Beside it nothing is uninstalled, and a failure costs nothing |
| The key is asked of the storage each time and added only where there is none; a storage that fails stops the work | Two keys, or a new one over the old, would end the updates of the app on the phone. When the key is new, or the browser does not promise to keep it, the page asks to save it before the APK is installed |
| The files must be the version that was chosen; picked ones say theirs | A tracker could give an older Discord, with a good signature |
| Limits: 600 MB a download, 256 APKs and 2 GB in a bundle, 1 MB for a key | A file made to fill the phone stops early |
| The name `dev.phoecord.discord`, shown as "PhoeCord", is final: under a domain of mine | When Google's developer verification comes, somebody else's name can't be registered by me |
| Discord's certificate is checked on every file, over the whole file, before anything is made of it. No switch turns it off | The files come through a tracker I do not run |
| Every user has a signing key of their own, made without a question and kept in the browser (IndexedDB). Saving it as a file is an offer | One shared key in the repository would let anybody make an "update" for everybody |
| All files must be of one version of `com.discord` | Mixed splits crash |
| The version offered is the newest in `signatures/android-tried.txt`; others carry "not tried yet" | A new Discord often breaks PhoeCord |
| Files come through a worker of mine; when it does not answer, the page shows three links and takes the downloaded files | The tracker leads to Google's servers, which send no CORS header, so a page can't read them by itself |
| `libpcl.so` is served by the site, taken from the newest release at build time | A release file on GitHub can't be relied on to be readable by a page |

## Which files are needed

Base, `config.arm64_v8a` (Phoenix, `libapp.so`) and one density. A bundle from the Play Store marks the last two as required splits; without the density Android has no pictures to draw (read, not checked on Discord's real manifest). The language split is left out when there is none.

## How one APK is made

- `resources.arsc` of the splits is merged into base's; where a split has more entries of a type, base's lists get empty ones. All other entries are copied as they are.
- The manifest loses `isSplitRequired`, `requiredSplitTypes` and `splitTypes`. Of Google's marks only `com.android.vending.splits.required` is changed, to false; `com.android.vending.splits` stays.
- `libapp.so` needs `libpcl.so` instead of `liblog.so`: nine bytes.
- Alignment to 4 bytes, and 16 KB for libraries. Signature: scheme v2, ECDSA P-256.

Beside the normal Discord also: package, provider authorities, own permissions, task affinities and the label are renamed. Class names stay.

## Memory and time

Tested in Chrome 159 on a PC, headless, with made-up files of 2 × 120 MB from a local server:

| | Time | Most memory of the page's process |
|:--|:--|:--|
| Files picked from the disk | 5 s | 207 MB (50 MB of it before the start) |
| Files downloaded by the page | 7 s | 316 MB |

The files themselves are blobs. On a PC Chrome holds up to 2 GB of them in memory (its browser process grew by 590 MB with the downloads). On Android it holds at most 1% of the phone's memory and puts the rest on the disk, up to 6% of its size (read: `blob_memory_controller.cc` of Chromium). The result is made of slices of the inputs, so it needs no second copy until it is saved. A phone with 32 GB therefore has room for 1.9 GB, and the page needs about 300 MB, then about 250 MB more in Downloads. In an emulator on a Mac the tab had at most 423 MB with the real files. How long it takes on a phone is not known.

## What the ways break

| What | Beside | Instead | How sure |
|:--|:--|:--|:--|
| Sign-in | a new one | a new one (the normal app has to be uninstalled) | read |
| Push notifications | probably none when the app is closed | the same | guessed: Google ties them to package and certificate, and the certificate is another one in both ways |
| Passkeys, `https://discord.com` links that open the app by themselves | no | no | read in Android's rules: Discord's `assetlinks.json` names its own certificate |
| `discord://` links | Android asks which app | as before | read |
| Providers, permissions | renamed, so both apps can be installed at once | as they were | seen in the manifest of the real one: all 13 authorities have the new name; both installed at once in the emulator |
| Code of Discord's that has `com.discord` as text, such as a provider's authority | may fail: sharing files is the first thing to try | as before | guessed |
| Play Integrity, purchases in the app | probably refused | the same | guessed |
| PhoeCord's own log | goes to the app's own folder | as before | tested on the name alone |
| Updates | never from the Play Store: the page again, the same browser | the same | read |
| The desktop installer's Android page | does not know this app: it looks for `com.discord` | refuses or needs the same key: save it as `android-signing.jks` | read |

## Android developer verification

From Google's pages, as they stood on 2026-12-26:

- From September 30, 2026 in Brazil, Indonesia, Singapore and Thailand, and in 2027 everywhere, apps on certified Android devices have to be registered by verified developers ([overview](https://developer.android.com/developer-verification)). In the first four countries this covers the participating app stores for now; installing an APK directly is not covered yet ([FAQ](https://developer.android.com/developer-verification/guides/faq), entry of July 15, 2026).
- An APK signed with a user's own key can't be registered: each user has another certificate. When direct installs are covered, what remains is
  - the "advanced flow": developer mode, a restart and a wait of one day, once; afterwards unregistered apps can be installed for 7 days or without a limit (FAQ);
  - ADB, which needs no verification (FAQ, September 11, 2025), so the desktop installer keeps working.
- The page says nothing about it yet, because nothing of it stands in the way today. It gets a line when Google names a date for direct installs.

## Later

- **Does PhoeCord fit this build** (5.4.6): the desktop looks before it installs, the page does not. Its check reads files by their paths and stands on `phoecord-android-bridge`, which brings the plugin engine's crates with it. For the page the names and the dex reader have to move into a small crate that works on bytes; both sides then ask the same list. Until then the page offers the tried version first and marks others "not tried yet".

## The worker

`site/worker/apk.js`, deployed at the address in `site/src/lib/android.ts` (`PROXY`). It passes on two routes of the tracker, only for `https://phoecord.dev` and `http://localhost:4321`. Only what begins as an APK goes on, and Cloudflare's cache keeps it for a day at most (the list of versions for five minutes), the browser not at all. The cache was seen to keep a file that broke off as if it were whole (tested in Cloudflare's own runtime, on my PC), so a kept file counts only with a mark that is written after its last byte.

To deploy it again, or in another account (free, a few minutes):

1. Cloudflare dashboard → Workers & Pages → Create → Worker, name `phoecord-apk`, Deploy.
2. Edit code, put in the contents of `site/worker/apk.js`, Deploy.
3. In the worker's settings leave logs and observability off.
4. If the address is another one, change `PROXY` and nothing else.
5. `curl -H "Origin: https://phoecord.dev" <address>/tracker/index` gives the versions; without the header it gives 403.

An empty `PROXY` turns the page to the three links.

## Trying it

With made-up files, no phone and no real Discord:

```sh
PHOECORD_MADE_UP=<folder> PHOECORD_MADE_UP_SIZE=120000000 cargo test --release -p phoecord-android-patcher writes_a_made_up -- --ignored --nocapture   # prints the certificate
cd site
node scripts/android.mjs --made-up --loader <folder>/libpcl.so
PUBLIC_MADE_UP=<certificate> npm run dev      # "Download the files myself", then choose the files
```

### On the Mac, with Discord's real files

Steps 1 and 2 were done on 2026-12-26 with 359.24 (359024) and passed: `libpcl.so` 10.5 MB in 85 s, the patcher 1.65 MB in 21 s, each APK 245.5 MB in under a second. `apksigner` verifies both (v2, EC 256), `zipalign` finds them aligned to 16 KB, `aapt2` reads `dev.phoecord.discord` "PhoeCord" and `com.discord` "Discord". Both still have `com.android.vending.splits`; nothing at the start minds that.

Steps 3 and 4 on the same day, all built from `96626c7d0`, passed too. The page in the emulator's Chrome: four downloads (5, 72 and 146 MB and a small one) in about 20 s, the rest about 10 s (estimated); the tab had at most 423 MB, Chrome itself 546 MB, and nothing was loaded again. The APK from the page is 234 MB, verifies and is aligned. Beside the normal Discord, signed out, it starts without a crash: the welcome screen has its picture, font and texts, "Register" and "Log In" open, turning the phone and Home are fine, and `com.discord` stays as it was and signed in. Chrome asked on saving whether the file might be harmful. Not seen: Android's question about unknown apps and Play Protect, because the APK was installed with `adb`. Steps 5 to 8 are open, so **"instead of the normal Discord" was not installed or started anywhere yet**; its APK only passed the checks of step 2. The page says so at that choice.

**Emulators.** A is the one with a signed-in Discord: only "beside" goes there, and nothing is ever uninstalled or cleared in it. B is a fresh one from a "Google APIs" image (not "Google Play": `adb root` works only without Play), arm64, API 35. "Instead" and step 5 are for B alone. With both running, every `adb` gets `-s <serial>`.

**1. Build.**

```sh
git fetch origin && git switch feat/android-web-patcher && git pull
rustup target add aarch64-linux-android wasm32-unknown-unknown
export ANDROID_HOME=~/Library/Android/sdk        # with an ndk/ in it
cargo build --release --locked -p phoecord-loader-android --target aarch64-linux-android
NDK=$(ls -d $ANDROID_HOME/ndk/*/toolchains/llvm/prebuilt/darwin-x86_64/bin | tail -1)
export CC_wasm32_unknown_unknown="$NDK/clang" AR_wasm32_unknown_unknown="$NDK/llvm-ar"   # Apple's clang can't make wasm
cargo install wasm-bindgen-cli --version 0.2.130 --locked
cd site && npm ci
node scripts/android.mjs --loader ../target/aarch64-linux-android/release/libpcl.so
cat public/android/files.json                    # "loader":"dev"
npm run build
npx astro preview --port 4321 --host 127.0.0.1   # leave it running; adb reverse needs 127.0.0.1
```

**2. Without an emulator.** In the repository, with the files as they come from the Play Store:

```sh
for way in beside instead; do
  cargo run --release -p phoecord-android-patcher -- --loader target/aarch64-linux-android/release/libpcl.so \
    --keystore /tmp/try.jks --one-apk $way --out /tmp/$way.apk base.apk split_config.arm64_v8a.apk split_config.xxhdpi.apk split_config.en.apk
  apksigner verify --verbose /tmp/$way.apk                 # Verifies, v2 true
  zipalign -c -P 16 4 /tmp/$way.apk && echo aligned
  aapt2 dump badging /tmp/$way.apk | grep -E "^package|^application-label:|native-code|^launchable"
  aapt2 dump xmltree --file AndroidManifest.xml /tmp/$way.apk | grep -iE "split|authorities"
done
```

Expected: `dev.phoecord.discord`, label PhoeCord, and `com.discord`; `native-code: 'arm64-v8a'`; nothing about splits; beside, no authority that the normal Discord has too.

**3. The page, in A.**

```sh
adb reverse tcp:4321 tcp:4321
adb shell am start -a android.intent.action.VIEW -d http://localhost:4321/android/
while sleep 1; do date +%T; adb shell ps -A -o RSS,NAME | grep -i chrome; done | tee /tmp/chrome-memory.txt   # KB; stop it at the end
```

Leave "Beside" and 359.24 chosen, press "Make the APK". This downloads about as much as Discord is large through my worker, once. Write down: the seconds from the press to "Your APK is ready", split into downloads and the rest; the largest RSS of a `sandboxed_process` and of `com.android.chrome` itself; whether the tab reloads by itself (then the memory was not enough). Then "Save the APK", open it from Downloads, and write down word for word what Android and Play Protect ask.

Should the page fail, `adb install /tmp/beside.apk` goes on with the rest. It has another key than the one from the page, so uninstall `dev.phoecord.discord` (never `com.discord`) between the two.

**4. Beside, signed out, in A.**

```sh
adb shell pm list packages | grep -iE "discord"          # com.discord and dev.phoecord.discord
adb shell dumpsys package com.discord | grep -E "versionName|lastUpdateTime"   # as before: untouched
adb logcat -c; adb shell monkey -p dev.phoecord.discord -c android.intent.category.LAUNCHER 1; sleep 20
adb shell pidof dev.phoecord.discord
adb logcat -d -b crash,main | grep -E "FATAL|AndroidRuntime|DEBUG  |Resources\$NotFound|UnsatisfiedLink|SecurityException|PhoeCord" | head -40
adb exec-out screencap -p > /tmp/beside.png
```

Good: a process, no crash, the sign-in screen with pictures, fonts and texts in place (they come from the merged table), its own name in the launcher. Open the registration and password-reset pages, turn the phone, go Home and back. Start the normal Discord: still signed in. **No line of PhoeCord is expected here:** signed out, the old client runs, and it loads neither `libapp.so` nor `libpcl.so`.

**5. The loader without signing in, in B.** Phoenix is chosen by a switch in a file; on an emulator with root it can be set by hand. Whether Phoenix starts signed out is not known, so a "no" here is an answer too.

```sh
adb root; P=dev.phoecord.discord; adb install /tmp/beside.apk
adb shell monkey -p $P -c android.intent.category.LAUNCHER 1; sleep 15; adb shell am force-stop $P
F=/data/data/$P/shared_prefs/discord_fat_client.xml
adb shell cat $F                                         # keep what is there
echo '<map><string name="launch_client">phoenix</string></map>' > /tmp/f.xml; adb push /tmp/f.xml $F
adb shell "chown \$(stat -c %u:%g /data/data/$P) $F; chmod 660 $F; restorecon $F"
adb logcat -c; adb shell monkey -p $P -c android.intent.category.LAUNCHER 1; sleep 20
adb logcat -d -s PhoeCord                                # "alive, pid ...", then "engine ready, on the bridge"
adb shell cat /data/data/$P/files/phoecord_loader.log    # the same lines: the log is in the app's own folder
adb shell "grep -E 'libapp|libpcl' /proc/\$(pidof $P)/maps" | head -4
adb shell cat $F                                         # did the old client set it back?
```

**6. An update, in B.** Make the APK a second time with the same `--keystore`, `adb install -r /tmp/beside.apk`: Success. With another keystore Android has to refuse it.

**7. Instead, in B only.** `adb install /tmp/instead.apk`, then steps 4 and 5 with `P=com.discord`. With an untouched Discord there first (`adb install-multiple` of the four files), Android has to refuse it: `INSTALL_FAILED_UPDATE_INCOMPATIBLE`.

**8. What needs the owner's sign-in, in A, later.** Sign in to the second app, Settings, Phoenix, "Switch to Phoenix"; the two lines of step 5 in logcat; PhoeCord's row in the settings; attach a picture, open one, share one out of the app (the renamed providers); a `discord://` link; a notification with the app closed; the normal Discord is still signed in.
