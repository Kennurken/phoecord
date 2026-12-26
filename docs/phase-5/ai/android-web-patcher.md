# PhoeCord on Android without a computer (5.4.8)

The page `phoecord.dev/android`, opened on the phone, downloads Discord's own files, adds `libpcl.so`, and gives back one signed APK. Everything happens in the browser. Nothing is uploaded, and no patched Discord is on any server of mine.

How far each statement goes: **tested** (I ran it), **read** (in code or official pages), **guessed** (neither).

## Decisions

| What | Why |
|:--|:--|
| The desktop's patcher as WebAssembly, not a second one in JavaScript | One set of checks and tests |
| One APK out of base, `config.arm64_v8a`, one density and, if there is one, the language | A browser can't install several APKs at once, and Android's installer opens only one file |
| Two ways: beside the normal Discord (`dev.phoecord.discord`, first and recommended) or instead of it (`com.discord`) | Beside it nothing is uninstalled, and a failure costs nothing |
| A package name under a domain of mine | When Google's developer verification comes, somebody else's name can't be registered by me |
| Discord's certificate is checked on every file, over the whole file, before anything is made of it. No switch turns it off | The files come through a tracker I do not run |
| Every user has a signing key of their own, made without a question and kept in the browser (IndexedDB). Saving it as a file is an offer | One shared key in the repository would let anybody make an "update" for everybody |
| All files must be of one version of `com.discord` | Mixed splits crash |
| The version offered is the newest in `signatures/android-tried.txt`; others carry "not tried yet" | A new Discord often breaks PhoeCord |
| Files come through a worker of mine; when it does not answer, the page shows three links and takes the downloaded files | The tracker leads to Google's servers, which send no CORS header, so a page can't read them by itself |
| `libpcl.so` is served by the site, taken from the newest release at build time | A release file on GitHub can't be relied on to be readable by a page |

## Which files are needed

Base, `config.arm64_v8a` (Phoenix, `libapp.so`) and one density. A bundle from the Play Store marks the last two as required splits; without the density Android has no pictures to draw (read, not checked on Discord's real manifest). The language split is left out when there is none.

## How one APK is made

- `resources.arsc` of the splits is merged into base's, all other entries are copied as they are.
- The manifest loses everything about splits (`isSplitRequired`, `requiredSplitTypes`, `com.android.vending.splits` and so on).
- `libapp.so` needs `libpcl.so` instead of `liblog.so`: nine bytes.
- Alignment to 4 bytes, and 16 KB for libraries. Signature: scheme v2, ECDSA P-256.

Beside the normal Discord also: package, provider authorities, own permissions, task affinities and the label are renamed. Class names stay.

## Memory and time

Tested in Chrome 159 on a PC, headless, with made-up files of 2 × 120 MB from a local server:

| | Time | Most memory of the page's process |
|:--|:--|:--|
| Files picked from the disk | 5 s | 207 MB (50 MB of it before the start) |
| Files downloaded by the page | 7 s | 316 MB |

The files themselves are blobs. On a PC Chrome holds up to 2 GB of them in memory (its browser process grew by 590 MB with the downloads). On Android it holds at most 1% of the phone's memory and puts the rest on the disk, up to 6% of its size (read: `blob_memory_controller.cc` of Chromium). The result is made of slices of the inputs, so it needs no second copy until it is saved. A phone with 32 GB therefore has room for 1.9 GB, and the page needs about 300 MB, then about 250 MB more in Downloads. How long it takes on a phone is not known.

## What the ways break

| What | Beside | Instead | How sure |
|:--|:--|:--|:--|
| Sign-in | a new one | a new one (the normal app has to be uninstalled) | read |
| Push notifications | probably none when the app is closed | the same | guessed: Google ties them to package and certificate, and the certificate is another one in both ways |
| Passkeys, `https://discord.com` links that open the app by themselves | no | no | read in Android's rules: Discord's `assetlinks.json` names its own certificate |
| `discord://` links | Android asks which app | as before | read |
| Providers, permissions | renamed, so both apps can be installed at once | as they were | tested on made-up files |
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

## The worker

`site/worker/apk.js`, deployed at the address in `site/src/lib/android.ts` (`PROXY`). It passes on two routes of the tracker, only for `https://phoecord.dev` and `http://localhost:4321`. Files go through it and are kept in Cloudflare's cache for a while; they are Discord's untouched ones.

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

With Discord's real files, on the Mac. First what needs no phone:

```sh
cargo run --release -p phoecord-android-patcher -- --loader <libpcl.so> --out beside.apk --one-apk beside base.apk split_config.arm64_v8a.apk split_config.xxhdpi.apk split_config.en.apk
apksigner verify --verbose --min-sdk-version 28 beside.apk     # "Verifies", v2 true
zipalign -c -P 16 -v 4 beside.apk | tail -1                    # "Verification successful"
aapt2 dump badging beside.apk | head -20                       # package dev.phoecord.discord, native-code arm64-v8a, a label, icons
aapt2 dump xmltree --file AndroidManifest.xml beside.apk | grep -iE "split|authorities"   # no splits; every authority begins with dev.phoecord.discord
aapt2 dump resources beside.apk | grep -c resource             # about base's number plus the splits'
```

The same with `--one-apk instead` (package `com.discord`). Then the emulator:

1. `adb install beside.apk` with the normal Discord installed: both are there.
2. `adb logcat -c`, start PhoeCord, `adb logcat -s PhoeCord AndroidRuntime`. Pictures and texts have to be there: they come from the merged table.
3. Sign in (Nitro), Settings → Phoenix → Switch to Phoenix, open PhoeCord's page in the settings, switch a plugin.
4. Attach a picture to a message, open one, share one out of the app (providers). A `discord://` link. A notification with the app closed.
5. `adb install -r` of a second APK with the same key: the sign-in stays.
6. The page in the emulator's Chrome: `node scripts/android.mjs --loader <libpcl.so>`, `npm run build`, `npm run preview`, `adb reverse tcp:4321 tcp:4321`, then `http://localhost:4321/android/`. Time it, and look at `adb shell dumpsys meminfo com.android.chrome` while it works.
