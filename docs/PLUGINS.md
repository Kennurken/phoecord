# Plugins

Checked against Vencord's plugin list: 23.11.2026 (vencord.dev/plugins, 173 entries).

**Goal: every Vencord plugin that makes sense on a native client, plus the owner's own userplugins.** This page maps each one to where it lives in PhoeCord. Names match Vencord's so settings import 1:1 (`phoecord import-vencord`); our ids are the `snake_case` form (`MessageLogger` → `message_logger`). Plugins are rebuilt on the PhoeCord Plugin API; Vencord code may be adapted with attribution, since both projects are GPL-3.0-or-later. How to port one: [`PORTING_PLUGINS.md`](PORTING_PLUGINS.md).

Visual plugins and panels are in scope, not only network ones: every 🎨 plugin and every Vencord panel gets a Phoenix implementation (Phase 2 and 1.x). ⛔ is only for what does not exist on a native client (DevTools, CSS fixes, web-only features), and ♻️ for what PhoeCord replaces with its own version.

**On by default:** `no_track` only, as in Vencord. Everything else is off until the user turns it on.

**Language:** a plugin's notifications and `/phoecord` answers speak the user's language (English or Russian) through `Host::t` and the plugin's own `.ftl` bundle; how a plugin adds strings is in [`PORTING_PLUGINS.md`](PORTING_PLUGINS.md) §3.3. Translated so far: the `/phoecord` command itself (`plugins`, `toggle`, the "plugin is off" answer), RelationshipNotifier, BetterSessions (alert and `/phoecord sessions`) and VcNarrator (notification title; the message templates are the user's). The other plugins' `/phoecord` answers stay English: translating them is not planned (owner's ruling, 2026-11-25).

| Layer | What it means | When | Count |
|:---|:---|:---|---:|
| 🌐 Network | Done fully in the proxy; works on today's Discord and on Phoenix | Phase 1 (stage 1.2) | 39 |
| 🌐 + 🎨 | Data part in the proxy now (or a `/phoecord` command), on-screen part with UI hooks | Phase 1 + Phase 2 | 28 |
| 🎨 UI | Needs hooks into the client's own code | Phase 2 (from stage 2.3) | 88 |
| 🖌️ Theme | Done by the theme engine (palette, spacing) | Phase 2 (stage 2.3) | 3 |
| ♻️ Replaced | PhoeCord provides it natively in another form | as noted | 6 |
| ⛔ N/A | Web-only, DevTools-only, Vencord internals or out of scope | never | 19 |

Total: 169 Vencord plugins, 4 Vencord core modules, 10 userplugins. Phase 1 ships **67** of them, fully or in their network part.

Release targets (owner's rulings, 2026-11-26), in the **v1.0** column of every table:

| v1.0 | What it means | Count |
|:---|:---|---:|
| `v1.0` | In v1.0, network and on-screen parts: every 🌐 and 🌐 + 🎨 plugin, the theme engine (🖌️), 2.4.1's nine and the 29 🎨 plugins below | 96 |
| `1.x` | After v1.0, until parity | 60 |
| `—` | Not in any release: ⛔ (ShowHiddenChannels among them, removed 2026-11-26; FakeDeafenDetector, removed 2026-11-30), ♻️ (PhoeCord does it its own way), and USRBG, Decor and TrustMeBro (ruled out; ReviewDB writes and FixImagesQuality's default mode are out too, their other parts stay) | 29 |

The 29 🎨 plugins of v1.0 (RoleColorEverywhere moved to 1.x, 3.2.3, ruling 2026-12-04): BetterFolders, ShowMeYourName, CallTimer, ImageZoom, PinDMs, ShowConnections, ReverseImageSearch, FavoriteEmojiFirst, MessageClickActions, ReplyTimestamp, TypingTweaks, VolumeBooster, VoiceDownload, AlwaysTrust, SpotifyControls, CopyUserURLs, BetterRoleContext, ShowAllMessageButtons, UserMessagesPronouns, ForceOwnerCrown, BiggerStreamPreview, ExpressionManager, ShikiCodeblocks, QuickReply, NoUnblockToJump, ShowTimeoutDuration, MoreQuickReactions, PictureInPicture, BlurNSFW. No usage data exists, so this is a judgment, not a measurement; reserves: ServerListIndicators, MutedServersActivityBadge, AlwaysAnimate, CopyEmojiMarkdown, FullSearchContext, KeepCurrentChannel, oneko, BetterActivities.

## Vencord plugins

| Plugin | What it does | Layer | v1.0 | Where |
|:---|:---|:---|:---|:---|
| AccountPanelServerProfile | Right-click the account panel to open your server profile | 🎨 UI | 1.x | 3.2.4 |
| AddAttachments | Add attachments while editing a message | 🎨 UI | 1.x | 3.2.1 |
| AlwaysAnimate | Animate everything that can be animated | 🎨 UI | 1.x | 3.2.2 |
| AlwaysExpandRoles | Expand the role list in profile popouts | 🎨 UI | 1.x | 3.2.3 |
| AlwaysTrust | Skip untrusted-domain and suspicious-file warnings | 🎨 UI | v1.0 | done: 2.3.20: hooks written (`[plugins.always_trust]`), off by default, signatures for 0.1.0.2208, not checked live |
| AnonymiseFileNames | Anonymise uploaded file names | 🌐 Network | v1.0 | done (cloud uploads; the per-file toggle button is Phase 2) |
| AutoDNDWhilePlaying | Set your status automatically while a game runs | 🌐 Network | v1.0 | done (shown status only, the setting stays) |
| BetterFolders | Server folders in their own sidebar | 🎨 UI | v1.0 | 2 |
| BetterGifAltText | GIF alt text from tags or file name | 🎨 UI | 1.x | 3.2.2 (Vencord only changes how the client renders the image; nothing is sent) |
| BetterGifPicker | Open the GIF picker on favourites | 🎨 UI | 1.x | 3.2.1 |
| BetterRoleContext | Copy colour, edit role, view icon in role menus | 🎨 UI | v1.0 | partial: 2.4.14: code done (`better_role_context`): "Copy Role Color" (`#rrggbb`), "View Role Icon" (in the `roleIconFileFormat` format, png by default) and "Copy Role ID" run on a role as Discord sends it; no entry is shown, because Phoenix has no role menu (2.3.11's menus are message, user, channel and server); not ported: "Edit Role" and "View Role Members", which open Discord's own server settings and member list, which a plugin cannot open on Phoenix; the live run is 2.5.1 |
| BetterRoleDot | Copy role colour on click; dot and colour together | 🎨 UI | 1.x | 3.2.3 |
| BetterSearch | Extra message search options | 🎨 UI | 1.x | 3.2.6 |
| BetterSessions | Exact timestamps and names for sessions, new-session alerts | 🌐 + 🎨 | v1.0 | done: data — new-session alerts, `/phoecord sessions` / 2 (names, badge, icons) |
| BetterSettings | Faster settings menu | 🎨 UI | 1.x | 3.2.6 |
| BetterUploadButton | Single-click upload, right-click menu | 🎨 UI | 1.x | 3.2.1 |
| BetterYouTubeEmbeds | No ads and no UMG blocks in YouTube embeds | 🎨 UI | 1.x | 3.2.2 |
| BiggerStreamPreview | Bigger stream previews | 🎨 UI | v1.0 | 2 |
| BlurNSFW | Blur NSFW attachments until hovered | 🎨 UI | v1.0 | done: in-process on Phoenix the row of a message with a picture or video in an NSFW channel is nearly invisible until hovered (2.3.18; `ignoredChannels`) / 2 (blurring the picture itself; `blurAmount`) |
| CallTimer | Timer in voice calls | 🎨 UI | v1.0 | 2 |
| CharacterCounter | Character counter in the chat input | 🎨 UI | 1.x | 3.2.1 |
| ClearURLs | Strip tracking parameters from links you send | 🌐 Network | v1.0 | done |
| ClientTheme | Custom client colour | 🖌️ Theme | v1.0 | 2.4.15 |
| ColorSighted | Remove colourblind status icons | 🎨 UI | 1.x | 3.2.3 |
| ConsoleJanitor | Silence console noise | ⛔ N/A | — | web console only |
| ConsoleShortcuts | Console aliases | ⛔ N/A | — | web console only |
| CopyEmojiMarkdown | Copy emoji as markdown | 🎨 UI | 1.x | 3.2.1 |
| CopyFileContents | Copy text attachment contents | 🎨 UI | 1.x | 3.2.1 |
| CopyUserURLs | Copy user URL from the context menu | 🎨 UI | v1.0 | ✅ 2.4.14 (`copy_user_urls`): "Copy User URL" in the user menu copies `<https://discord.com/users/{id}>` to the clipboard (shown as a notification through the proxy); the live run is 2.5.1 |
| CrashHandler | Recover from crashes | ♻️ Replaced | — | loader degradation (ARCHITECTURE.md) |
| CustomCommands | Your own slash commands and tags | 🌐 Network | v1.0 | done — `/phoecord tags`, `/phoecord tag` |
| CustomIdle | Change or disable auto-idle | 🌐 Network | v1.0 | done (0 or over 10 minutes; `/phoecord exitidle`) |
| CustomRPC | Fully custom Rich Presence | 🌐 Network | v1.0 | done — settings in `config.toml`, `/phoecord rpc` / 2 (settings page, preview) |
| Dearrow | Less clickbait YouTube embed titles and thumbnails | 🌐 Network | v1.0 | done: titles replaced in new and loaded messages; thumbnails behind `replaceElements = 0` (off by default, unverified on a live client: the client's CSP may block them); the toggle button is Phase 2 |
| Decor | Custom avatar decorations | 🌐 + 🎨 | — | not written; the CDN picture hook it needs is in (task 2.3.8, not run on Phoenix), the client loads the picture from the Discord CDN by hash *(2)* |
| DevCompanion | Vencord developer companion | ⛔ N/A | — | Vencord dev tool |
| DirectFileDownload | Download files directly | 🎨 UI | 1.x | 3.2.2 |
| DisableCallIdle | Never kicked from idle DM calls | 🎨 UI | 1.x | 3.2.5 |
| DisableDeepLinks | Stop web deep links | ⛔ N/A | — | web only |
| DontRoundMyTimestamps | Round relative timestamps down | 🎨 UI | 1.x | 3.2.1 |
| Experiments | Discord experiments and dev features | 🌐 + 🎨 | v1.0 | done: data — `/phoecord experiments`; optional STAFF flag `enableIsStaff` (off, ban risk) / 2 (dev menu, settings page) |
| ExpressionManager | Clone, edit, delete emoji and stickers | 🎨 UI | v1.0 | 2 |
| F8Break | Pause on F8 with DevTools | ⛔ N/A | — | DevTools only |
| FakeNitro | Fake emoji and stickers, Nitro themes, Nitro stream quality | 🌐 Network | v1.0 | done: emoji; stickers, stream 1.2.5 / 2.4.9: data for the on-screen part (your real tier, received fake emoji and sticker links by message: `fake_nitro_view`; `transformEmojis`, `transformStickers`, `transformCompoundSentence`); 2.4.11: the notice on a message with fake emoji or stickers; 2.4.10: on Phoenix the emoji and stickers are drawn as pictures over that line (the 2.4.12 image element), and then their image embeds and sticker GIFs are hidden; not checked live |
| FakeProfileThemes | Profile themes hidden in the bio | 🌐 Network | v1.0 | done |
| FavoriteEmojiFirst | Favourite emoji first in autocomplete | 🎨 UI | v1.0 | 2 |
| FixCodeblockGap | Remove the gap under code blocks | 🖌️ Theme | v1.0 | 2.4.15 |
| FixImagesQuality | Load images at original resolution | 🌐 Network | v1.0 | done: `originalImagesInChat` (image attachments, network layer); the default mode in-process on Phoenix (task 2.3.9, UI hook; not the image viewer); the live run is 2.5.1 (closed when the code is in, ruling 2026-12-04) |
| FixSpotifyEmbeds | Volume for Spotify embeds | 🎨 UI | 1.x | 3.2.2 |
| ForceOwnerCrown | Owner crown on large servers | 🎨 UI | v1.0 | ✅ 2.3.13 (`force_owner_crown`, `hooks::name_icons`): 👑 pinned at the bottom-right of the server owner's row in the member list; the server is the one whose member list the client asks for (op 14, op 37 naming one server, or a `SYNC`); the live run is 2.5.1 |
| FriendInvites | Friend invite links via commands | 🌐 Network | v1.0 | done — `/phoecord create-friend-invite`, `view-friend-invites`, `revoke-friend-invites` |
| FullSearchContext | Full context menus on search results | 🎨 UI | 1.x | 3.2.6 |
| GameActivityToggle | Toggle showing your game | 🌐 Network | v1.0 | done |
| GifPaste | Insert GIF links instead of sending | 🎨 UI | 1.x | 3.2.1 |
| GifProviderSwitcher | Tenor or Giphy for GIF search | 🌐 Network | v1.0 | done: `gif_provider_switcher` (setting `provider`; the selector in the picker and `/tenor` are Phase 2 UI); unverified on a live client |
| GreetStickerPicker | Pick any greet sticker | 🎨 UI | 1.x | 3.2.1 |
| HideMedia | Hide attachments and embeds per message | 🎨 UI | 1.x | 3.2.2 |
| IgnoreActivities | Hide chosen activities from your status | 🌐 Network | v1.0 | done — `/phoecord activities`, `/phoecord ignoreactivity` |
| iLoveSpam | Show messages from likely spammers | 🌐 Network | v1.0 | done |
| ImageFilename | Image file name on hover | 🎨 UI | 1.x | 3.2.2 |
| ImageLink | Never hide image links | 🎨 UI | 1.x | 3.2.2 (the client decides from the embed type; no wire field keeps the link) |
| ImageZoom | Scroll to zoom images | 🎨 UI | v1.0 | 2 |
| ImplicitRelationships | Implicit relationships in Friends | 🌐 + 🎨 | v1.0 | done: data — `/phoecord implicit` / 2 (Friends tab) |
| IrcColors | Unique username colours | 🎨 UI | 1.x | 3.2.1 |
| JumpToTop | Jump to the first message | 🎨 UI | 1.x | 3.2.3 |
| KeepCurrentChannel | Return to the last channel after reload | 🎨 UI | 1.x | 3.2.3 |
| LoadingQuotes | Custom loading quotes | 🎨 UI | 1.x | 3.2.6 |
| MemberCount | Online, total and voice member counts | 🌐 + 🎨 | v1.0 | done: data — `/phoecord members` / 2 (counters in lists) |
| MentionAvatars | Avatars and role icons in mentions | 🎨 UI | 1.x | 3.2.1 |
| MessageClickActions | Click to delete, double-click to edit or reply | 🎨 UI | v1.0 | partial: 2.4.13: the rule and the settings are done (`message_click_actions`: `decide` is Vencord's `onMessageClick`, `enableDeleteOnClick`, `enableDoubleClickToEdit`, `enableDoubleClickToReply`, `requireModifier`; delete through `host.rest`); not wired: a click on a row and Backspace are not reachable from a plugin yet (no hook on the row's click count and modifiers, needs RE), so nothing triggers it; the wiring is 2.4.18; the live run: 2.5.1 |
| MessageLatency | Mark messages that were slow to send | 🌐 + 🎨 | v1.0 | done: data — `/phoecord latency` / 2 (indicator) |
| MessageLinkEmbeds | Previews of linked messages | 🌐 + 🎨 | v1.0 | done: data — a rich embed per linked message, `/phoecord linkembeds` / 2 (message component) |
| MessageLogger | Keep deleted and edited messages | 🌐 + 🎨 | v1.0 | done: data / 2.3.4: on Phoenix (in-process) a deleted message's row is struck through and labelled "Deleted", an edited one is labelled "Edited", the earlier versions show on hover, and the message's text is not marked (through the proxy it is); not checked live; 2.4.9: data for Vencord's edit times, history window, removed attachments and log clearing (`Mark`), menu entries to clear a message's or a channel's log (shown on every message and channel), `logDeletes`, `logDeletedAttachments`, `ignoreUsers` / `Channels` / `Guilds`, ephemeral messages not kept; 2.4.9 UI: on Phoenix the row is drawn styled, replacing 2.3.4's marks when the style functions are found: `deleteStyle` (red text or a red wash), `inlineEdits` (versions with times, or a "History" button), `collapseDeleted`, removed attachments; not checked live; 2.4.10: the history window ("View Edit History" in the message menu, a modal on Phoenix), not checked live; 2.4.11: on Phoenix the Up arrow, `s///` and `+:emoji:` skip deleted messages (`+:emoji:` checked live), and a deleted message's menu leaves out the actions that would fail |
| MoreQuickReactions | More quick reactions | 🎨 UI | v1.0 | done (2.4.23): the hover bar's count patched in the client (`reactionCount`, 5, 1 to 20 on Phoenix; Vencord allows 0 to 42), structural locator, found on 0.1.0.2208 and 0.1.0.2498 offline; a restart applies a change; not run on Phoenix (2.5.1) |
| MusicRichPresence | Last.fm and ListenBrainz Rich Presence | 🌐 Network | v1.0 | done (a self-hosted ListenBrainz: `listenbrainzHost` + `fetch_hosts`) |
| MutedServersActivityBadge | Activity badge on muted servers | 🎨 UI | 1.x | 3.2.3 |
| MutualGroupDMs | Mutual group DMs on profiles | 🌐 + 🎨 | v1.0 | done: data — `/phoecord mutualgdms <user>` / 2 (profile tab) |
| NewGuildSettings | Auto-mute and set up servers you join | 🌐 Network | v1.0 | done: new servers get your mute/suppress settings, `/phoecord newguildsettings` |
| NoBlockedMessages | Hide blocked users' messages completely | 🌐 Network | v1.0 | done (history filtering is opt-in: `filter_history`; a filtered page is topped up from the next ones, 2.4.23) |
| NoDevtoolsWarning | Hide the DevTools warning | ⛔ N/A | — | DevTools only |
| NoF1 | Disable the F1 help key | 🎨 UI | 1.x | 3.2.6 |
| NoMaskedUrlPaste | No masked link on paste over text | 🎨 UI | 1.x | 3.2.1 |
| NoMiddleClickPaste | No middle-click paste on Linux | 🎨 UI | 1.x | 3.2.1 |
| NoMosaic | Remove the image mosaic | 🖌️ Theme | v1.0 | 2.4.15 |
| NoOnboardingDelay | Skip the onboarding delay | 🎨 UI | 1.x | 3.2.3 |
| NoPendingCount | Hide pending request counts | 🎨 UI | 1.x | 3.2.3 (counts are computed on the client; hiding them on the wire would hide the requests too) |
| NoProfileThemes | Remove other people's Nitro profile themes | 🌐 Network | v1.0 | done |
| NoReplyMention | Reply without a ping by default | 🌐 Network | v1.0 | done |
| NoServerEmojis | No server emoji in autocomplete | 🎨 UI | 1.x | 3.2.1 |
| NoSystemBadge | No taskbar unread badge | 🎨 UI | 1.x | 3.2.3 |
| NoTrack | Block analytics and crash reports (on by default) | 🌐 Network | v1.0 | done |
| NoTypingAnimation | No typing dots animation | 🎨 UI | 1.x | 3.2.1 |
| NoUnblockToJump | Jump to blocked users' messages | 🎨 UI | v1.0 | done: 2.3.20: hook written (`[plugins.no_unblock_to_jump]`), off by default, signature for 0.1.0.2208, not checked live |
| NotificationVolume | Separate notification volume | 🎨 UI | 1.x | 3.2.5 |
| oneko | A cat that follows the mouse | 🎨 UI | 1.x | 3.2.6 |
| OnePingPerDM | One ping per DM sender until read | 🎨 UI | 1.x | 3.2.3 |
| OpenInApp | Open links in their apps | 🎨 UI | 1.x | 3.2.2 |
| OverrideForumDefaults | Your own forum layout and sort | 🌐 Network | v1.0 | done: default forum layout and sort rewritten in payloads |
| PauseInvitesForever | Pause invites indefinitely | 🌐 + 🎨 | v1.0 | done: data — `/phoecord pauseinvites` / 2 (invite dialog link) |
| PermissionFreeWill | No client-side permission limits | 🎨 UI | 1.x | 3.2.3 |
| PermissionsViewer | View user, channel and role permissions | 🎨 UI | v1.0 | partial: 2.4.9: data done (`permissions_viewer`: a member's "granted by" list, a server's roles, a channel's overwrites, effective permissions; `permissionsSortOrder`; on Phoenix the profile writes the list as text, not checked live); 2.4.9 UI: on the Phoenix profile, the owner badge and a chip per permission (Administrator red, folded past 12), not checked live; 2.4.10: "Permissions" (user menu), "Server Permissions" and "Channel Permissions" open the popout's and the modal's views as windows on Phoenix, not checked live; 2.4.16: the profile's roles button ("View Permissions") opens the member's window, which has "Role Details" (the member's roles and what each allows), and role icons beside role names in the windows (emoji in the text, a role's picture above its line), not checked live; not ported: the button beside the client's own role pills (not located), the popout's sort-order switch |
| petpet | /petpet headpat GIF command | 🌐 Network | v1.0 | done — `/phoecord petpet` |
| PictureInPicture | Picture-in-picture for videos | 🎨 UI | v1.0 | 2 |
| PinDMs | Pin DMs to the top | 🎨 UI | v1.0 | 2 |
| PlainFolderIcon | Plain folder icons | 🎨 UI | 1.x | 3.2.3 |
| PlatformIndicators | Desktop, mobile, web indicators | 🌐 + 🎨 | v1.0 | done: data — `/phoecord platforms`; 2.4.9: indicators per user for the UI (desktop, mobile, web, console, VR; your own from your sessions), 2.4.9 UI: on Phoenix, platform pills with a status dot on the profile and on each member list row (text glyphs); the member list pills checked live (2.4.9 fix, recon #9) |
| PreviewMessage | Preview a message before sending | 🎨 UI | 1.x | 3.2.1 |
| QuickMention | Quick mention button | 🎨 UI | 1.x | 3.2.1 |
| QuickReply | Reply and edit with keybinds | 🎨 UI | v1.0 | 2 |
| ReactErrorDecoder | Readable React errors | ⛔ N/A | — | React only |
| ReadAllNotificationsButton | Read all notifications at once | 🌐 + 🎨 | v1.0 | done: data — `/phoecord readall` / 2 (button) |
| RelationshipNotifier | Notify when someone removes you | 🌐 Network | v1.0 | done |
| ReplaceGoogleSearch | Other search engines in menus | 🎨 UI | 1.x | 3.2.2 |
| ReplyTimestamp | Timestamp on reply previews | 🎨 UI | v1.0 | done: 2.4.13: the time of the replied-to message (Vencord's `[12:30]`, with the day when it is not the reply's day) as a line under the reply, from the messages' snowflakes; Phoenix's reply preview is not reachable, so it is not inside the preview; the live run: 2.5.1 |
| RevealAllSpoilers | Reveal all spoilers in a message | 🎨 UI | 1.x | 3.2.1 |
| ReverseImageSearch | Reverse image search in menus | 🎨 UI | v1.0 | ✅ 2.4.14 (`reverse_image_search`): "Search Image" in the message menu takes the message's first image (attachment, else embed) and opens a window with Vencord's seven engines and "All", each opening the engine in the browser; without a window the first engine's link is opened or shown. Not ported: the image menu (Phoenix has none) and picking among several images of one message; the live run is 2.5.1 |
| ReviewDB | Reviews on user profiles | 🌐 + 🎨 | v1.0 | done: data — `/phoecord reviews` (read only); profile section (2.4.23): a profile the client opens has its first page of reviews read on a timer into `review_db::shared_reviews`, which 2.3.14's profile hook shows; not run on Phoenix (2.5.1). Writing is out: it needs a token header, which stays refused |
| RoleColorEverywhere | Top role colour everywhere | 🎨 UI | 1.x | 3.2.3 (moved from 2.3.13, ruling 2026-12-04) |
| SecretRingToneEnabler | Always the secret ringtone | 🎨 UI | 1.x | 3.2.5 |
| SendTimestamps | Send timestamps with shortcuts | 🌐 Network | v1.0 | done (the picker button is Phase 2) |
| ServerInfo | Server info view | 🌐 + 🎨 | v1.0 | done: data — `/phoecord serverinfo`, with your friends, blocked and ignored users in that server (one gateway op 8) / 2 (menu item, modal) |
| ServerListIndicators | Online friends or server count in the list | 🎨 UI | 1.x | 3.2.3 |
| ShikiCodeblocks | VS Code-style code blocks | 🎨 UI | v1.0 | partial: 2.4.13: all five settings (`theme` with Vencord's 61 links, `customTheme`, `tryDiscordHighlighter`, `useDevIcon`, `bgOpacity`); the code blocks of a message are coloured with a lexer of this port (Rust, C-like, Python, shell, SQL, JSON, YAML/TOML, markup) and a palette per theme (13 themes have their own, the rest take the dark or the light default) in a card under the message; the client's own block cannot be replaced, `customTheme` is not fetched, no language icons (a name only); the live run: 2.5.1 |
| ShowAllMessageButtons | Always show all message buttons | 🎨 UI | v1.0 | done: 2.3.20: hook written (`[plugins.show_all_message_buttons]`), off by default, signature for 0.1.0.2208, not checked live. It forces Shift in the client's cache of held modifiers, not only for the message row: other Shift-gated hover reveals show too, the buttons appear from the first key press after start, and pressing Shift alone is no longer reported as a change. Key events carry the real Shift; whether a click reads the cache (Shift+click on "Delete message" deletes without asking) is checked in 2.5.1 |
| ShowConnections | Connected accounts in popouts | 🎨 UI | v1.0 | partial: on Phoenix (in-process) the profile lists the linked accounts as text (2.3.14), not checked live / 2 (icons and links); the rest: 2.4.17 (Nanda) |
| ShowHiddenChannels | Show channels you cannot open | ⛔ N/A | — | removed (owner's ruling, 2026-11-26): no longer works on any Discord client |
| ShowHiddenThings | Show hidden and moderator-only things | 🌐 + 🎨 | v1.0 | done: data — timeouts and paused invites, `/phoecord hiddenthings` / 2 (icons, mod view) |
| ShowMeYourName | Usernames next to nicknames | 🎨 UI | v1.0 | ✅ 2.3.13 (`show_me_your_name`): writes `first (second)` (Vencord's `mode` and `displayNames`) into the nicknames of the gateway dispatches the client is sent, so Phoenix draws it itself in chat, mentions, replies, the member list and the Activity panel; your own name is left alone; a moderator's `PATCH /guilds/{g}/members/{u}` gets the real nickname back, so the written one is never saved. Checked live on 0.1.0.2208 ([recon #8](https://github.com/Nanda070/phoecord-recon/issues/8)) |
| ShowTimeoutDuration | How long a timeout lasts | 🎨 UI | v1.0 | done: 2.4.13: the time left of the author's timeout counting down in red under the message (`displayStyle`: `ssalggnikool` always, `tooltip` while the row is hovered); Phoenix's timeout icon is not reachable; the live run: 2.5.1 |
| SilentMessageToggle | Button for silent messages | 🌐 + 🎨 | v1.0 | done: data and `/phoecord silent` / 2 (chat bar button) |
| SilentTyping | Hide that you are typing | 🌐 Network | v1.0 | done |
| SortFriendRequests | Sort friend requests by date | 🎨 UI | 1.x | 3.2.3 |
| SpotifyControls | Spotify player above the account panel | 🎨 UI | v1.0 | 2 |
| SpotifyCrack | Free listen-along, no auto-pause | ⛔ N/A | — | Spotify-side, out of scope |
| SpotifyShareCommands | /track, /album, /artist commands | 🌐 Network | v1.0 | done — `/phoecord track`, `album`, `artist` |
| StartupTimings | Startup timings in settings | ♻️ Replaced | — | PhoeCord status in its settings tab |
| StickerPaste | Insert stickers instead of sending | 🎨 UI | 1.x | 3.2.1 |
| StreamerModeOnStream | Streamer mode while streaming | 🎨 UI | 1.x | 3.2.5 |
| SuperReactionTweaks | Super reaction limits and default | 🎨 UI | 1.x | 3.2.1 |
| TextReplace | Replace text in your messages by rules | 🌐 Network | v1.0 | done |
| ThemeAttributes | Data attributes for CSS themes | ♻️ Replaced | — | theme engine (no CSS in Phoenix) |
| Translate | Translate messages | 🌐 + 🎨 | v1.0 | done: data — `/phoecord translate`, `autoTranslate` (Google) / 2.4.9: a "Translate" entry in the message menu; on Phoenix (in-process) the translation, or "Translated from …" for your own auto-translated message, is written under the message's row, not checked live; 2.4.9 UI: the translation in a quote with "Dismiss", "Translating…" while it waits, a "Translate" button at the hovered row's bottom-right (checked live); 2.4.10: its window ("Translate Settings" in the channel menu, a modal on Phoenix: auto-translate and the four languages), not checked live; 2.4.11: on Phoenix a chat bar button shows and flips `autoTranslate` (checked live) and the channel menu has "Auto-translate my messages" |
| TypingIndicator | Who is typing, per channel | 🌐 + 🎨 | v1.0 | done: data — `/phoecord typing` / 2 (dots and avatars) |
| TypingTweaks | Avatars and role colours in typing | 🎨 UI | v1.0 | 2 |
| Unindent | Trim indentation in code blocks | 🌐 Network | v1.0 | done: shared indentation removed from fenced code blocks of sent and edited messages, also of messages with files through the proxy (their `payload_json`, 2.4.2 a, up to 64 MiB); in-process not yet |
| UnlockedAvatarZoom | More zoom when cropping avatars | 🎨 UI | 1.x | 3.2.2 |
| UnsuppressEmbeds | Unsuppress embeds | 🌐 + 🎨 | v1.0 | done: data — `/phoecord unsuppress`; message menu entry `toggle_embeds` in Phoenix's message menu (2.3.5, checked live 2026-11-27) |
| UserMessagesPronouns | Pronouns in chat | 🎨 UI | v1.0 | partial: 2.4.13: `pronounsFormat` and `showSelf`; "• pronouns" as a line under the message (the header is not reachable); pronouns are learned from the profiles the client loads, none is fetched, so an author shows after their profile was opened; the live run: 2.5.1 |
| UserVoiceShow | Show who is in voice | 🌐 + 🎨 | v1.0 | done: data — `/phoecord voice` / 2 (badge, profile section) |
| USRBG | Community banners without Nitro | 🌐 Network | — | not written; the CDN picture hook it needs is in (task 2.3.8, not run on Phoenix), the client loads the picture from the Discord CDN by hash *(2)* |
| ValidReply | Fix 'message could not be loaded' in replies | 🌐 Network | v1.0 | done: missing `referenced_message` filled from the page or one lookup |
| ValidUser | Fix @unknown-user mentions | 🌐 Network | v1.0 | done: unknown mentioned users looked up (`GET /users/{id}`) and added to the message |
| VcNarrator | Announce voice joins and leaves | 🌐 + 🎨 | v1.0 | done: data — desktop notifications, no speech / 2 (TTS, test button) |
| VencordToolbox | Quick actions button | ♻️ Replaced | — | PhoeCord toolbox in the client: switches in Phoenix's title bar (2.3.23) |
| VesktopPatches | Vesktop patches | ⛔ N/A | — | Vesktop only |
| ViewIcons | Click avatars and banners to view them | 🎨 UI | v1.0 | partial: 2.4.9: data done (`view_icons`: links per user, server and group DM at `imgSize` and 4096, `format`); 2.4.9 UI: on the Phoenix profile, a button per picture that opens it at full size in the browser, not checked live; 2.4.11: entries in the user and server menus open the pictures at full size; 2.4.10: on Phoenix they open the image window (the picture, "Open in Browser"), not checked live; 2.4.16: the profile's picture buttons open the image window too (an in-process launch; the browser elsewhere), not checked live; a click on the client's own avatar in a profile or popout (80 px and more) opens it too (`hooks::avatar` on `Avatar`'s render closure, 0.1.0.2208), not checked live; not ported: a click on the banner and on group DM icons (not located) |
| ViewRaw | View raw message, channel or server JSON | 🌐 + 🎨 | v1.0 | done: data — `/phoecord viewraw`; "View Raw" in Phoenix's message, user and channel menus (2.3.5, 2.3.11; answer as a local message, checked live 2026-11-27) / 2 (other menus, modal, copy buttons) |
| VoiceChatDoubleClick | Join voice on double-click | 🎨 UI | 1.x | 3.2.5 |
| VoiceDownload | Download voice messages | 🎨 UI | v1.0 | done: "Download voice message" in Phoenix's message menu answers with the file's link as a local message (2.3.16) / 2 (a button on the player) |
| VoiceMessages | Send voice messages like on mobile | 🌐 + 🎨 | v1.0 | done: data — `/phoecord voicemessage` (an .ogg file) / 2 (recording) |
| VolumeBooster | Volume above 200% | 🌐 + 🎨 | v1.0 | done: 2.3.16: the volume clamps and sliders can be raised on Phoenix, and the account is never sent more than 200 % (`[plugins.volume_booster]`, off by default); not checked live |
| WebContextMenus | Context menus on web | ⛔ N/A | — | web only |
| WebKeybinds | Keybinds on web | ⛔ N/A | — | web only |
| WebPWA | Install as a PWA | ⛔ N/A | — | browser only |
| WebRichPresence (arRPC) | Rich Presence on web | ⛔ N/A | — | web only |
| WebScreenShare | Screen share options on web | ⛔ N/A | — | browser only |
| WebScreenShareFixes | Screen share bitrate on web | ⛔ N/A | — | web only |
| WhoReacted | Avatars of who reacted | 🌐 + 🎨 | v1.0 | done: data — `/phoecord reactions <channel> <message> [emoji]` / 2 (avatars) |
| XSOverlay | Notifications to XSOverlay in VR | ⛔ N/A | — | out of scope: needs a local UDP or WebSocket right (owner's ruling, 2026-11-26) |

## Vencord core modules

| Module | What it does | Layer | v1.0 | PhoeCord |
|:---|:---|:---|:---|:---|
| Settings | Vencord settings UI | ♻️ Replaced | — | PhoeCord's section in the settings sidebar (2.3.24: PhoeCord, Plugins, Themes, Backup & Restore; not run on Phoenix) and the `phoecord` CLI |
| FixDiscordCss | Fix Discord CSS lag | ⛔ N/A | — | no CSS in Phoenix |
| ConcatenatedComponentExtractor | Webpack internals | ⛔ N/A | — | Vencord internals |
| SupportHelper | Vencord support helpers | ♻️ Replaced | — | `phoecord selftest` and the bug template |

## Owner's userplugins

From Nanda's Vencord `userplugins` folder. They behave 1:1 like the owner's original scripts, with no caps or confirmations of PhoeCord's own (owner's ruling, 2026-11-25); their requests still go through the proxy's built-in rate limiter (5 requests per 5 s per plugin, 5/s overall, Discord's buckets respected). Discord can treat heavy automation of a user account as self-botting, so bulk actions (`VoiceChatUtilities`, `rmcord`, `SilentDelete`, `FollowUser`) carry a warning in their docs and command help; QuestMaster fakes quest progress, which is inauthentic engagement under Discord's Community Guidelines.

| Plugin | What it does | Layer | v1.0 | Where |
|:---|:---|:---|:---|:---|
| SilentDelete | Replace a message with other text, then delete it, so loggers keep the replacement | 🌐 Network | v1.0 | done: data — `/phoecord silentdelete <message> [channel] [history]` and `/phoecord silentpurge <count> [channel]`: the script's placeholder post, `deleteDelay`, delete; `silentDeleteOnEmptyEdit` has no network effect / 2 (popover button, menu item); message menu entries `silent_delete` and `silent_delete_history` declared (2.4.2 d) |
| FakeDeafen | Look deafened to others while still hearing | 🌐 Network | v1.0 | done: data — `/phoecord fakedeafen [on\|off]` rewrites outbound op 4 (`fakeMute`, `fakeDeafen`) and re-sends your voice state at once / 2 (button, keybind) |
| FakeDeafenDetector | Flag members who speak while marked muted or deafened | 🌐 + 🎨 | — | ⛔ removed (owner's ruling, 2026-11-30): its data part `/phoecord flagged` is deleted |
| localDevBadges | Show staff and developer badges on your own profile, locally only | 🌐 Network | v1.0 | done: data — settings `discordStaff`, `earlyVerifiedBotDeveloper`, `activeDeveloper` add the badges to your own profile answer and set the flags on your own user (READY, USER_UPDATE, `/users/@me`, profile); nothing leaves the machine |
| FollowUser | Follow a user from voice channel to voice channel | 🌐 Network | v1.0 | done: data — `/phoecord follow [user]`, `/phoecord unfollow` or `followUserId`; joins via op 4 at once / 2 (context menu, header icon) |
| VoiceChatUtilities | Move, mute or disconnect everyone in a voice channel (rate-limited) | 🌐 + 🎨 | v1.0 | done: data — `/phoecord vcu <disconnect\|mute\|unmute\|deafen\|undeafen\|move\|stop\|status> <channel> [target]` patches every member one at a time (`waitAfter`, `waitSeconds`), within the proxy's rate limit / 2 ("Voice Tools" context menu) |
| rmcord | Bulk-delete your own messages (rate-limited) | 🌐 + 🎨 | v1.0 | done: data — `/phoecord rmcord action:<start\|schedule\|cancel\|pause\|resume\|stop\|status\|log\|help>` runs the script's engine (search 10 s, delete 600 ms, adaptive on 429) within the proxy's rate limit / 2 (panel, pickers, import) |
| AntiRickroll | Warn before opening rickroll links | 🌐 + 🎨 | v1.0 | done: data — `/phoecord rickrolls` lists messages with known or custom rickroll links, local lists only / 2 (warning under the message, click dialog) |
| BetterActivities | Activity icons in the member list, all activities shown | 🎨 UI | 1.x | 3.2.4 |
| SoundboardToVoice | Play soundboard sounds through your microphone | 🎨 UI | 1.x | 3.2.5 (audio pipeline) |
| QuestMaster | Quest dashboard and auto-completion | 🌐 + 🎨 | v1.0 | done: data — `/phoecord quests <list\|start\|stop\|status\|claim\|retry\|consent>` runs the script's engine on timers: video progress, game and stream heartbeats with the game's presence sent on the wire, the ACHIEVEMENT bypass through `*.discordsays.com`; desktop heartbeat shapes not yet checked on a live account / 2 (dashboard, sound) |
| TrustMeBro | Age verification bypass | 🌐 Network | — | not scheduled |


## Other desktop plugins (2.4.23)

Desktop plugins outside Vencord's official list, agreed for 2.4.23 (ruling 2026-12-05). PhoeCord's own ports; off by default like everything else.

| Plugin | What it does | Layer | v1.0 | Where |
|:---|:---|:---|:---|:---|
| BlockKeywords | Hide messages with words or patterns you choose | 🌐 Network | — | done: live messages dropped, history filtered and topped up (`blockedWords`, `useRegex`, `caseSensitive`, `checkEmbeds`, `notifyInvalidRegex`) |
| FixEmbeds | Rewrite X, Instagram, TikTok and your own sites' links you send to embed mirrors | 🌐 Network | — | done: sends and edits; presets and custom hosts per site, `customRules` |
| SpoilerMode | Send your messages and files behind a spoiler | 🌐 + 🎨 | — | done: data — `/phoecord spoiler [on\|off]` or `enabled` wraps text in `\|\|…\|\|` and prefixes files with `SPOILER_` / 2 (chat bar button, 2.3.15) |
| QuickDelete | Delete your own message from its menu without confirming | 🎨 UI | — | done: "Quick Delete" in the message menu (2.3.5's menus) deletes your own seen messages; the entry shows on every message (no per-message visibility in the menu API); not run on Phoenix (2.5.1) |
| KeywordNotify | Notify you when someone says one of your keywords in servers you watch | 🌐 Network | — | done: notification per match, last 50 kept, `/phoecord keywords`; words or `/regex/flags`, `wholeWords`, `scope`, `servers`; catch-up through Discord's search not ported (automated search as your account) |
| GlobalBadges | Badges from other client mods on everyone's profile | 🌐 + 🎨 | — | done: data — downloads `badges.equicord.org/users` (third-party server, sees your IP; off by default) and puts the badges into profile answers (`badgeVault`) / 2 (badge pictures: the picture URL hook (2.3.8) does not cover badge icons yet, so they show without a picture) |
| SpotifyTweaks | Keep Spotify playing while you talk in voice and its activity while idle | 🎨 UI | — | done: two client patches (`keepPlayingInVoice`, `keepActivityWhenIdle`, both on), structural locators, found on 0.1.0.2208 and 0.1.0.2498 offline; a restart applies a change; not run on Phoenix (2.5.1) |
| SendAndForget | Stay in the current channel after forwarding a message to one channel or DM | 🎨 UI | — | done: client patch (the forward dialog's channel switch returns at once), structural locator, found on 0.1.0.2208 and 0.1.0.2498 offline; a restart applies a change; not run on Phoenix (2.5.1) |
| HideComposerButtons | Hide the Nitro Gift button in the chat bar | 🎨 UI | — | done: client patch (`gift`, on), structural locator, found on 0.1.0.2208 and 0.1.0.2498 offline; a restart applies a change; the reused plugin's voice message switch is phone-only and not ported; not run on Phoenix (2.5.1) |
| NoAccidentalCalls | Hide the DM header's call buttons; call from the "+" menu or a right-click instead | 🎨 UI | — | done: the DM header's call-buttons function replaced as a whole (not a one-instruction patch), structural locator, found on 0.1.0.2208 and 0.1.0.2498 offline; a restart applies a change; not run on Phoenix (2.5.1) |
| ScrollSpeedFix | Fix a scroll-wheel speed bug | ⛔ N/A | — | the reused plugin's own code refuses to run outside Linux (a Wayland/X11 wheel-step bug); Desktop Phoenix on Windows and macOS has no such bug to fix; Linux only |
| FavoriteAnything | Favorite a channel, server or user from its menu | 🌐 + 🎨 | — | done: data — "Toggle Favorite" in the channel, server and user menus, `/phoecord favorites`; not ported: a message's own menu, a star shown on the channel list itself (needs a render hook past this task) |
| CollapseChannels | Keep the channel column at a fixed, narrow width | 🎨 UI | — | done: the channel column's width function replaced as a whole (not a one-instruction patch), structural locator, found on 0.1.0.2208 and 0.1.0.2498 offline; a restart applies a change; no in-app toggle (the reused plugin's own button is not ported); not run on Phoenix (2.5.1) |

## How to read "Where"

- `done`: built and merged; `done: data` means the network part.
- `1.2.x`: a Phase 1 task in [`phase-1/ai/plan.md`](phase-1/ai/plan.md).
- `2.4.13`–`2.4.17`: the v1.0 plugins that had no task left (ruling 2026-12-04).
- `2`: Phase 2 UI work; whether it ships in v1.0 is in the **v1.0** column.
- `1.2.x / 2`: the network part in Phase 1, the on-screen part in Phase 2.
- `3.2.x`: a Phase 3 task in [`phase-3/ai/plan.md`](phase-3/ai/plan.md): the `1.x` plugins, after v1.0 (added 2026-12-04).

A new Vencord plugin appears? Add a row here in the same PR that adds it to a plan.
