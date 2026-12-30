# Phase 5. PhoeCord on Android

It began on 25.12.2026 as a trial: does PhoeCord's code run inside Discord Phoenix on Android, and is it worth making a real PhoeCord Mobile? The answer is yes, and it goes out in 1.6.2 as a beta.

> The rulings are in [`ai/ledger.md`](ai/ledger.md). How to work, and the reverse-engineering rules: [`../phase-3/AGENTS.md`](../phase-3/AGENTS.md).

## Status

25.12.2026: **19 tasks, 15 closed.** 5.1.1 and 5.1.2 are answered; 5.1.3 (loader, patcher) and 5.2.1 (the shared code for Android) are built. 26.12.2026: **it works in an emulator.** Inside Phoenix 359.24 (Android 15, arm64, on an Apple Silicon Mac) the loader starts, the hooks are in, NoTrack answers `/science` and MessageLogger keeps deleted messages. What only a phone can tell is left of 5.1.4: nobody has run it on a real phone with Phoenix yet. **The trial ended with a yes**: stage 5.4 is the way to a version for users.

## Decisions

- Same repository, own crates and own branches. Code shared with the desktop is changed only after asking me, and nothing of Phase 5 goes into 1.6.0.
- Android only (arm64, Android 9 or later). iOS was not part of the trial; whether it can work is 5.5.1, since 26.12.2026.
- No ready Discord APK in our releases or anywhere else of ours: the user's own copy is patched on the user's side.
- 1.6.2 carries Android as an ordinary beta, without a run on a real phone. It needs Discord Phoenix, and so Nitro; 5.1.5 was to end that: it was in 1.6.3 and 1.6.4 and is off since 1.6.5.
- Beside the normal Discord the app is `dev.phoecord.discord`, with the label "PhoeCord".
- An emulator on a PC is good for a first look only: it translates ARM code, so what our hooks do there proves nothing about a phone. On a Mac with Apple Silicon the emulator runs ARM code directly, so there the hooks can be tried too; the last word is still a phone's.

## What is known

- The app's layout, the bridge and how to get in: [`ai/android-facts.md`](ai/android-facts.md), checked against build 361205 in [`ai/android-361205.md`](ai/android-361205.md).
- What on-screen plugins need, the recorder that finds it out, and which plugins are worth bringing: [`ai/android-screens.md`](ai/android-screens.md).
- ClientTheme on Android, which colours it changes and which not: [`ai/android-colors.md`](ai/android-colors.md).
- PhoeCord's badges on profiles: how they come without drawing, what is not known, the steps for the emulator: [`ai/android-badges.md`](ai/android-badges.md).
- iOS: why the app cannot be changed on the user's side, and what works through our proxy: [`ai/ios-facts.md`](ai/ios-facts.md).
- A new Discord for Android, from the notice to the list of tried builds: [`ai/android-new-build.md`](ai/android-new-build.md).
- ReviewDB's section in profiles, how it knows whose profile it is, the steps for the emulator: [`ai/android-reviewdb.md`](ai/android-reviewdb.md).
- Building the Phase 5 crates on Windows: [`ai/android-build-windows.md`](ai/android-build-windows.md).
- Requests and the gateway pass through a bridge between Rust and Java. Neither NoTrack nor MessageLogger needs an address in Discord's library: both work at the bridge, and both run in the emulator.

- The interface of Phoenix on phones is the system's own, not GPUI. The logic in Rust is shared with the desktop.
- By the layers in [`../PLUGINS.md`](../PLUGINS.md): 41 network plugins could move almost as they are, 48 only in their network part, 106 on-screen ones would have to be written anew. This is an estimate from the code; what runs today is in [`ai/android-plugins.md`](ai/android-plugins.md).

## Tasks

**This table is the only place task status is tracked.** Code merged = task closed; a task that only finds something out is closed when its answer is written down.

### Stage 5.1. Does it work at all

In this order: each task needs the one before it.

| Task | What | Who | Status |
|:--|:--|:--|:--|
| **5.1.1** | Discord's Android app taken apart: which library holds Phoenix, for which processors, how it is loaded, how the interface talks to it; the version written down | ken | ✅ [`ai/android-361205.md`](ai/android-361205.md) |
| **5.1.2** | The way for the network plugins. First the bridge between Rust and Java: do requests and the gateway pass through it, can they be read and changed there. Only if not: our locators for the gateway and the requests on that library. The answer: go on or stop | ken | ✅ go on: [`ai/android-361205.md`](ai/android-361205.md) |
| **5.1.3** | The loader for Android: our library starts inside Discord and writes a log; a program that patches the user's own APK and signs it with all its splits | ken | ✅ closed (2026-12-25): `phoecord-loader-android`, `phoecord-android-patcher` |
| **5.1.4** | The first start on a real phone: install over USB, start, logs back to ken. In an emulator with a Nitro account it all works: [`ai/android-359024-live.md`](ai/android-359024-live.md). On matvee's phone (Galaxy S24+, Discord 359.20) the patched app installs, starts and signs in; Phoenix did not start without Nitro, so the loader is not checked on a phone yet ([#1351](https://github.com/Nanda070/phoecord/issues/1351)) | matvee; the last step: Nanda, on his own phone | open |
| **5.1.5** | Phoenix without Nitro: the patcher makes the app choose Phoenix by itself, as the desktop loader already takes its access gate away. First by hand: is the switch `launch_client` = `phoenix` enough, does the old client set it back, is there a second check inside Phoenix or on the server | ken | open again (2026-12-27): the patcher makes the app choose Phoenix on 359024 and 361205, but after the sign-in an account without Nitro gets "No Access", and "Switch Back" does nothing, since the patched reader ignores what it writes ([#1445](https://github.com/Nanda070/phoecord/issues/1445)). The patch is off since 1.6.5. The reader now respects a written `legacy`, so "Switch Back" works. Left: answer the access check from our loader. `ai/android-no-nitro.md` |

### Stage 5.2. First plugins

Split among people after 5.1.

| Task | What | Who | Status |
|:--|:--|:--|:--|
| **5.2.1** | The shared code (Plugin API, network plugins) builds for Android without the desktop's interface | ken | ✅ closed (2026-12-25): [`ai/android-361205.md`](ai/android-361205.md) |
| **5.2.2** | Three to five plugins, first NoTrack and MessageLogger | ken | ✅ closed (2026-12-26): both work in the emulator, [`ai/android-359024-live.md`](ai/android-359024-live.md) |
| **5.2.3** | The simplest way to switch plugins on and off on the phone: `/phoecord plugins` and `/phoecord toggle` in any chat, as on the desktop; after two starts in a row that crashed, the plugins go off by themselves | Nanda | ✅ closed (2026-12-26), works in the emulator: [`ai/android-359024-live.md`](ai/android-359024-live.md) |

### Stage 5.3. The decision

| Task | What | Who | Status |
|:--|:--|:--|:--|
| **5.3.1** | PhoeCord Mobile or not: what worked, what the upkeep costs, what users asked for in the poll | Nanda | ✅ yes (2026-12-26): PhoeCord supports Android, stage 5.4 |

### Stage 5.4. PhoeCord for Android

From the trial to something a user can install.

| Task | What | Who | Status |
|:--|:--|:--|:--|
| **5.4.1** | PhoeCord's page inside Discord's own settings, with a switch for each plugin and its options. `/phoecord` stays as the way in when the page breaks | Nanda | ✅ closed (2026-12-26): the page and the switches (#1382), the options (#1391); both work in the emulator |
| **5.4.2** | The network plugins: which of the 39 work over the bridge as they are, switched on in groups, each group tried live. First what they lack here: requests of our own to Discord and frames to the gateway | ken (since 30.12.2026; before: Nanda) | in work: 42 plugins can be switched on, with ReviewDB. The first 24 ran together in the emulator for half an hour without a crash (#1385, #1391). All 41 of today ran together for 15 minutes on 26.12.2026, also those that ask Discord or another site first. KeywordNotify and RelationshipNotifier run (#1407), but no notification was seen yet. Frames to the gateway go out, and `IDENTIFY` asks for the full `READY` (30.12.2026, seen in the emulator); VoiceRejoin is on the list, not tried in a call |
| **5.4.3** | What on-screen plugins need: message menu, profile, message box, colours. Then a list of the plugins worth writing anew | Nanda | ✅ closed (2026-12-26): the message menu (#1425), hiding (#1422, #1437), badges (#1423) and ClientTheme (#1424, #1432) work in the emulator; ReviewDB (#1431) is off by default and was not seen in a profile yet |
| **5.4.4** | Installing without a command line: the user's own Discord is patched, signed and installed on the user's side, and updated without signing in again | Nanda; the check on a real phone: matvee | ✅ closed (2026-12-26): the patcher signs by itself, without the Android SDK and Java (#1380); the installer page (#1386, #1399) installed and updated Discord on matvee's phone through an ADB server; Samsung phones over USB alone work without one since #1415, seen on the same phone on 2026-12-29 with 1.6.3 (an update, not a first install). The release packages carry the library (#1444) |
| **5.4.5** | CI builds the Android loader and patcher and runs their checks, so that desktop work cannot break them unseen | Nanda | ✅ closed (2026-12-26): the job "Android loader" in `ci.yml` |
| **5.4.6** | A new Discord build on Android: how we notice it, what is checked, what a user sees when we do not know the build yet | matvee | ✅ closed (2026-12-26): the check, its command and the installer ([`ai/android-new-build.md`](ai/android-new-build.md)); a message on the phone is for later |
| **5.4.7** | The guide, the FAQ and the site in three languages, and the first release with Android in it | Nanda | ✅ closed (2026-12-26): the guide, the wiki topic and the FAQ, out with 1.6.2 (#1396) |
| **5.4.8** | Installing without a computer: a page of phoecord.dev, opened on the phone, patches Discord in the browser and gives back one APK, beside the normal Discord or instead of it. Everybody has a signing key of their own, and Discord's signature is checked before patching | Nanda | ✅ closed (2026-12-26): phoecord.dev/android (#1426). Beside the normal Discord it starts in the emulator; instead of it was not tried ([`ai/android-web-patcher.md`](ai/android-web-patcher.md)) |

### Stage 5.5. iOS

| Task | What | Who | Status |
|:--|:--|:--|:--|
| **5.5.1** | Can PhoeCord work in Discord for iPhone: is Phoenix in the app, is there a bridge as on Android, how our code gets in, which hooks iOS leaves without a jailbreak, what a user has to do. The answer: go on or stop, in [`ai/ios-facts.md`](ai/ios-facts.md) | jinjer | ✅ closed (2026-12-27): changing the app is "stop, for now"; through our proxy on a computer the untouched app works in the old client, Phoenix not tried |
| **5.5.2** | The network way in Phoenix on the iPhone: does it connect or pin, do requests and the gateway pass, does MessageLogger work, what happens when the proxy goes away. `phoecord dev phone` is made for it | jinjer | in work: in the old client all of it works (27.12.2026), and 37 plugins, also all switched on together (29.12.2026) ([ios-plugins.md](ai/ios-plugins.md)); Phoenix waits for an account with full Nitro |
