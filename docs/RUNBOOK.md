# What to do when something breaks (runbook)

Checked against code: sections 2a, 2b and 3h on 2026-12-10 (0.9.8), 3h's build status and section 3's gate-only row on 2026-12-11 (0.10.3); the rest at `a965f75`, 23.11.2026. Whoever re-checks this document against the code updates this line (rule in `AGENTS.md`).

Short steps for when PhoeCord stops working on someone's machine: how to find out what broke and what to do. Living document: a new kind of breakage or a new diagnostic goes here, in the same commit.

Related: [`CODE_MAP.md`](CODE_MAP.md) for where things live; [`GOVERNANCE.md`](GOVERNANCE.md#secrets) for keys; [`SECURITY.md`](../SECURITY.md) for anything that looks like a leak.

---

## 0. The first two minutes

```bash
phoecord selftest          # REST + Gateway against the real Discord, no login
phoecord paths             # where config, CA and logs are
phoecord plugins           # which plugins are on
```

Run with more logging: `PHOECORD_LOG=phoecord=debug phoecord run`.

What to look at in the log: `refused a connection`, `gateway:`, `config not reloaded`, `no certificate for`, TLS errors (`UnknownIssuer`, `BadCertificate`), panics.

Write down right away: when it started (UTC), Discord client and version, PhoeCord version, what the user sees, what the log says. Then an incident report (§6) if it affects more than one person.

## 1. Discord does not connect at all

| Symptom | What to do |
|:---|:---|
| Discord shows "connecting" forever | Is the proxy running (`phoecord run`)? Is the port free (`listen` in `config.toml`)? |
| TLS / certificate errors in the client | CA not trusted: `phoecord trust`. On Linux, NSS `certutil` must be installed; Flatpak and Snap have their own NSS databases |
| Works in the browser, not in the app | The app was started without the proxy: quit Discord fully and use `phoecord launch` |
| Breaks after enabling a plugin | Disable it (`phoecord disable <id>`), reproduce, attach the debug log to an issue |

## 2. Plugins do nothing

| Symptom | What to do |
|:---|:---|
| A Gateway plugin does nothing | Gateway plugins start on reconnect: press Ctrl+R in Discord |
| Config change ignored | Look for `config not reloaded` in the log: the TOML has an error |
| `phoecord dev console` cannot attach | "No dev token": the proxy is not running (start `phoecord run`). "refused the dev token": the proxy was restarted after the console opened; open it again. The console shows only events a plugin runs, and `replay` only events seen while it was attached |
| ForceOwnerCrown shows no crown, or ShowHiddenThings no ⏱, in the member list (Phoenix 2.0.x) | The marks are drawn for the server the server list has open. `loader.log`: `open server: <id>` on each switch is the server read; `open server: none` is Home; `open server: off (…)` means the locator (`phoecord sigs`: `open server`) missed on this build and the marks stay hidden; `open server: unknown (…)` means the words read are not the expected `Option`: a layout change, report it with the line; `open server <id>: owner unknown, no crown there (…)` means the names model has no `owner_id` for that server; the loader then asks the proxy once (`owner.get`) and logs `owner of server <id>: learnt from the proxy` or why not (the proxy's `phoecord.log` says whether it asked Discord). `phoecord.log` `READY: N server(s) [ids] …; held but not in READY: [ids]` lists the servers the client's cache held that the gateway did not carry; the proxy then fetches each over REST (`server <id>: not in the gateway, fetched over REST: owner …, N channel(s), own member …`, or the status Discord answered) so PermissionsViewer, the channel menu and the crown know it. Read `gateway observer: READY: N server(s), M with an owner, …; without an owner: [ids]` and `GUILD_CREATE <id>: owner NO …` to see what the gateway gave for that server, and report them |
| ForceOwnerCrown shows no crown, or ShowHiddenThings no ⏱, in the member list (Phoenix 2.0.x) | The marks are drawn for the server the server list has open. `loader.log`: `open server: <id>` on each switch is the server read; `open server: none` is Home; `open server: off (…)` means the locator (`phoecord sigs`: `open server`) missed on this build and the marks stay hidden; `open server: unknown (…)` means the words read are not the expected `Option`: a layout change, report it with the line; `open server <id>: owner unknown, no crown there (…)` means the names model has no `owner_id` for that server (the gateway never gave one and no `GET /guilds/{id}` / `/users/@me/guilds` answer passed the proxy): report the line |
| TypingTweaks (Phoenix): the "X is typing" line has no avatars or colours | Switch the plugin on with the card's switch in PhoeCord's Plugins page (the cog only opens its settings), then restart Discord. `loader.log` at start: `typing line: off, TypingTweaks is not switched on …` (it is off), `typing line: TypingTweaks on (typing view shift …, avatars …)` (it runs), `typing line: off (…)` (a client function was not found: the reason is named). While someone types, `typing line: not drawn, …` names why once (a layout it does not read, a typer its names model has not seen yet: it learns names from the gateway at start, so restart after switching on; no element to replace) and `typing line: drew N typer(s) …` says it worked |
| A WASM plugin is disabled | (1.3) It hit a time or memory limit or panicked: the log names the plugin |
| rmcord (Phoenix): no "🗑 rmcord" button in the title bar | The button is set up when Discord starts with rmcord on: switching rmcord on later needs a restart of Discord. `loader.log` says `title bar buttons: on the title bar (rmcord)`; `title bar buttons: off (...)` names the missing client function or why it was turned off, `title bar buttons: no redraw (...)` means it shows only when the title bar is drawn again (resize the window) |
| rmcord: "Delete My Messages" left messages | The run's last line in `%APPDATA%\phoecord\phoecord.log` (`rmcord: Deleted N message(s) ... Left M: ...`, also its toast and `/phoecord rmcord action:log`) says how many stayed and why: the client's notices and messages Discord refuses (no access or no right, a locked archived thread) cannot be deleted; "the search listed but never returned" means Discord's search index did not catch up within about five minutes: run it again later |
| PinDMs (Phoenix): the category headers overlap or stretch the DM rows, or a collapsed category leaves empty rows | The DM list gives every row one height (not checked live, 2.5.1). Set `categoryHeaders = false` under `[plugins.pin_dms]` in `config.toml` and restart Discord: the pinned DMs are then only moved up with a 📌, as before. `loader.log` says `pin_dms: category headers on DM rows on` or `pin_dms: pin on DM rows on`; `category headers without clicks (...)` means the headers are drawn but a click on them does nothing |

## 2a. Known issues of the client

| Symptom | What to do |
|:---|:---|
| Go Live still offers no 1080p, 1440p, Source or 60 FPS with FakeNitro on | Read `loader.log` for `fake_nitro: enableStreamQualityBypass on (rva ...)`. `off (locator missed ...)` or `off (the site holds ...)`: this build's table was not found or has other bytes, send the line. `on` and still capped: the client's picker is open, so it is Discord's servers (or the Go Live encoder limits of your PC); say so in the report, with the picked preset and what the viewers got. The setting needs a client restart, and it is the table in the client's memory only: off and restart gives back Discord's own gates |
| Phoenix (any build): a click (left or right) on a member-list row opens no profile and no menu | It is the client's, not PhoeCord's: seen with `--gate-only` too, where the access gate is the only hook. Use a message author or a DM instead |

## 2b. Is it a PhoeCord hook? `PHOECORD_SKIP`

A debug switch: it leaves parts of the loader out of one launch. Quit Phoenix and `phoecord`, then:

```powershell
$env:PHOECORD_SKIP="observer,patches"; phoecord launch --channel phoenix
```

Names, comma-separated: the view renders (`app_render`, `profile_render`, `message_row_render`, `member_row_render`, `dm_row_render`, `composer_render`, `typing_render`, `account_panel_render`, `server_list`), `observer`, `context_menu`, `patches` (the other hooks and byte patches), `voice_card`, `owner_crown`, `open_server` (the member list's crown and timeout mark then stay hidden). `loader.log` says `PHOECORD_SKIP: leaving out …`. Skip everything first; if the problem stays, it is not one of these. Otherwise halve the list until one name is left. Remove the variable afterwards (`Remove-Item Env:PHOECORD_SKIP`).

## 3. After a Discord update

| Symptom | What to do |
|:---|:---|
| Network plugins broke | Run `phoecord selftest`; a Gateway encoding/compression change shows up there. Fix in `phoecord-proxy::codec`, not in plugins |
| Discord opens without plugins after an update (gate-only) | Expected degradation: the new build does not pass `phoecord check`, so it starts gate-only until a PhoeCord update supports it (3h) |
| Many hooks of a known build are off (context menus, element builders, `client_state`: `no signature for this build`) | `loader.log` says `hot-fix table <file> for <build> has N entries, the built-in had M; the built-in entries it leaves out stay off`: a file in `%LOCALAPPDATA%\PhoeCord\signatures` replaces the compiled-in table of that build with a smaller one (2.2.10: a hot-fix table replaces the whole built-in table). Remove the file, or give it the whole table; `phoecord signatures list` shows what is installed |
| Loader missing after a Discord update (Windows, `setup --loader`) | Discord updated into a new `app-x.y.z` folder. Start Discord with `phoecord launch` (or let autostart run): it copies `version.dll` into the newest folder first. If it does not, read the warning `run`/`launch` print: `version.dll` missing next to `phoecord` (reinstall PhoeCord), no `app-x.y.z` build, or the copy failed (quit Discord fully: a running client keeps the old DLL locked) |
| `setup --loader` on Desktop Phoenix (Windows) | Nothing is copied: `phoecord launch --channel phoenix` injects `version.dll` from beside `phoecord` or its `loader` folder, and `setup` only checks it is there. Do not copy `version.dll` next to Phoenix's `Discord.exe` by hand: it is not tracked, `uninstall` leaves it, and Phoenix started from its own shortcut does not load it |
| "belongs to another program": a foreign `version.dll` is in the way | Another tool put its own `version.dll` in the `app-x.y.z` folder; PhoeCord never overwrites a file whose hash it did not record. Decide which one you want: remove or rename the other file, then `phoecord launch` installs PhoeCord's. `uninstall` likewise leaves a `version.dll` that is no longer the one PhoeCord wrote ("changed by another program") |
| The loader cannot reach the proxy (Windows) | `%LOCALAPPDATA%\PhoeCord\loader.log` says `ipc: no proxy reachable on \\.\pipe\phoecord-S-1-5-… (…); giving up`: the client was started without `phoecord run` / `launch` running (or the proxy runs as another Windows user). Nothing is broken: network plugins need the proxy anyway, and the loader retries five times in about 22 s. Start the client with `phoecord launch`; the proxy log then shows `loader connected: build …`. `ipc: reported to the proxy (attempt N)` in `loader.log` is the success line. If the proxy log says `loader IPC is off: cannot create …`, another `phoecord run` already owns the pipe (or another user took the name): stop it and start again |
| `loader.log`: "warning: Discord build … is older than / newer than / not the build this PhoeCord supports" (Phoenix) | The running Phoenix is not the build in `signatures/discord.json` (the loader only compares). What matters is whether `signatures/phoenix.toml` has a table for it: without one it starts gate-only (see 3h) |
| A Phoenix build does not download | The card or `launch` says why. No connection: the next try resumes from `<data>/phoenix-update/discord/<version>.distro.part`. Hash mismatch: the file was deleted, try again. Disk full: the package plus its files need about four times its size. The background download writes `<data>/phoenix-update.log`; "another download is running" for more than an hour means a dead process left `<data>/phoenix-update.lock` (it is ignored after an hour) |
| Client crashes on start with the loader installed | Remove the loader (`phoecord-installer`, "Uninstall") and file a bug with the client version: a hook is wrong |

## 3h. A new Discord build

PhoeCord supports the latest Discord Phoenix **Stable** (2.0.101321, the default) and **Canary** (2.0.101329); since 0.10.0 every hook is found structurally (111 of 111 on both, no signature table). Development builds (0.1.0.2498, 2.0.101081) are not supported. Known (2026-12-11, 0.10.3): Canary builds newer than 2.0.101329 open gate-only until they are supported (task 2.4.32: Canary 2.0.101441 finds 93 of 111, its message menu needs a new hook site); PhoeCord's menu entries are separate lines, not one submenu yet (task 2.4.33). What a user sees, and what to do:

- **How users get Phoenix.** First choice: Discord's early access, inside ordinary Stable Discord: User Settings, **Phoenix**, **Switch to Phoenix** (Discord restarts into it; switching back is in the same place; it applies to this device). Discord installs it to `%LOCALAPPDATA%\Discord\phoenix-<version>\Discord.exe` with its data in `%LOCALAPPDATA%\Discord\phoenix`, and its own launcher picks it from `%LOCALAPPDATA%\Discord\launcher_settings.toml` (`distribution = "phoenix"` or `"app"`). Fallback for users with no **Phoenix** page in their settings: PhoeCord's own install (next point).
- **Which Phoenix PhoeCord uses.** The early-access one is the default Phoenix: PhoeCord loads in it only through `phoecord launch --channel phoenix`, which starts the newest `phoenix-<version>\Discord.exe` in place and injects the loader: the **Discord Phoenix (PhoeCord)** shortcut (Start menu and desktop; `setup`, `run` and `launch` make it again if it is gone). A `version.dll` beside Phoenix's exe does not work (live check 2026-12-11: Phoenix resolves its static imports from System32 only, it loaded `C:\Windows\SYSTEM32\version.dll`, nothing in `loader.log`); the 0.10.x build that placed one is cleaned up by `phoecord uninstall`. The GUI calls it **Discord Phoenix**; a Phoenix anywhere else (PhoeCord's own `%LOCALAPPDATA%\DiscordPhoenix\app` from 0.10.0 and 0.10.1, or a folder chosen with **Choose folder…**) is **Discord Phoenix (installed somewhere else)** and keeps working as before, including its shortcut (when both exist, that one is named "Discord Phoenix (PhoeCord, other install)"). The two have separate data: signing in once in the early-access one is normal. The Install tab shows the install card only when no Phoenix is found at all: first the early-access steps and **Check again** (a rescan), below it PhoeCord's own install.
- **After Discord updates Phoenix.** Discord puts the new version in a new `phoenix-<version>` folder. Nothing to do: the shortcut starts the newest one (PhoeCord places nothing there). A build PhoeCord does not support yet (it does not pass `phoecord check`) starts gate-only, without plugins, until a PhoeCord update (check the build watch, below). If PhoeCord is missing after an update: close Discord fully (also from the tray), start it with the shortcut, open the PhoeCord app and press **Check again**, then read `%LOCALAPPDATA%\PhoeCord\loader.log` and `%APPDATA%\phoecord\phoecord.log`.
- **No Phoenix at all.** The app's Install tab shows **Install Discord Phoenix** (Stable or Canary); in a terminal, `phoecord phoenix install [--release stable|canary]`. The newest package goes into `%LOCALAPPDATA%\DiscordPhoenix\app` after its SHA-256 matched Discord's manifest (a folder there without a client is renamed `app.old`), with Start menu and desktop shortcuts that run `phoecord launch --channel phoenix`; `phoecord uninstall` removes the shortcuts, not Discord.
- **Linux (3.4.5, VM-tested on Arch; not released, nothing on screen until 3.4.4).** Discord's early access puts Phoenix in `~/.config/discord/phoenix-<version>/` (also `discordptb`, `discordcanary`, `discorddevelopment`; Flatpak: `~/.var/app/com.discordapp.Discord/config/discord`): a `Discord` shell script and `bin/discord-phoenix`, the ELF PhoeCord starts (`LD_PRELOAD` with `libphoecord_loader.so`, task 3.4.3). With no Phoenix, `phoecord phoenix install` (or the app's install card) downloads Discord's Linux package (manifest `platform=linux`) into `~/.local/share/phoecord-phoenix/app` and lists it in `clients`. The entry **Discord Phoenix (PhoeCord)** in `~/.local/share/applications/` runs `phoecord launch --channel phoenix` (`setup`, `run` and `launch` make it again if it is gone; `uninstall` removes it). `phoecord` finds the loader beside itself, in `loader/`, or in `/usr/lib/phoecord-installer/` (the `.deb` and `.rpm`). If nothing is found: `phoecord setup --loader` says where it looked. A Flatpak Phoenix is listed but starting it from outside the sandbox is untested.
- **Which build starts.** `phoecord launch --channel phoenix` follows `[phoenix] release` (`stable`, the default, or `canary`; `--release stable|canary` for one launch; `--build latest` downloads the newest first). The candidates are the installed build, when it is that release, and the builds kept in `%LOCALAPPDATA%\DiscordPhoenix\phoecord-builds\<version>`. The newest one that passes `phoecord check` with a signature table starts. A newer one that does not is held back ("build … did not pass PhoeCord's check, staying on …"). When none passes, the newest starts, gate-only if PhoeCord downloaded it.
- **Updates.** Each launch starts `phoecord phoenix-update` without a window: it downloads the newest build of the release (checked by the SHA-256 in Discord's manifest) for the next start; its output is `<data>/phoenix-update.log`. `--build latest` downloads first and then starts. The first launch of a release with no build on the PC downloads it before starting. Older builds PhoeCord downloaded itself are removed once a newer one is in use; check results are in `<data>/phoenix-checks/<version>` (redone after a PhoeCord or signature update).
- **Pinning.** `--build <version>` or `--build installed` for one start, `[phoenix] build` (or "Use by default" in the app) to keep one. Choosing a release in the app unpins. Only one runs at a time (Phoenix's own `app.lock`).
- **Data.** Builds of one release share `phoecord-builds\data\<release>\local` and `\roaming` (data a build kept in its own folder moves there); the first download of the installed build's release uses the installed build's data instead. `[phoenix] share_data = true` makes every kept build use the installed data.
- **Full or gate-only.** On a build with no signature table (Discord 2.0.x Stable and Canary), `launch` first runs the structural locators on it (seconds the first time, then cached in `%LOCALAPPDATA%\PhoeCord\locators.json`, which the loader's early hooks read) and prints "This Discord build has no signature table: its hook targets were found from the code". With `[phoenix] gate_only = "auto"` it then starts with every hook when the transport and the settings layouts were found, and gate-only ("has no PhoeCord signature table yet, so it starts gate-only": the access screen bypassed, plugins off) when they were not. `--full` (or Settings › Gate-only start › Never) tries every hook anyway; a hook whose target or layout is not found stays off and `loader.log` names it (`context menu: off (…)`, `settings page: off (…)`, `view wrap: …`). `phoecord sigs <exe>` lists the layouts read from the code ("Struct layouts the hooks read"). The message menu's anchor is told by its element id `copy-link` where the build gives no return address for it (Canary 2.0.101329).
- **Moving off Development.** A `[phoenix] build` that names a Development build is cleared and the release set to `stable`, with a notice shown once. Nothing of the Development build or its data is deleted.
- **The build watch.** `.github/workflows/discord-watch.yml` runs daily (and by hand from the Actions tab): it reads the Stable and Canary manifests (`https://discord.com/api/updates/distributions/phoenix/manifests/latest?channel=<c>&platform=win&arch=<x64|arm64>`), skips builds it checked before (kept in the Actions cache), downloads a new one, checks its SHA-256 and runs `phoecord sigs` on it. When locators miss it opens or updates the issue "Discord build <version>: N/M locators (<release>)". When all are found on a Stable build that `signatures/phoenix.toml` has a table for, it opens a PR pointing `signatures/discord.json` at it.
- **A red watch issue.** Nothing breaks for users: they stay on the previous build that passes. Take the missed locators to `phoecord sigs` on the exe (the issue says which build), fix each with a second route (ARCHITECTURE, "Surviving a new Discord build"), then write the build's signature table and per-build layouts.
- **Signed out after going back.** On its first start a Discord 2.0.x build moves `accounts.json` and `session.json` from `%LOCALAPPDATA%\DiscordPhoenix` to `%APPDATA%\DiscordPhoenix` (and leaves `.roaming-moved`), so 0.1.0.2498 then starts signed out (live, 2026-12-09). `phoecord launch` puts the missing files back before a 0.x build starts, and merges the UI and voice settings 2.0.x moved to `roaming_prefs.json` (zoom, sidebar width, volume) back into `device_prefs.json` without overwriting a key ("put back … that a Discord 2.0.x build had moved"). By hand: copy `%APPDATA%\DiscordPhoenixccounts.json` (and `session.json`) into `%LOCALAPPDATA%\DiscordPhoenix` while Discord is closed.
- **Checking a build by hand.** Unpack its `full.distro` (a brotli tar; the client is `files/<runtime_executable>` from `files/discord-packaging.json`) and run `phoecord sigs <exe>`: every structural locator, found or missed with why.

## 3b. Starting Discord through PhoeCord

- Discord restarts in a loop or never finishes "Starting" after `setup`: the CA PhoeCord signs with is not trusted (`run` and `launch` print a warning). Run `phoecord trust`, then restart Discord.
- `phoecord launch --channel canary` (or `stable`, `ptb`). With several clients installed and no `--channel`, `launch` lists them and stops: it never picks one silently.
- If the proxy already runs (autostart), `launch` only starts the client with the proxy flag.
- "address used by another program, not PhoeCord": something else holds the port; change `listen` in `config.toml`.
- `phoecord setup --channel canary` adds a Start-menu shortcut "Discord Canary (PhoeCord)"; `phoecord uninstall` removes it.
- Desktop Phoenix: `phoecord launch --channel phoenix` (shortcut "Discord Phoenix (PhoeCord)") prints one line saying which transport it picked and why: `in-process, no proxy` or `through the PhoeCord proxy`, with the reason (checked now, from the cache, forced, marked failed, no loader, no signature folder, check failed) and the hooks that were not found. `loader.log` then shows `launched with transport …`. To force a mode for one launch: `--transport proxy` or `--transport in-process` (or `[phoenix] transport` in `config.toml`). A build "marked failed" stays on the proxy until a signature update (`phoecord signatures install`); deleting `phoenix-check.json` from the data folder makes the next launch check again.
- No console window (Windows): `phoecord run` / `launch` started from the shortcut, autostart or a double click start again without a window and write to `%APPDATA%\phoecord\phoecord.log` (`phoecord paths` shows the data folder); run them from a terminal to see the output there. A window that stays open means the copy could not start: the first copy then keeps running in it as before.
- Phoenix's own restart (Ctrl+R): `loader.log` says `restart: Phoenix's own restart goes through <phoecord.exe>` at start, then `restart: Phoenix restarts through "…phoecord.exe" launch --channel phoenix --after-exit <pid>` when it restarts (Phoenix 0.1.0.2498 restarts by starting its own exe as `--phoenix-relaunch <pid> <args>`; that spawn is the one replaced); the new process writes its own `launched with transport …`. `restart: off (not started by phoecord launch)` means the loader got into a Phoenix that `phoecord launch` did not start: a restart then comes back without PhoeCord. Phoenix opened from Discord's own shortcut has no loader at all (it is injected by `phoecord launch`, not sideloaded) and writes nothing to `loader.log` (checked live on 0.1.0.2498, 2026-12-10). `restart: a shell or the client itself was started and passed through: app …, line …` names a start the detour let through: when a restart still comes back without PhoeCord, that line says how Phoenix restarted. `restart: could not start …` falls back to Phoenix's own restart (no PhoeCord in the new process); start it again from the "Discord Phoenix (PhoeCord)" shortcut.
- Taskbar pins of Phoenix (#416): `loader.log` says `taskbar: pins of this window start through <phoecord.exe>` once the window's properties are set; a pin made from that window afterwards runs `phoecord launch --channel phoenix`. `taskbar: off (not started by phoecord launch)` means the loader got into a Phoenix that `phoecord launch` did not start: nothing is set. Phoenix opened from Discord's own shortcut or an old plain pin has no loader and logs nothing. `taskbar: off (no main window in 60 s)` or `taskbar: off (… failed: 0x…)` names why the properties were not set; a pin then starts plain `Discord.exe`, without PhoeCord. A pin made before the update, or from a window whose loader is older than 2.4.29, keeps starting plain `Discord.exe`: unpin it and pin a window started by `phoecord launch` again. A build from source does not refresh `version.dll` by itself: copy the new `phoecord_loader.dll` over it before such a test.
- Phoenix context menus (2.3.5, 2.3.11): plugin entries show only in menus whose signatures the build's table has (`message_menu_push`, `message_menu_after_anchor`, `message_menu_build_call`; `<user|channel|server>_menu_push` and `_after_anchor`). `loader.log` says `context menu: hooked (message, user, …)`, then per menu `N PhoeCord entr(y/ies) appended to a <menu> menu section [labels]` and `first click (<plugin>/<entry>)`; `context menu: <menu> menu off (<signature>: …)` means the table lacks one. Entries appended but not drawn: the anchor is the menu's first entry (the labels in that line show it). No entries although hooked: the plugin is off, or the proxy is not running (the entries come from it every 3 s). A click that does nothing visible: the plugin's answer is a local message and the gateway was a plain passthrough when the client connected (fixed: a plugin with menu entries keeps it decoded; restart the client after updating). `holds no channel/message ids` or `anchor holds no ids` means the ids moved in this build: that menu's clicks are not sent. Entry icons (issue #497): `context menu: entry icons on (N client icons)`; `entry icons off, PhoeCord's entries keep the copied entry's (…)` means the structural `menu icon` layout missed on this build (`phoecord sigs <exe>` shows why), so every PhoeCord entry shows the anchor's icon again; `asks for the icon "X", which this client does not have` means that entry is shown without an icon. `context menu: off (no menu layout for build …)`: the build's menu record size is not known to the loader (checked: 0.1.0.2208, 0.1.0.2498). On 0.1.0.2498 the user menu stays off (its ids are not in a native entry, 2.5.1); `view wrap: only the account panel and the window chrome (layouts of build … not adapted yet)` and `settings page: off (no layouts for this build)` say the other surfaces or the settings area wait on that build's offsets.
- Phoenix in-process: what does not work yet, with the line `loader.log` writes for it. Local replies (NoTrack answering `/science` with 204), dropping or changing an outgoing gateway frame, `Host::rest` / `Host::fetch` and a full `READY` (`[phoenix] full_ready`) all work in-process (2.2.2–2.2.4, 2.2.7). A local reply is not applied only when the build has no allocator signature: `http_send: … no allocator for this build, a local reply is not applied; request sent unchanged`. With the `gateway_send_text` signature missing, the encoder fallback cannot drop a frame (`gateway_send: dropping an outgoing frame is not applied in-process …`) and does not see `IDENTIFY`, resume or the heartbeat. Gateway frames a plugin queues itself (outside a client frame) have no way out: `no way to send: gateway frames plugins queued are dropped`. Each hook logs its first call (`http_poll: first poll seen` and the like), so a hook that installed but never saw traffic is easy to spot. If any of this matters to you, launch with `--transport proxy`.
- Phoenix through the proxy, the loader's UI has no data (2.4.28): on a launch that is not in-process (0.1.0.2498 always, the in-process transport cannot start there), `loader.log` says `gateway observer: read-only gateway inflate hook installed; the loader's plugins see dispatches, the proxy keeps the wire`. The loader then runs a read-only copy of only the plugins that feed on-screen parts (`phoecord_plugins::OBSERVER_PLUGINS`), enabled as `config.toml` says and followed within a second of a change (`gateway observer: config.toml changed, N plugin(s) on (…)`); `gateway observer: config.toml cannot be read (<err>); every plugin is off until it is fixed` is logged once when `config.toml` is broken at start: the hook is in, nothing is on, and the plugins come on within a second of the file parsing again (no restart); `gateway observer: …; keeping the settings in force` means a later change did not parse and the last good one stays. `gateway observer: off (<reason>)` means no hook: the `gateway_inflate` locator did not match this build, the hook set was poisoned, or the hook did not install; the proxy and every other part keep working, but those parts have no data. The observer never changes or sends anything and does not run MessageLogger (its rows are in-process only). It only sees gateway dispatches: what a plugin learns from a REST answer (a channel's history, a profile) is missing on the proxy transport.
- CallTimer's hover card (P.25, 0.1.0.2498): `loader.log` says `call timer: hover card on`, or `no hover card (…)` with the reason. `PHOECORD_RE_VOICE_ROW=1` set before `phoecord launch` also logs `voice row probe: r8=… r9=… in_voice=…` for each row built; `r9` should be a user id and `in_voice=yes` for someone in voice.
- Phoenix message rows (2.3.4, MessageLogger, in-process): `message rows: unstyled (…)` in `loader.log` means a style signature (`element_style`, `element_group`, `element_style_default`, `rust_alloc`) did not resolve: deleted rows are not struck through and the earlier versions are always shown. `message rows: off (…)` or `view wrap: message_row_render off (…)` means no row is marked at all, and MessageLogger writes its marks into the message's text instead. Once `view wrap: on (… message_row_render …)` is logged the plugin leaves the text alone; if rows then show nothing, switch to `--transport proxy`, which marks the text.

macOS 13 (Ventura) or later is required (the client starts with `open --env`).

### macOS: "Operation not permitted" / `installer.db` / "Installation paused"

`launch.log` (`~/Library/Application Support/phoecord/`) shows `Reading .../discord/settings.json: Operation not permitted` or `unable to open database file: .../installer.db`, and Discord's updater says "Installation paused". macOS (TCC) denied a client that PhoeCord started as its own child. Fixed in 0.5.1: the client is started with `open -n -a`. On 0.5.0: update PhoeCord; or allow PhoeCord under System Settings, Privacy and Security, App Management / Full Disk Access, then start Discord again.

### macOS: "PhoeCord is damaged and can't be opened"

The `.app` had no valid signature (0.5.0). From 0.5.1 it is ad-hoc signed and macOS shows "unidentified developer": System Settings, Privacy and Security, **Open Anyway**. On 0.5.0 run `xattr -dr com.apple.quarantine /Applications/PhoeCord.app`, or install 0.5.1.

## 3c. VPN, zapret, a blocked network

Discord works without PhoeCord but not through it: the proxy connects to Discord itself, outside your VPN app's or zapret's per-app rules. Set `upstream = "socks5://127.0.0.1:1080"` (or `http://host:port`) in `config.toml` to send PhoeCord's connections through the same tunnel; `phoecord selftest` checks it. Credentials in the upstream address are not supported.

## 3a. Running checks from inside another app

If you start `phoecord` from a packaged (MSIX / Store) app, for example the Claude desktop app's terminal, Windows redirects its AppData and HKCU writes into that app's private cache: setup seems to work but nothing lands in your real profile. Run PhoeCord from a normal terminal (Windows Terminal, PowerShell from the Start menu).

## 3d. Antivirus or SmartScreen blocks PhoeCord

Release binaries are not code-signed (no publisher certificate; only `SHA256SUMS` is signed, with the owner's minisign key), so Windows SmartScreen shows "Windows protected your PC" (click **More info**, **Run anyway**) and macOS Gatekeeper blocks the first start (right-click, **Open**). First check the file against `SHA256SUMS` from the same release (`Get-FileHash <file> -Algorithm SHA256` on Windows, `shasum -a 256 <file>` on macOS, `sha256sum -c SHA256SUMS --ignore-missing` on Linux), and `SHA256SUMS` itself with `minisign -Vm SHA256SUMS -p crates/phoecord-installer/update-key.pub`. If the hash matches and Defender still quarantines `version.dll`, it is a false positive: tell Nanda the release and the detection name, so the file is (re)submitted to Microsoft ([`GOVERNANCE.md`](GOVERNANCE.md#releases)). If the hash does not match, do not run it and report it privately (§5).

## 3e. A release run failed

- `tag matches Cargo.toml` failed: the tag and `[workspace.package] version` differ. Delete the tag, merge a version bump, tag again.
- A build or installer job failed: nothing was published (publishing waits for every job). Fix on `main`, delete the tag and push it again.
- `publish the release` failed after the release was created: delete the half-made release on GitHub, then re-run the failed job.

## 3f. Installing and updating PhoeCord

Which file to install: `PhoeCord_<version>_x64-setup.exe` (Windows), `PhoeCord_<version>_aarch64.dmg` (Mac, Apple Silicon only since 0.10.1; an Intel Mac builds from source), `PhoeCord_<version>_amd64.deb` (`sudo apt install ./<file>`, Debian/Ubuntu/Mint) or `PhoeCord_<version>_x86_64.rpm` (`sudo dnf install ./<file>`, Fedora/openSUSE). Other Linux distributions use the `phoecord-*-linux-x86_64.tar.gz` archive, which has the CLI only.

An installed copy updates itself (2.4.5): it checks GitHub once a day, downloads and verifies the new installer, and installs it at the first of these: the next start of the window or of `phoecord run`; the next `phoecord launch` (the "Discord Phoenix (PhoeCord)" shortcut) while no Discord runs, which hands over to the setup and has the new build start Discord (`/LAUNCHCLIENT` → `phoecord resume-launch`, arguments kept in `updates/relaunch.json` for 15 minutes; a failed setup still starts Discord with the old build); or a running `phoecord run`, which looks again every 6 hours and installs once no Discord is running and no loader is connected (ruling 2026-12-11). On Phoenix, Discord shows a toast once after an update ("PhoeCord updated to …" with the release link) and once per version while one waits ("PhoeCord … is ready"). The window's Settings shows the version and the last update error; `phoecord upgrade` checks now and says what it found. `updates/state.json` in the data folder holds the state (`last_check`, `pending`, `applied` with the window's `shown` and Discord's `toast_shown`, `ready_toast`, `error`); deleting the `updates` folder makes the next start check again from scratch.

| Symptom | What to do |
|:---|:---|
| "the update was refused: … does not match its line in SHA256SUMS" | The download is not what the release lists: a broken download, a proxy or antivirus rewriting it, or a release that was changed. Nothing was installed. Run `phoecord upgrade` again; if it still fails, report it privately (§5) with the release and the file name |
| "the release has no …" / "the release has no SHA256SUMS" / "… is not listed in SHA256SUMS" | The release is missing that file (a failed or half-finished release run, §3e). Nothing was installed; the next daily check tries again |
| "SHA256SUMS.minisig does not verify with PhoeCord's key" / "… was made for another release" | The release list is not signed by the owner's key for that version: a release changed after signing, or published by someone without the key. Nothing was installed. **Report it privately (§5) at once**, with the release |
| "the release has no SHA256SUMS.minisig" | The release was published without the owner's signature (a step of `scripts/sign-release.ps1` skipped). Nothing was installed; tell Nanda |
| "this build has no update signing key" | A build from a tree without a key in `update-key.pub` (a source build before the key was made). It never updates itself; install a release by hand |
| "the update check failed: …" | GitHub could not be reached (offline, blocked, rate limit). Nothing to do; it tries again the next day. Behind a VPN or zapret, note that the update check does not use `upstream` |
| Linux: "Open the PhoeCord window to install it" in the proxy log | `phoecord run` cannot ask for the administrator password. Open the PhoeCord window: it runs `pkexec dpkg -i` / `pkexec rpm -U` and asks for it. If you cancel, the window opens anyway and asks again next time |
| Windows: the setup says a file cannot be written | A `phoecord.exe` is still running from the install folder. The setup runs `phoecord stop` and then ends `phoecord.exe` processes; if one survives (another user's, or an elevated one), quit Discord and PhoeCord and run the setup again |
| macOS: the update did not go in, "moving … aside" or "putting the new … in place" | PhoeCord could not write next to `PhoeCord.app` (an account without rights to `/Applications`). Install the new `.dmg` by hand, or move the app to a folder you can write |
| "PhoeCord … is downloaded; it installs when no Discord is running" in `phoecord.log` | The shortcut was used while a Discord (any channel, with or without PhoeCord) was open: nothing is installed under a running client. Close every Discord and start it again from the shortcut, or wait for the running proxy to install it once Discord is closed |
| The shortcut opened nothing after an update | The setup took over and failed before `.onInstFailed`, or `updates/relaunch.json` was older than 15 minutes. Start the shortcut again; `phoecord upgrade` shows the last error. After two failed tries a download waits for `phoecord upgrade` and launches are no longer held up |
| Updates should not happen | Turn off "Install updates automatically" in Settings, or set `[update] auto = false` in `config.toml`. A downloaded update then waits; `phoecord upgrade` still checks when asked |
| Updating by hand | Install the new file over the old one: run the new setup (it keeps your settings), drag the new app into Applications, or install the new `.deb` / `.rpm`. Settings, the CA and plugins are in the data folder and stay |

## 3g. Phoenix builds in CI (`phoecord-recon`)

CI runs `phoecord check` on real Phoenix builds from `.github/workflows/phoecord-check.yml` (2.2.6) in the private repository `Nanda070/phoecord-recon`, not from this one. The builds are Discord's binaries: they never go into this repository, into a git tree or into a workflow artifact. Each one is a release of `phoecord-recon`: tag `phoenix-<version>`, one asset `Discord.zip` with `Discord.exe` at its root. A release asset holds the whole exe (a git file is limited to 100 MB); a `.text` dump alone would not do, as the locators also read `.rdata` and `.pdata` and the table is picked by the exe's version resource.

The workflow runs weekly, when a release is published there, and by hand. It checks out this public repository without a token (`main`, or the `ref` input of a manual run), builds `phoecord`, and runs `phoecord check --no-addresses` with that checkout's `signatures/` on every `phoenix-*` release; all must pass. It needs no secret: the built-in `GITHUB_TOKEN` reads that repository's own releases. A push here does not start it. As the repository is private, its runs use the owner account's billed Actions minutes.

**It does not run yet** (ruling, 2026-11-29: 2.2.6 closed without it). The workflow in `phoecord-recon` runs once billing allows; until then `phoecord check --no-addresses` by hand, which is part of 2.5.1, on each build:

```powershell
phoecord check "$env:LOCALAPPDATA\DiscordPhoenix\app\Discord.exe" --signatures signatures --no-addresses
```

So a new Phoenix build is not checked automatically.

Adding a build (here the installed 0.1.0.2208, which is already uploaded):

```powershell
Compress-Archive -Path "$env:LOCALAPPDATA\DiscordPhoenix\app\Discord.exe" -DestinationPath "$env:TEMP\Discord.zip" -Force
```

```powershell
gh release create phoenix-0.1.0.2208 "$env:TEMP\Discord.zip" --repo Nanda070/phoecord-recon --title "Phoenix 0.1.0.2208" --notes "For phoecord check"
```

Running it by hand:

```powershell
gh workflow run phoecord-check.yml --repo Nanda070/phoecord-recon
```

- **The job fails in seconds with no steps and no log**, and its annotation says the job was not started because of payments or the spending limit: fix it under the account's Billing & plans.
- **"no phoenix-<version> release"**: nothing is uploaded.
- **`unexpected argument '--no-addresses'`**: the checked-out `ref` is older than the flag.
- **`<tag>: the signature check did not pass`**: the log names each signature and locator with its status. For the addresses and the reasons, run `phoecord check` on that exe on your own computer. A new build fails until its table is in `signatures/` (the 48-hour rule); delete the release of a build that is no longer supported.

Add no step that prints, caches or uploads anything read from the exe.

## 4. Removing everything

```bash
phoecord uninstall         # undo autostart, CA trust, loader DLL copies and the files setup created
```

Your `config.toml` stays; delete it and the binary by hand if you want nothing left.

Removing the program itself: on Windows, removing PhoeCord in Settings, Installed apps runs `phoecord uninstall` first, so the steps above happen on their own. macOS and Linux have no such hook: press **Uninstall** in the PhoeCord window (or run `phoecord uninstall`) first, then move `PhoeCord.app` to the Bin or run `sudo apt remove phoecord` / `sudo dnf remove phoecord`. If the program is already gone, the CA stays trusted and the autostart entry points at a missing file: remove the CA with your OS's certificate tool (its name is "PhoeCord local CA (this computer only)"), and delete `~/Library/LaunchAgents/dev.phoecord.proxy.plist` (macOS) or `~/.config/systemd/user/phoecord.service` (Linux). If `uninstall` reports a failed step, run it again: the step stays in `install.log` until it succeeds.

## 5. Suspected security problem

The CA key or a token may have leaked, or the proxy accepted a non-local connection: stop the proxy, run `phoecord untrust`, delete the data folder (a new CA is created on next run), and report privately per [`SECURITY.md`](../SECURITY.md).

## 6. After a breakage

- A test that catches it, a new row in this runbook, or both.

- Where does the composer keep its draft? Set `PHOECORD_DEBUG_COMPOSER=zzqq1234` before `phoecord launch --channel phoenix`, type that marker in the chat input, and read the `composer probe:` lines in `loader.log` (`HIT` lines give the path: view offsets, entity type words, pointer offsets). Debug only; remove the variable afterwards.
- Dump of the composer's rich text state: with `PHOECORD_DEBUG_COMPOSER` set to anything, `loader.log` gets `composer dump:` lines every 5 s (12 times): hex (32 bytes a line) of the state, of what each pointer in it points at, and of the block at `+0xb8` with what its pointers point at. Type text in the composer first. Debug only.
