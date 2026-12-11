# Phase 2 plugins: plan

Each task is one plugin (or the named rest of one). One task per PR; commit as you go (`docs/AGENTS.md`).

**Done when (every task):** the plugin, or the part named in its row, works on Phoenix as in Vencord, or its row in `docs/PLUGINS.md` says what is left out and why; settings as Vencord's; strings in English and Russian; tests on stand-ins; its signatures resolve on the current Phoenix build (0.1.0.2498) with `phoecord check`; the live run goes to 2.5.1. Same PR: its row in `docs/PLUGINS.md`, a line under "Unreleased" in `docs/CHANGELOG.md`, `docs/CODE_MAP.md` for new files, and its status here.

### P.1. PermissionsViewer / ViewIcons (owner: ken; v1.0)

**Left:** the click on group DM icons (to find in RE on 0.1.0.2498: the group DM header icon, `dm-header-avatar` in `ui/dm_header_name.rs`, drawn through GPUI's dynamic dispatch, wants a live look). Done: the banner's click (`hooks::banner`, #505, not checked live); the button beside the client's own role pills (`hooks::role_button` on the roles section's builder, not checked live); the popout's sort-order switch in the user window, saved with the additive `Host::set_setting` (Nanda's review). **Where:** profile. **From:** 2.4.16.

### P.2. MutualGroupDMs (owner: ken; v1.0)

**Left:** a live check (2.5.1); click-to-open (no hook opens a channel) and the group icons (#438) left out. Done: the profile section from the plugin's shared model, under "N Mutual Groups". **Where:** profile. **From:** PLUGINS.md.

### P.3. ShowHiddenThings (owner: ken; v1.0)

**Left:** a live check (2.5.1); the icon in the chat's message header, the invite dialog's banner (not located), Discord's own mod view panel and the discovery filters left out. Done: the timeout mark in the member list and the "Moderator view" profile section, from the plugin's shared model. **Where:** profile, member list. **From:** PLUGINS.md.

### P.4. ImplicitRelationships (owner: ken; v1.0)

**Left:** a live check (2.5.1); the tab inside the Friends page (not located; to find in RE: the Friends page's tab bar and list render) and the avatars (#438) left out. Done: an "Implicit Friends" page in PhoeCord's settings section, listed while the plugin is on (owner ruling 2026-12-09, as Experiments and Sessions in #442). **Where:** Friends page. **From:** PLUGINS.md.

### P.5. BetterFolders (owner: meeeooooowwwwwww; v1.0)

**Left:** the live checks (2.5.1): the folder order a drag saves, and a closed pinned DM back in the DM list (PinDMs' own `CHANNEL_CREATE` after `READY`). **Where:** server rail, DM list. **From:** 2.4.24.

### P.6. MessageLinkEmbeds (owner: meeeooooowwwwwww; v1.0)

**Left:** the embed of a linked message in the chat (the data is done). **Where:** message row. **From:** PLUGINS.md.

### P.7. WhoReacted (owner: meeeooooowwwwwww; v1.0)

**Left:** the avatars of who reacted (the data is done). **Where:** message row, reactions. **From:** PLUGINS.md.

### P.8. AntiRickroll (owner: meeeooooowwwwwww; v1.0)

**Left:** the warning under the message and the click dialog (the data is done). **Where:** message row. **From:** PLUGINS.md.

### P.9. ShikiCodeblocks (owner: meeeooooowwwwwww (from matvee, 2026-12-10); v1.0)

**Left:** the live check (2.5.1): the colours in the client's own code block, in its font, and no card under the message. **Where:** message row. **From:** PLUGINS.md.

### P.10. UserMessagesPronouns (owner: meeeooooowwwwwww; v1.0)

**Left:** the pronouns in the message header (today a line under the message). **Where:** message header. **From:** PLUGINS.md.

### P.11. FavoriteEmojiFirst (owner: meeeooooowwwwwww (from matvee, 2026-12-10); v1.0)

**Left:** the live check (2.5.1): the favourites first in the `:` autocomplete, and the account's scores kept after a save. **Where:** emoji picker, autocomplete. **From:** PLUGINS.md.

### P.12. GifProviderSwitcher (owner: buslan (from matvee, 2026-12-10); v1.0)

**Left:** the selector in the GIF picker (the provider switch is done). **Where:** GIF picker. **From:** PLUGINS.md.

### P.13. AnonymiseFileNames (owner: buslan (from matvee, 2026-12-10); v1.0)

**Left:** the per-file toggle button (the cloud uploads part is done). **Where:** upload. **From:** PLUGINS.md.

### P.14. VoiceMessages (owner: meeeooooowwwwwww; v1.0)

**Left:** recording in the client (`/phoecord voicemessage` is done). **Where:** chat input. **From:** PLUGINS.md.

### P.15. BlurNSFW (owner: jinjer; v1.0)

**Left:** a real blur of the picture (today the row is dimmed). **Where:** media. **From:** PLUGINS.md.

### P.16. VoiceDownload (owner: jinjer; v1.0)

**Left:** a button on the voice message player (today a message menu entry). **Where:** media player. **From:** PLUGINS.md.

### P.17. ServerInfo (owner: ctyzc; v1.0)

**Left:** the server menu entry and its window (the data and `/phoecord serverinfo` are done). **Where:** menu, window. **From:** PLUGINS.md.

### P.18. FollowUser (owner: ctyzc; v1.0)

**Left:** the user menu entry and the header icon (the data and `/phoecord follow` are done). **Where:** menu, header. **From:** PLUGINS.md.

### P.19. PauseInvitesForever (owner: ctyzc; v1.0)

**Left:** the link in the invite dialog (the data and `/phoecord pauseinvites` are done). **Where:** invite dialog. **From:** PLUGINS.md.

### P.20. BetterRoleContext (owner: ctyzc; v1.0)

**Left:** the role menu entries (the code is done; the role menu is not located). **Where:** role menu. **From:** PLUGINS.md.

### P.21. CustomRPC (owner: ctyzc; v1.0)

**Left:** the settings page and the preview (the RPC and `/phoecord rpc` are done). **Where:** settings. **From:** PLUGINS.md.

### P.22. Experiments (owner: ctyzc; v1.0)

**Left:** the developer menu and the settings page (the data is done). **Where:** settings. **From:** PLUGINS.md.

### P.23. BetterSessions (owner: ctyzc; v1.0)

**Left:** the names, badge and icons in the sessions list (alerts and `/phoecord sessions` are done). **Where:** settings. **From:** PLUGINS.md.

### P.24. VcNarrator (owner: buslan; v1.0)

**Left:** speech (TTS) and the test button (the notifications are done). **Where:** voice. **From:** PLUGINS.md.

### P.25. CallTimer (owner: buslan; v1.0)

**Left:** the hover card on a voice user (the timer is done). Written (static on 0.1.0.2498): the join times, `hooks::hover_card` and `hooks::voice_user_card` on the row builder; the live run is 2.5.1. **Where:** voice. **From:** PLUGINS.md.

### P.26. AddAttachments (owner: not assigned; 1.x)

**Left:** everything. **Where:** chat input, message rows, reactions, pickers. **From:** 3.2.1.

### P.27. BetterGifPicker (owner: not assigned; 1.x)

**Left:** everything. **Where:** chat input, message rows, reactions, pickers. **From:** 3.2.1.

### P.28. BetterUploadButton (owner: not assigned; 1.x)

**Left:** everything. **Where:** chat input, message rows, reactions, pickers. **From:** 3.2.1.

### P.29. CharacterCounter (owner: not assigned; 1.x)

**Left:** everything. **Where:** chat input, message rows, reactions, pickers. **From:** 3.2.1.

### P.30. CopyEmojiMarkdown (owner: ctyzc; 1.x)

**Left:** everything. **Where:** chat input, message rows, reactions, pickers. **From:** 3.2.1.

### P.31. CopyFileContents (owner: ctyzc; 1.x)

**Left:** everything. **Where:** chat input, message rows, reactions, pickers. **From:** 3.2.1.

### P.32. DontRoundMyTimestamps (owner: ken; 1.x)

**Done:** `dont_round_my_timestamps`, Vencord's port (moment's `relativeTimeRounding(Math.floor)`): Phoenix's `relativeTime` (`intl/src/relative.rs`) rounds seconds to years with six calls to the runtime's `round`, pointed at its `floor`; the next-change function's `round(x) + 0.5` becomes `floor(x) + 1.0` (`locate::relative_time`, eight patches, all or none); found on 0.1.0.2498 and 0.1.0.2208; stand-in tests.

**Left:** the live run (2.5.1).

### P.33. GifPaste (owner: Nanda, ported from Sunbird in 2.4.31; 1.x)

**Left:** everything. **Where:** chat input, message rows, reactions, pickers. **From:** 3.2.1.

### P.34. GreetStickerPicker (owner: not assigned; 1.x)

**Left:** everything. **Where:** chat input, message rows, reactions, pickers. **From:** 3.2.1.

### P.35. IrcColors (owner: not assigned; 1.x)

**Left:** everything. **Where:** chat input, message rows, reactions, pickers. **From:** 3.2.1.

### P.36. MentionAvatars (owner: not assigned; 1.x)

**Left:** everything. **Where:** chat input, message rows, reactions, pickers. **From:** 3.2.1.

### P.37. NoMaskedUrlPaste (owner: not assigned; 1.x)

**Left:** everything. **Where:** chat input, message rows, reactions, pickers. **From:** 3.2.1.

### P.38. NoMiddleClickPaste (owner: not assigned; 1.x)

**Left:** everything. **Where:** chat input, message rows, reactions, pickers. **From:** 3.2.1.

### P.39. NoServerEmojis (owner: not assigned; 1.x)

**Left:** everything. **Where:** chat input, message rows, reactions, pickers. **From:** 3.2.1.

### P.40. NoTypingAnimation (owner: not assigned; 1.x)

**Left:** everything. **Where:** chat input, message rows, reactions, pickers. **From:** 3.2.1.

### P.41. PreviewMessage (owner: ctyzc; 1.x)

**Left:** everything. **Where:** chat input, message rows, reactions, pickers. **From:** 3.2.1.

### P.42. QuickMention (owner: not assigned; 1.x)

**Left:** everything. **Where:** chat input, message rows, reactions, pickers. **From:** 3.2.1.

### P.43. RevealAllSpoilers (owner: ctyzc; 1.x)

**Left:** everything. **Where:** chat input, message rows, reactions, pickers. **From:** 3.2.1.

### P.44. StickerPaste (owner: not assigned; 1.x)

**Left:** everything. **Where:** chat input, message rows, reactions, pickers. **From:** 3.2.1.

### P.45. SuperReactionTweaks (owner: not assigned; 1.x)

**Left:** everything. **Where:** chat input, message rows, reactions, pickers. **From:** 3.2.1.

### P.46. AlwaysAnimate (owner: jinjer; 1.x)

**Left:** everything. **Where:** pictures, GIFs, embeds, downloads, links. **From:** 3.2.2.

### P.47. BetterGifAltText (owner: jinjer; 1.x)

**Left:** everything. **Where:** pictures, GIFs, embeds, downloads, links. **From:** 3.2.2.

### P.48. BetterYouTubeEmbeds (owner: jinjer; 1.x)

**Left:** everything. **Where:** pictures, GIFs, embeds, downloads, links. **From:** 3.2.2.

### P.49. DirectFileDownload (owner: jinjer; 1.x)

**Left:** everything. **Where:** pictures, GIFs, embeds, downloads, links. **From:** 3.2.2.

### P.50. FixSpotifyEmbeds (owner: jinjer; 1.x)

**Left:** everything. **Where:** pictures, GIFs, embeds, downloads, links. **From:** 3.2.2.

### P.51. HideMedia (owner: jinjer; 1.x)

**Left:** everything. **Where:** pictures, GIFs, embeds, downloads, links. **From:** 3.2.2.

### P.52. ImageFilename (owner: jinjer; 1.x)

**Left:** everything. **Where:** pictures, GIFs, embeds, downloads, links. **From:** 3.2.2.

### P.53. ImageLink (owner: jinjer; 1.x)

**Left:** everything. **Where:** pictures, GIFs, embeds, downloads, links. **From:** 3.2.2.

### P.54. OpenInApp (owner: jinjer; 1.x)

**Left:** everything. **Where:** pictures, GIFs, embeds, downloads, links. **From:** 3.2.2.

### P.55. ReplaceGoogleSearch (owner: jinjer; 1.x)

**Left:** everything. **Where:** pictures, GIFs, embeds, downloads, links. **From:** 3.2.2.

### P.56. UnlockedAvatarZoom (owner: jinjer; 1.x)

**Left:** everything. **Where:** pictures, GIFs, embeds, downloads, links. **From:** 3.2.2.

### P.57. RoleColorEverywhere (owner: not assigned; 1.x)

**Left:** everything. **Where:** rail, channel and member lists, roles, friends. **From:** 3.2.3.

### P.58. BetterRoleDot (owner: not assigned; 1.x)

**Left:** everything. **Where:** rail, channel and member lists, roles, friends. **From:** 3.2.3.

### P.59. ColorSighted (owner: not assigned; 1.x)

**Left:** everything. **Where:** rail, channel and member lists, roles, friends. **From:** 3.2.3.

### P.60. JumpToTop (owner: ctyzc; 1.x)

**Left:** everything. **Where:** rail, channel and member lists, roles, friends. **From:** 3.2.3.

### P.61. KeepCurrentChannel (owner: ken; 1.x)

**Done:** nothing to port. Vencord's plugin saves the channel on `CHANNEL_SELECT` and goes back to it after a reload or an account switch; Phoenix keeps its place natively in its local store: the keys `libdiscord.last_selected_guild`, `libdiscord.selected_channels` (per server) and `libdiscord.navigation_history` are in 0.1.0.2498 (static).

**Left:** the live confirmation (2.5.1): restart the client in a server's channel, then switch servers and come back; if Phoenix does not come back, the plugin is reopened.

### P.62. MutedServersActivityBadge (owner: not assigned; 1.x)

**Left:** everything. **Where:** rail, channel and member lists, roles, friends. **From:** 3.2.3.

### P.63. NoOnboardingDelay (owner: ken; 1.x)

**Done:** `no_onboarding_delay`, Vencord's port: the onboarding page's two 3-second timer awaits (`nav/member/onboarding.rs`, async blocks that then update the page) made zero by two loader patches (`locate::onboarding`: `push 3; pop r8; xor r9d, r9d; call` → `push 0`, the timer helper answers ready for a zero duration); found on 0.1.0.2498 and 0.1.0.2208; stand-in tests.

**Left:** the live run (2.5.1). **Where:** rail, channel and member lists, roles, friends. **From:** 3.2.3.

### P.64. NoSystemBadge (owner: not assigned; 1.x)

**Left:** everything. **Where:** rail, channel and member lists, roles, friends. **From:** 3.2.3.

### P.65. OnePingPerDM (owner: ctyzc; 1.x)

**Left:** everything. **Where:** rail, channel and member lists, roles, friends. **From:** 3.2.3.

### P.66. PermissionFreeWill (owner: not assigned; 1.x)

**Left:** everything. **Where:** rail, channel and member lists, roles, friends. **From:** 3.2.3.

### P.67. PlainFolderIcon (owner: not assigned; 1.x)

**Left:** everything. **Where:** rail, channel and member lists, roles, friends. **From:** 3.2.3.

### P.68. SortFriendRequests (owner: ctyzc; 1.x)

**Left:** everything. **Where:** rail, channel and member lists, roles, friends. **From:** 3.2.3.

### P.69. AccountPanelServerProfile (owner: not assigned; 1.x)

**Left:** everything. **Where:** account panel, profiles. **From:** 3.2.4.

### P.70. BetterActivities (owner: ken; 1.x)

**Done:** `better_activities`, the userplugin's port (Equicord `betterActivities`): a shared `Activities` model from the presences (as PlatformIndicators collects them; your own from your sessions), in the loader's observer; the member list's marks row (`hooks/name_icons.rs`) starts with an icon per activity (the userplugin's picture rules, the client's image element, `iconSize` 10 to 20 px, Twitch and default glyphs); the profile's "Activities" section lists every activity but the custom status (`userPopout`); application icons for games without assets through `GET /applications/{id}/rpc` on a timer, two at a time, only where the host has network (in-process).

**Left:** the live run (2.5.1); `removeGameActivityStatus` (hook on the client's own activity line), tooltips on the icons, the carousel style.

### P.71. SecretRingToneEnabler (owner: not assigned; 1.x)

**Left:** everything. **Where:** voice, calls, sounds. **From:** 3.2.5.

### P.72. SoundboardToVoice (owner: not assigned; 1.x)

**Left:** everything. **Where:** voice, calls, sounds. **From:** 3.2.5.

### P.73. StreamerModeOnStream (owner: ken; 1.x)

**Done:** `streamer_mode_on_stream`, Vencord's port: the gateway's `STREAM_CREATE` / `STREAM_DELETE` whose `stream_key` ends in your id call the additive `Host::set_streamer_mode(on)` (default `Err`, not in the frozen WIT); a refusal is logged once per run; stand-in tests.

**Left:** the switch: find Phoenix 0.1.0.2498's streamer mode toggle in RE (the toggle in the client's settings and the state it writes), implement `Host::set_streamer_mode` in the loader's host, then add the plugin to `OBSERVER_PLUGINS` so the loader's copy switches it behind the proxy; live run in 2.5.1. **Where:** voice, calls, sounds. **From:** 3.2.5.

### P.74. VoiceChatDoubleClick (owner: not assigned; 1.x)

**Left:** everything. **Where:** voice, calls, sounds. **From:** 3.2.5.

### P.75. BetterSearch (owner: ctyzc; 1.x)

**Left:** everything. **Where:** search, settings, the rest. **From:** 3.2.6.

### P.76. BetterSettings (owner: not assigned; 1.x)

**Left:** everything. **Where:** search, settings, the rest. **From:** 3.2.6.

### P.77. FullSearchContext (owner: not assigned; 1.x)

**Left:** everything. **Where:** search, settings, the rest. **From:** 3.2.6.

### P.78. LoadingQuotes (owner: not assigned; 1.x)

**Left:** everything. **Where:** search, settings, the rest. **From:** 3.2.6.

### P.79. oneko (owner: ken; 1.x)

**Done:** `oneko`, Vencord's port: `oneko.js`'s steps as plain data (`ui/oneko.rs`: 10 px a step, 48 px reach, alert, idle sleeping and scratching, the sprite table), drawn by the loader in a layered, click-through popup owned by the client's main window (`oneko_window.rs`; no GPUI element, no signature, no client redraws): every 100 ms toward the cursor as last seen over the client, in logical pixels, scaled by the window's DPI; Vencord's sprite sheet fetched once per run and decoded with `image`; stand-in tests of the steps and the frame cut, loader clippy for Windows (gnu) clean.

**Left:** the live run (2.5.1).

### P.80. TypingIndicator (owner: buslan; v1.0)

**Left:** the icon or dots in the channel list while someone types (the data and `/phoecord typing` are done); needs a GPUI decoration on the channel row. **Where:** channel list. **From:** 2.4.27 (its source code needs a GPUI layer PhoeCord does not have, so it is written here).

### P.81. MemberCount (owner: buslan; v1.0)

**Left:** the online and total counts in the server tooltip and lists (the data and `/phoecord members` are done); needs a GPUI tooltip layer. **Where:** server rail tooltip, member list. **From:** 2.4.27 (its source code needs a GPUI layer PhoeCord does not have, so it is written here).

### P.82. UserVoiceShow (owner: buslan; v1.0)

**Left:** the voice icon in the DM list and the profile popout (the member list icon is done, 2.4.27). **Where:** DM list, profile popout. **From:** 2.4.27 (its source code needs a GPUI layer PhoeCord does not have, so it is written here).

### P.83. PictureInPicture (owner: jinjer; 1.x)

**Left:** the button on the client's own video and the hand-over of its playback (`VideoPlayer`'s pause and seek); moved from 2.3.18 so it does not hold v1.0 (ruling 2026-12-11). Its RE needs buslan's probes on Stable 2.0.101321 (jinjer has only macOS): the viewer offsets and probe v9 (`phoecord-recon` #14). **Where:** media viewer, video. **From:** 2.3.18.
