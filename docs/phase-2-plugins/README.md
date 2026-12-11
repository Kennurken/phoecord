# Phase 2 plugins: the plugins written from scratch

The plugin work of Phase 2 that has no existing code to port: on-screen parts of plugins whose data part is done, plugins not started, the rest of 2.4.16 and 2.4.24, and the plugins of Phase 3's stage 3.2 (moved here, ruling 2026-12-07). Plugins ported from existing code stay in Phase 2 as **2.4.27**. Started 07.12.2026 at Nanda's request.

> The plan for people. The step-by-step tasks and the ledger are in [`ai/`](ai/). Task status lives only in the table below.

## Status

11.12.2026 (release 0.10.3). 84 tasks, 50 done (P.84, PinDMs' categories, merged 2026-12-11, #564) (merged; each one's live run on Phoenix is in 2.5.1). **ctyzc** 15 of 15 (P.17–P.23, P.30, P.31, P.41, P.43, P.60, P.65, P.68, P.75), **jinjer** 12 of 13 (P.15, P.46–P.56; open: P.16), **buslan** 4 of 7 (P.24, P.25, P.80, P.82; open: P.81, P.12, P.13 from matvee, 2026-12-10), **ken** 9 of 10 (P.2, P.3, P.4, P.32, P.61, P.63, P.70, P.73, P.79; open: P.1, its banner click in PR #505; in 2.5.1 also the check of P.73's locator on Stable 2.0.101321, ruling 2026-12-10), **meeeooooowwwwwww** 8 of 8 (P.5–P.11, P.14; P.9 and P.11 from matvee, 2026-12-10), **Nanda** 2 of 2 (P.33 GifPaste, ported from Sunbird in 2.4.31; P.84 PinDMs' categories); matvee takes no more tasks (ruling 2026-12-10); 28 not assigned yet. P.15 and P.53 closed 2026-12-10 with only their live checks left, which are 2.5.1 (ruling 2026-12-10). The v1.0 release does not wait for them: each ships in the next release after it lands (ruling 2026-12-07).

## Who does what

| | ken | meeeooooowwwwwww | jinjer | ctyzc | buslan |
|:--|:--|:--|:--|:--|:--|
| Area | profile, Friends | message rows, chat input, rail and DM list; code-block colours, emoji picker (from matvee) | media | menus, windows, settings pages | voice; channel list, tooltips, voice icons; GIF picker, uploads (from matvee) |
| Tasks | P.1, P.2, P.3, P.4; after v1.0: P.32, P.61, P.63, P.70, P.73, P.79; in 2.5.1: P.73's locator on Stable (ruling 2026-12-10) | P.5, P.6, P.7, P.8, P.10, P.14; P.9, P.11 (from matvee, 2026-12-10) | P.15, P.16; after v1.0: P.46–P.56 | P.17, P.18, P.19, P.20, P.21, P.22, P.23; after v1.0, taken by ctyzc: P.30, P.31, P.41, P.43, P.60, P.65, P.68, P.75 | P.24, P.25, P.80, P.81, P.82; P.12, P.13 (from matvee, 2026-12-10) |

Every developer does the RE for his own tasks in his own Ghidra (rulings 2026-11-29, 2026-11-30, 2026-12-03, 2026-12-05; ctyzc since 2026-12-07), with write access to `phoecord-recon`.

## Nobody waits on anybody (ruling 2026-12-07)

Every task here is independent: no task waits on another task, on another developer or on Nanda.
- **RE:** each developer does his own, in his own Ghidra; nobody waits for someone else's addresses.
- **Plugin API:** an additive change a task needs (`crates/phoecord-core/src/plugin.rs`: a new event, menu kind or `Host` method that leaves v1 plugins as they are) is written by the task's owner in his own PR and listed at its top; Nanda reviews it when he merges, it is not asked for in advance. A breaking change still goes to Nanda first.
- **Hooks shared by two tasks** (the message row, the rail, the profile): each PR adds its own part on top of what is in `main`; whoever lands second rebases. Nobody waits for the other to land.
- **Live checks** are 2.5.1, after the release: a PR needs tests on stand-ins and its signatures found on 0.1.0.2498, not a live run.
- **Unclear scope:** the owner of the task decides it and writes it in the PR; Nanda can change it at review.

## Tasks

| Task | Plugin | What is left | Where | Owner | Release | From | Status |
|:--|:--|:--|:--|:--|:--|:--|:--|
| **P.1** | PermissionsViewer / ViewIcons | the click on group DM icons (needs RE); the click on the profile banner is done (ken's PR #505, merged 2026-12-10), the button beside the client's own role pills too (#508, not checked live); done: the popout's sort-order switch, with the additive `Host::set_setting` (#455) | profile | ken | v1.0 | 2.4.16 | ⏳ |
| **P.2** | MutualGroupDMs | a live check (2.5.1): the "N Mutual Groups" section on the profile; each group's icon before its name (not seen live: no test group has one); the groups from `GET /users/@me/channels`, since Phoenix's `READY` names none; left out: click-to-open (no hook opens a channel) | profile | ken | v1.0 | PLUGINS.md | ✅ merged (#443, in 0.9.8; the popout section removed after 0.10.3 (#568), Phoenix has its own "Mutual Groups" tab, so its live check is void; group icons in 0.10.0; groups over REST in #507) |
| **P.3** | ShowHiddenThings | a live check (2.5.1): the ⏱ mark in the member list and the "Moderator view" section on a profile; left out: the icon in the chat's message header, the invite dialog's banner (not located), Discord's own mod view panel, the discovery filters | profile, member list | ken | v1.0 | PLUGINS.md | ✅ |
| **P.4** | ImplicitRelationships | a live check (2.5.1): the "Implicit Friends" page in PhoeCord's settings section; left out: the tab inside the Friends page (not located), the avatars (#438) | Friends page | ken | v1.0 | PLUGINS.md | ✅ |
| **P.5** | BetterFolders | live checks (2.5.1): the folder order a drag saves (merged in #423, 2026-12-09; the settings asked for in `READY` passed live, `docs/phase-2/checks-2.5.1.md`: the client is given its settings with the folders first and the settings PATCH gets the account's own mix back; the description's warning is dropped once it passes), and the DM list's adds: a pinned DM that was closed comes back after `READY` as a `CHANNEL_CREATE` PinDMs gives the client (2.4.24's first try; nothing sent to Discord), its row drawn with its name and avatar and pinned first | server rail, DM list | meeeooooowwwwwww | v1.0 | 2.4.24 | ✅ |
| **P.6** | MessageLinkEmbeds | a live check (2.5.1, with the row UI on the build run): the preview under a message that links another (place, avatar, name, time, text, pictures), the automod look and the panel setting, no rich embed added any more | message row | meeeooooowwwwwww | v1.0 | PLUGINS.md | ✅ |
| **P.7** | WhoReacted | a live check (2.5.1, with the row UI on the build run): the avatars under a message with reactions, fetched within the host's limit, kept current by live reactions; the client's own reaction pills not reached (the avatars are under the message) | message row, reactions | meeeooooowwwwwww | v1.0 | PLUGINS.md | ✅ |
| **P.8** | AntiRickroll | a live check (2.5.1): the warning line and its "Details" link under a message with a rickroll link, the "Rickroll Check" window from the message menu; a click on the link itself has no hook (the dialog is the window) | message row | meeeooooowwwwwww | v1.0 | PLUGINS.md | ✅ |
| **P.9** | ShikiCodeblocks | a live check (2.5.1, with the row UI on the build run): a code block coloured in the client's own block, in its font, no card under the message, the first placement in the log (`message rows: code:`); the block's text is found by its content, not by an address; where it is not found the card stays | message row | meeeooooowwwwwww | v1.0 | PLUGINS.md | ✅ |
| **P.10** | UserMessagesPronouns | a live check (2.5.1, with the row UI on the build run): "• pronouns" right after the author's name in the header, the line under the message gone, the first placement in the log; the name's element is found by its text, not by an address | message header | meeeooooowwwwwww | v1.0 | PLUGINS.md | ✅ |
| **P.11** | FavoriteEmojiFirst | a live check (2.5.1): `:` plus part of a favourite's name lists it before the other matches; the log's `favorite_emoji_first:` line says how many were raised; the account's scores unchanged after a save (another client's "Frequently Used"). Done through the frecency settings (type 2), not the autocomplete's code, which has no hook; the picker's "Frequently Used" row shows the favourites first too | emoji picker, autocomplete | meeeooooowwwwwww | v1.0 | PLUGINS.md | ✅ |
| **P.12** | GifProviderSwitcher | the selector in the GIF picker (the provider switch is done) | GIF picker | buslan | 1.x (ruling 2026-12-11) | PLUGINS.md | ⏳ |
| **P.13** | AnonymiseFileNames | the per-file toggle button (the cloud uploads part is done) | upload | buslan | 1.x (ruling 2026-12-11) | PLUGINS.md | ⏳ |
| **P.14** | VoiceMessages | a live check (2.5.1): record from the window `/phoecord voicemessage` opens, the voice message plays in Discord with its waveform; Vencord's button in the chat input left out (the chat input is not hooked) | chat input | meeeooooowwwwwww | v1.0 | PLUGINS.md | ✅ |
| **P.15** | BlurNSFW | a live check (2.5.1): the client loading the blurred previews from `127.0.0.1` through the proxy (if it refuses, the fallback is a `https://media.discordapp.net/__phoecord/blur` path with media hosts intercepted); left out: on the proxy transport videos stay unblurred and a picture does not clear on hover (in-process the row stays hidden until hovered, 2.3.18) | media | jinjer | v1.0 | PLUGINS.md | ✅ merged (#466, 2026-12-09, in 0.9.8): the pictures blurred by the proxy (`blurAmount`); closed 2026-12-10, the live check is 2.5.1 (ruling 2026-12-10) |
| **P.16** | VoiceDownload | a button on the voice message player (today a message menu entry) | media player | jinjer | 1.x (ruling 2026-12-11) | PLUGINS.md | ⏳ |
| **P.17** | ServerInfo | the server menu entry and its window (the data and `/phoecord serverinfo` are done) | menu, window | ctyzc | v1.0 | PLUGINS.md | ✅ |
| **P.18** | FollowUser | the user menu entry and the header icon (the data and `/phoecord follow` are done) | menu, header | ctyzc | v1.0 | PLUGINS.md | ✅ |
| **P.19** | PauseInvitesForever | the link in the invite dialog (the data and `/phoecord pauseinvites` are done) | invite dialog | ctyzc | v1.0 | PLUGINS.md | ✅ |
| **P.20** | BetterRoleContext | the role menu entries (the code is done; the role menu is not located) | role menu | ctyzc | v1.0 | PLUGINS.md | ✅ |
| **P.21** | CustomRPC | the settings page and the preview (the RPC and `/phoecord rpc` are done) | settings | ctyzc | v1.0 | PLUGINS.md | ✅ |
| **P.22** | Experiments | the developer menu and the settings page (the data is done) | settings | ctyzc | v1.0 | PLUGINS.md | ✅ |
| **P.23** | BetterSessions | the names, badge and icons in the sessions list (alerts and `/phoecord sessions` are done) | settings | ctyzc | v1.0 | PLUGINS.md | ✅ |
| **P.24** | VcNarrator | speech (TTS) and the test button (the notifications are done) | voice | buslan | v1.0 | PLUGINS.md | ✅ |
| **P.25** | CallTimer | the hover card on a voice user (the timer is done) | voice | buslan | v1.0 | PLUGINS.md | ✅ merged in 0.9.6 (#372): join times and the hover card on a voice user's row; live run in 2.5.1 |
| **P.80** | TypingIndicator | the icon or dots in the channel list while someone types (the data and `/phoecord typing` are done); needs a GPUI decoration on the channel row | channel list | buslan | v1.0 | 2.4.27 | ✅ merged in 0.9.6 (#376): avatars and dots on the channel row; live run in 2.5.1 |
| **P.81** | MemberCount | the online and total counts in the server tooltip and lists (the data and `/phoecord members` are done); needs a GPUI tooltip layer | server rail tooltip, member list | buslan | 1.x (ruling 2026-12-11) | 2.4.27 | ⏳ |
| **P.82** | UserVoiceShow | the voice icon in the DM list and the profile popout (the member list icon is done, 2.4.27) | DM list, profile popout | buslan | v1.0 | 2.4.27 | ✅ merged in 0.9.6; archived 2026-12-09 (#448), back in 0.10.0 (#476: voice states from `READY_SUPPLEMENTAL`, passive and call events, muted and deafened icons, message headers); live run in 2.5.1 |
| **P.83** | PictureInPicture | the button on the client's own video and the hand-over of its playback (`VideoPlayer`'s pause and seek); the message-menu entry and the window are done (2.3.18, #424); needs buslan's probes on Stable (probe v9) | media viewer, video | jinjer | 1.x (ruling 2026-12-11) | 2.3.18 | ⏳ |
| **P.84** | PinDMs | Vencord's categories (a user's request in PhoeCord's Discord, approved by the owner, 2026-12-11): pinned DMs in named, coloured, ordered categories, each a collapsible section of the DM list; the DM menu's "Pin DMs" submenu flat until 2.4.33; the category dialog; the flat pins migrated into "Pinned" | DM list, user menu | Nanda (Claude session) | 1.x | 2.3.19 | ✅ merged (#564, 2026-12-11): code and stand-in tests done; live run in 2.5.1 (the plan in the PR) |
| **P.26** | AddAttachments | everything | chat input, message rows, reactions, pickers | — | 1.x | 3.2.1 | ⏳ |
| **P.27** | BetterGifPicker | everything | chat input, message rows, reactions, pickers | — | 1.x | 3.2.1 | ⏳ |
| **P.28** | BetterUploadButton | everything | chat input, message rows, reactions, pickers | — | 1.x | 3.2.1 | ⏳ |
| **P.29** | CharacterCounter | a live check (2.5.1): the counter shows and follows typing; the composer entity is found | chat input | Nanda | 1.x | 3.2.1 | ✅ PR open, not run on Phoenix |
| **P.30** | CopyEmojiMarkdown | everything | chat input, message rows, reactions, pickers | ctyzc | 1.x | 3.2.1 | ✅ |
| **P.31** | CopyFileContents | everything | chat input, message rows, reactions, pickers | ctyzc | 1.x | 3.2.1 | ✅ |
| **P.32** | DontRoundMyTimestamps | a live check (2.5.1): a `<t:…:R>` timestamp 7.6 years back reads "7 years ago" | chat input, message rows, reactions, pickers | ken | 1.x | 3.2.1 | ✅ merged (#499, in 0.10.0) |
| **P.33** | GifPaste | a live check (2.5.1): a GIF chosen in the picker goes into the message box instead of being sent, its link on the clipboard (Windows x64, after a restart) | chat input, message rows, reactions, pickers | Nanda (2.4.31, from Sunbird) | 1.x | 3.2.1 | ✅ merged (#479, 2026-12-10, in 0.10.0): `gif_paste`, Sunbird's hook point, found structurally on 0.1.0.2498 and Stable 2.0.101321 |
| **P.34** | GreetStickerPicker | everything | chat input, message rows, reactions, pickers | — | 1.x | 3.2.1 | ⏳ |
| **P.35** | IrcColors | everything | chat input, message rows, reactions, pickers | — | 1.x | 3.2.1 | ⏳ |
| **P.36** | MentionAvatars | everything | chat input, message rows, reactions, pickers | — | 1.x | 3.2.1 | ⏳ |
| **P.37** | NoMaskedUrlPaste | everything | chat input, message rows, reactions, pickers | — | 1.x | 3.2.1 | ⏳ |
| **P.38** | NoMiddleClickPaste | everything | chat input, message rows, reactions, pickers | — | 1.x | 3.2.1 | ⏳ |
| **P.39** | NoServerEmojis | everything | chat input, message rows, reactions, pickers | — | 1.x | 3.2.1 | ⏳ |
| **P.40** | NoTypingAnimation | everything | chat input, message rows, reactions, pickers | — | 1.x | 3.2.1 | ⏳ |
| **P.41** | PreviewMessage | everything | chat input, message rows, reactions, pickers | ctyzc | 1.x | 3.2.1 | ✅ |
| **P.42** | QuickMention | everything | chat input, message rows, reactions, pickers | — | 1.x | 3.2.1 | ⏳ |
| **P.43** | RevealAllSpoilers | everything | chat input, message rows, reactions, pickers | ctyzc | 1.x | 3.2.1 | ✅ |
| **P.44** | StickerPaste | everything | chat input, message rows, reactions, pickers | — | 1.x | 3.2.1 | ⏳ |
| **P.45** | SuperReactionTweaks | everything | chat input, message rows, reactions, pickers | — | 1.x | 3.2.1 | ⏳ |
| **P.46** | AlwaysAnimate | everything | pictures, GIFs, embeds, downloads, links | jinjer | 1.x | 3.2.2 | ✅ |
| **P.47** | BetterGifAltText | everything | pictures, GIFs, embeds, downloads, links | jinjer | 1.x | 3.2.2 | ✅ |
| **P.48** | BetterYouTubeEmbeds | the plugin's frame script and settings (the shared frame scripts mechanism, `Manifest::frames`, is in; ruling 2026-12-08) | pictures, GIFs, embeds, downloads, links | jinjer | 1.x | 3.2.2 | ✅ merged (#399, 2026-12-09): frame script for YouTube and youtube-nocookie `/embed/` pages, `blockAds` and `fixBlockedEmbeds`; live run in 2.5.1 |
| **P.49** | DirectFileDownload | everything | pictures, GIFs, embeds, downloads, links | jinjer | 1.x | 3.2.2 | ✅ |
| **P.50** | FixSpotifyEmbeds | the plugin's frame script and setting (the shared frame scripts mechanism, `Manifest::frames`, is in; ruling 2026-12-08) | pictures, GIFs, embeds, downloads, links | jinjer | 1.x | 3.2.2 | ✅ merged (#399, 2026-12-09): `fix_spotify_embeds`, a frame script with `volume`; the live run on Phoenix is 2.5.1 |
| **P.51** | HideMedia | everything | pictures, GIFs, embeds, downloads, links | jinjer | 1.x | 3.2.2 | ✅ |
| **P.52** | ImageFilename | everything | pictures, GIFs, embeds, downloads, links | jinjer | 1.x | 3.2.2 | ✅ |
| **P.53** | ImageLink | a live check (2.5.1): a message that is only a picture link keeps its link in Phoenix (if Phoenix compares without the fragment, the next try is to drop the embed's `url`) | pictures, GIFs, embeds, downloads, links | jinjer | 1.x | 3.2.2 | ✅ merged (#471, 2026-12-10, in 0.10.0): `image_link`; closed 2026-12-10, the live check is 2.5.1 (ruling 2026-12-10) |
| **P.54** | OpenInApp | everything | pictures, GIFs, embeds, downloads, links | jinjer | 1.x | 3.2.2 | ✅ |
| **P.55** | ReplaceGoogleSearch | everything | pictures, GIFs, embeds, downloads, links | jinjer | 1.x | 3.2.2 | ✅ |
| **P.56** | UnlockedAvatarZoom | a live check (2.5.1): the slider reaching the new maximum and the crop keeping it; the signature checked against the whole `.text` of 0.1.0.2498 | pictures, GIFs, embeds, downloads, links | jinjer | 1.x | 3.2.2 | ✅ |
| **P.57** | RoleColorEverywhere | everything | rail, channel and member lists, roles, friends | — | 1.x | 3.2.3 | ⏳ |
| **P.58** | BetterRoleDot | everything | rail, channel and member lists, roles, friends | — | 1.x | 3.2.3 | ⏳ |
| **P.59** | ColorSighted | everything | rail, channel and member lists, roles, friends | — | 1.x | 3.2.3 | ⏳ |
| **P.60** | JumpToTop | everything | rail, channel and member lists, roles, friends | ctyzc | 1.x | 3.2.3 | ✅ |
| **P.61** | KeepCurrentChannel | nothing to port: Phoenix keeps the last server and each server's channel itself (`libdiscord.last_selected_guild`, `libdiscord.selected_channels`); a live confirmation (2.5.1) | rail, channel and member lists, roles, friends | ken | 1.x | 3.2.3 | ✅ |
| **P.62** | MutedServersActivityBadge | everything | rail, channel and member lists, roles, friends | — | 1.x | 3.2.3 | ⏳ |
| **P.63** | NoOnboardingDelay | a live check (2.5.1): joining a server with onboarding moves on without the 3-second waits | rail, channel and member lists, roles, friends | ken | 1.x | 3.2.3 | ✅ merged (#499, in 0.10.0) |
| **P.64** | NoSystemBadge | everything | rail, channel and member lists, roles, friends | — | 1.x | 3.2.3 | ⏳ |
| **P.65** | OnePingPerDM | everything | rail, channel and member lists, roles, friends | ctyzc | 1.x | 3.2.3 | ✅ |
| **P.66** | PermissionFreeWill | everything | rail, channel and member lists, roles, friends | — | 1.x | 3.2.3 | ⏳ |
| **P.67** | PlainFolderIcon | everything | rail, channel and member lists, roles, friends | — | 1.x | 3.2.3 | ⏳ |
| **P.68** | SortFriendRequests | everything | rail, channel and member lists, roles, friends | ctyzc | 1.x | 3.2.3 | ✅ |
| **P.69** | AccountPanelServerProfile | everything | account panel, profiles | — | 1.x | 3.2.4 | ⏳ |
| **P.70** | BetterActivities | a live check (2.5.1): activity icons in the member list and the profile's activities; left out: `removeGameActivityStatus`, tooltips, the carousel | account panel, profiles | ken | 1.x | 3.2.4 | ✅ merged (#499, in 0.10.0); the profile's activities removed after 0.10.3 (#567), Phoenix's profile card shows the activity, so only the member-list icons are left to check |
| **P.71** | SecretRingToneEnabler | everything | voice, calls, sounds | — | 1.x | 3.2.5 | ⏳ |
| **P.72** | SoundboardToVoice | everything | voice, calls, sounds | — | 1.x | 3.2.5 | ⏳ |
| **P.73** | StreamerModeOnStream | a live check (2.5.1): starting your own stream turns streamer mode on, ending it turns it off; ken checks that `locate::streamer_mode` (found on 0.1.0.2498 and 0.1.0.2208) finds its target on Stable 2.0.101321 (2.5.1, ruling 2026-12-10) | voice, calls, sounds | ken | 1.x | 3.2.5 | ✅ merged: the plugin and `Host::set_streamer_mode` (#487, in 0.10.0), the client's own switch (#502, 2026-12-10, after the v0.10.0 tag) |
| **P.74** | VoiceChatDoubleClick | everything | voice, calls, sounds | — | 1.x | 3.2.5 | ⏳ |
| **P.75** | BetterSearch | everything | search, settings, the rest | ctyzc | 1.x | 3.2.6 | ✅ |
| **P.76** | BetterSettings | everything | search, settings, the rest | — | 1.x | 3.2.6 | ⏳ |
| **P.77** | FullSearchContext | everything | search, settings, the rest | — | 1.x | 3.2.6 | ⏳ |
| **P.78** | LoadingQuotes | everything | search, settings, the rest | — | 1.x | 3.2.6 | ⏳ |
| **P.79** | oneko | a live check (2.5.1): the cat follows the cursor over the client, sleeps when it catches it, hides with the window | search, settings, the rest | ken | 1.x | 3.2.6 | ✅ merged (#499, in 0.10.0) |

Details and "done when" in [`ai/plan.md`](ai/plan.md). Rules in [`AGENTS.md`](AGENTS.md).
