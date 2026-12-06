# Phase 3. After v1.0: plan for people

The work plan after the v1.0 release, written 04.12.2026 at Nanda's request. Goal: PDSTheme's full functionality inside PhoeCord's setup, credited in the program and on the site; then the `1.x` plugins until Vencord parity (stage 3.2).

> This is the plan for people. The spec, the step-by-step tasks and the ledger are in [`ai/`](ai/). If this file and [`ai/spec.md`](ai/spec.md) disagree, the spec wins.

## Status

05.12.2026. Phase 3 started before the v1.0 release: 3.1.2 and 3.1.3 ship with v1.0 (ruling, 2026-12-04); "After v1.0" is not a ban: a developer who wants to may do an after-v1.0 task (3.1.4, stage 3.2) before the release, v1.0 just does not wait on it (ruling 2026-12-05); 3.1.4 is done already. **Done:** 3.1.1 (#282), 3.1.2 (#283, 05.12), 3.1.4 (#287, 05.12, before v1.0, which "after v1.0" allows: colours outside the palette and the background picture run live on 0.1.0.2208, blur cannot), 3.1.5 (notice and credits in 0.9.0; the UI sounds are MIT and play in the themes tab). **In progress:** 3.1.3 (ken, for v1.0). **Open:** 3.2.1–3.2.6 (the `1.x` plugins, after v1.0).

## What we get

- **A user** opens the setup's themes tab and builds a theme the way PDSTheme does it: six editors, a live Discord preview, presets, a palette randomizer, projects saved and opened as `.pds.json`, a background image and custom CSS. The result is saved as a PhoeCord theme and applied to Electron clients as CSS and to Phoenix through the theme engine.
- **PDSTheme's author** is credited in the setup, on the site and in the licence notices.

## Decisions

- PDSTheme ([github.com/PrikolProvider/PDSTheme](https://github.com/PrikolProvider/PDSTheme), MIT) goes into the setup after the release, credited in the program and on the site (ruling, 2026-11-28, Phase 2 ledger).
- It is Phase 3, task 3.1; ken owns the UI and the RE, Nanda everything else (ruling, 2026-12-04); 3.1.3 moved to ken (ruling, 2026-12-04); 3.1.1 moved to ken (ruling, 2026-12-04); the themes tab (3.1.2) and saving as a PhoeCord theme (3.1.3) ship with v1.0 (ruling, 2026-12-04).
- It is a port to Rust and egui, not a bundled Python + Qt app.
- Phoenix has no CSS: a theme's values map onto the 2.3.1 token palette; what has no token (blur, background image, custom CSS) is Electron only until 3.1.4 lets Phoenix draw it.

Decisions from Phases 1 and 2 carry forward (GPL-3.0-or-later; every developer does the RE for his own tasks; one task per PR, the whole task; rebase-merge, every commit kept).

**Not doing in Phase 3:** bundling Python, PySide6 or Qt.

## Open questions

1. ~~**UI sounds.**~~ Answered 2026-12-04 (ruling): they come under PDSTheme's MIT licence and ship with the themes tab (3.1.5, 3.1.2).
2. **Phoenix coverage.** Which of blur, background image and custom CSS can Phoenix draw at all? (3.1.4: colours outside the palette and the background picture can, run live on 0.1.0.2208; blur cannot, see the ledger)

## Who does what

| | Nanda | ken |
|:---|:---|:---|
| Area | credits and licences | the theme core in Rust (3.1.1, ruling 2026-12-04); the UI and the RE: the themes tab, editors and live preview; saving as a PhoeCord theme and the Phoenix token mapping (3.1.3, ruling 2026-12-04); his own RE in his own Ghidra |
| Tasks | 3.1.5 | 3.1.1, 3.1.2, 3.1.3, 3.1.4 |

**A PR delivers a whole task**: one PR per task that meets the task's "done when". Nanda merges with **Rebase and merge** after green CI; every PR keeps all its commits.

## Tasks

Details, files and "done when" in [`ai/plan.md`](ai/plan.md). **This table is the only place task status is tracked**; `ROADMAP.md` and `ai/plan.md` carry no checkboxes.

### Stage 3.1. PDSTheme in the setup

| Task | What | Who | Status |
|:--|:--|:--|:--|
| **3.1.1** | Theme core in Rust: PDSTheme's CSS generator (`pds/cssgen.py`), the 8 presets, the palette randomizer, `.pds.json` projects read and written, the background image embedded in the CSS | ken | ✅ merged (PR #282, 04.12.2026): `crates/phoecord-installer-gui/src/pds/`; the CSS of the 8 presets and 6 `.pds.json` fixtures matches PDSTheme's byte for byte (expected files written by PDSTheme's own Python, `scripts/pds_fixtures.py`); files PDSTheme saved open, save back unchanged and give the same CSS; unknown fields kept |
| **3.1.2** | The setup's themes tab: the six editors (general, typography, colours, background, shapes, effects), the live Discord preview, presets and randomizer buttons, open and save `.pds.json`, custom CSS on top, CSS export | ken | ✅ **closed (2026-12-05, #283, code done; the live run is 2.5.1)**, for v1.0 (ruling 2026-12-04): a Themes tab in the setup (`src/tabs/themes.rs`, `src/tabs/theme_preview.rs`); every PDSTheme editor control has a counterpart, the preview is painted from the theme core's `derive` and follows every change (wallpaper with its blur, brightness and fit, glass, bubbles, button, avatar and scrollbar styles, hover speed and glow); open / save `.pds.json`, export and copy CSS; WebP and BMP wallpapers decode, an unreadable file is told apart from a missing one; PDSTheme's UI sounds on its events and volumes, muted from Settings (`src/sound.rs`); the project is kept between starts; strings in English and Russian |
| **3.1.3** | Saving as a PhoeCord theme: CSS for Electron clients (the `phoecord theme` path), the values mapped onto the 2.3.1 token palette for Phoenix, what has no token reported as Electron only | ken | ✅ **closed (2026-12-06, #315, code done; the live run is 2.5.1)**, for v1.0 (ruling 2026-12-04): a "Save to PhoeCord" button in the themes tab's General editor writes `theme.toml` straight into PhoeCord's own themes folder (`ui::themes::save_new`, made `pub`) and asks where to save the matching CSS; `chat`/`sidebar`/`rail`, `accent` and `textColor`/`mutedColor` map onto `background-base-low/lower/lowest`, `background-brand` + `text-link`, and `text-default`/`text-muted` (the same 7 tokens the Vencord importer, 2.3.2, uses); a background picture's blur and brightness are baked into its own pixels first (Phoenix's `[background]`, 3.1.4, cannot filter at render time); fonts, shape, scrollbars, animation, custom CSS and a solid/gradient background are listed as Electron only |
| **3.1.4** | Phoenix RE for what has no token: blur, background image, custom colours outside the palette; hooks or a "cannot" answer per item | ken | ✅ **closed (2026-12-05, #287, done before v1.0, which is allowed; blur cannot)**: colours outside the palette (`[remap]`, a detour on the 3 copies of the colour builder, each in its own colour layout, `locators/colour.rs`) and the background picture (`[background]`, loopback server + image behind `DiscordApp`'s content) run live on 0.1.0.2208 (the picture shows once `#121214` and `#1a1a1e` are remapped to transparent); blur answered "cannot" (ledger); the setup's side (the picture saved with blur and brightness, the Electron-only list) is a follow-up after 3.1.3 |
| **3.1.5** | Credits and licences: PDSTheme's MIT notice in `NOTICE` and `LICENSES/`, a line in the setup's Credits section, a `THANKS` entry on the site (en + ru); the UI sounds' licence settled before any ship | Nanda | ✅ **closed (2026-12-04)**: notice and credits shipped in 0.9.0 (`NOTICE`, `LICENSES/MIT-pdstheme.txt`, the setup's Credits line, the site's thanks, en + ru); the UI sounds come under PDSTheme's MIT licence (its README carves out only the font), copied byte for byte to `crates/phoecord-installer-gui/assets/sounds/pdstheme/` and named in the notice; the themes tab (3.1.2) plays them |

Order: 3.1.1 → 3.1.2 and 3.1.3 (in parallel) → 3.1.5. 3.1.2 and 3.1.3 land before v1.0 (2.4.7 waits on them); 3.1.4 can start any time after v1.0; 3.1.3 lists as Electron only whatever 3.1.4 has not landed.

### Stage 3.2. The plugins after v1.0 (`1.x`)

The 59 plugins marked `1.x` in [`docs/PLUGINS.md`](../PLUGINS.md), until Vencord parity (added 2026-12-04; they had no task before). Grouped by the part of the client they draw on, as Phase 2's 2.3.x tasks are. Owners: not assigned yet.

| Task | What | Who | Status |
|:--|:--|:--|:--|
| **3.2.1** | Chat input and messages: AddAttachments, BetterGifPicker, BetterUploadButton, CharacterCounter, CopyEmojiMarkdown, CopyFileContents, DontRoundMyTimestamps, GifPaste, GreetStickerPicker, IrcColors, MentionAvatars, NoMaskedUrlPaste, NoMiddleClickPaste, NoServerEmojis, NoTypingAnimation, PreviewMessage, QuickMention, RevealAllSpoilers, StickerPaste, SuperReactionTweaks | — | ⏳ |
| **3.2.2** | Media, embeds and links: AlwaysAnimate, BetterGifAltText, BetterYouTubeEmbeds, DirectFileDownload, FixSpotifyEmbeds, HideMedia, ImageFilename, ImageLink, OpenInApp, ReplaceGoogleSearch, UnlockedAvatarZoom | — | ⏳ |
| **3.2.3** | Servers, channels, members and friends: RoleColorEverywhere (from 2.3.13, ruling 2026-12-04), AlwaysExpandRoles, BetterRoleDot, ColorSighted, JumpToTop, KeepCurrentChannel, MutedServersActivityBadge, NoOnboardingDelay, NoPendingCount, NoSystemBadge, OnePingPerDM, PermissionFreeWill, PlainFolderIcon, ServerListIndicators, SortFriendRequests | — | ⏳ |
| **3.2.4** | Account, profiles and activities: AccountPanelServerProfile, BetterActivities | — | ⏳ |
| **3.2.5** | Voice, calls and sounds: DisableCallIdle, NotificationVolume, SecretRingToneEnabler, SoundboardToVoice, StreamerModeOnStream, VoiceChatDoubleClick | — | ⏳ |
| **3.2.6** | Search, settings and the rest: BetterSearch, BetterSettings, FullSearchContext, LoadingQuotes, NoF1, oneko | — | ⏳ |

## Risks

- **A port, not a copy.** About 1,500 lines of CSS generator plus QML editors are rewritten; the output must match PDSTheme's for the same project, or `.pds.json` files from PDSTheme will look different.
- **Vencord CSS drift.** PDSTheme targets Vencord / Vesktop class names; Discord changes them, and the CSS breaks on Electron clients.
- **Phoenix has no CSS.** Some of a theme may never reach Phoenix; the user must see which parts are Electron only.
- **Licences.** PDSTheme is MIT, compatible with GPL-3.0-or-later with its notice kept; its UI sounds come under the same MIT licence (its README carves out only the font; ruling 2026-12-04), kept in `crates/phoecord-installer-gui/assets/sounds/pdstheme/`; its JetBrains Mono Nerd Font is OFL-1.1 (the setup already has its own font).

## Living docs and publications

- [`docs/CHANGELOG.md`](../CHANGELOG.md): an "Unreleased" line in every PR.
- [`docs/CODE_MAP.md`](../CODE_MAP.md): every new file, config key and env variable.
- [`ARCHITECTURE.md`](../ARCHITECTURE.md): if the theme format or the theme engine changes.
- `NOTICE`, `LICENSES/`, `site/src/lib/credits.ts`: 3.1.5.

## How to start

Read [`AGENTS.md`](AGENTS.md), then [`ai/spec.md`](ai/spec.md) and your task in [`ai/plan.md`](ai/plan.md). Branch from a fresh `main`.

## Where things are

| What | Where |
|:--|:--|
| Installer GUI (the setup) | `crates/phoecord-installer-gui/src/` |
| Setup tabs | `crates/phoecord-installer-gui/src/tabs/` |
| Setup Credits section | `crates/phoecord-installer-gui/src/tabs/settings.rs` |
| Theme engine (Phoenix) | `crates/phoecord-loader/src/theme/` |
| Theme tokens | `crates/phoecord-loader/src/theme/tokens.rs` |
| Built-in themes | `themes/` |
| Site credits | `site/src/lib/credits.ts` |
| Upstream | [github.com/PrikolProvider/PDSTheme](https://github.com/PrikolProvider/PDSTheme) |
