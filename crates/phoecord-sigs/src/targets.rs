//! The in-process transport's hook targets on one Desktop Phoenix image, found structurally:
//! the HTTP transport (`send`, the response future's vtable, the request and response layouts),
//! the host allocator shims, the gateway's inflater, per-frame handler, encoder and `send_text`,
//! and the two functions a next-frame callback is asked for with.
//!
//! Every address is an RVA (relative to the image base), so a result found in one process, or in
//! the exe on disk, is reused in another at a different base. Each target is located on its own:
//! a miss turns off only what needs it. [`Targets`] serializes, for the loader's per-build cache,
//! which trusts an entry only when [`crate::SOURCE`] (the locators' source hash) matches.

use crate::{
    Found,
    index::{Index, Isa},
    locate::{
        CodePatch,
        calls::CallButtons,
        chat::PaneCommands,
        http::{RequestLayout, ResponseLayout},
        mana_theme::ManaTheme,
        mosaic::Mosaic,
        settings_page::SettingsPageFns,
        transport,
    },
};

/// `send` and what it reads and returns.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Http {
    /// Entry of `ReqwestTransport::send`.
    pub send: usize,
    /// The response future's vtable; `poll` is its slot `+0x18`.
    pub poll_vtable: usize,
    /// The `poll` function that slot holds.
    pub poll: usize,
    /// Where `send`'s request keeps its body, URL and method.
    pub request: RequestLayout,
    /// How `poll` hands back an answer, or why it was not decoded.
    pub response: Found<ResponseLayout>,
}

/// The host's `__rust_alloc` and `__rust_dealloc`, both or neither.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Allocator {
    pub alloc: usize,
    pub dealloc: usize,
}

/// The client's overlay render, `Workspace::render_overlays`: a function the UI thread runs while
/// it draws the main window, with the window and its `&mut Context` as its last two arguments.
/// The theme hook applies a theme there, where the client's `&mut App` is at hand.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct OverlayRender {
    pub render: usize,
    /// How many arguments it takes counting the return slot first: five, four from build 2383.
    pub args: usize,
}

/// The names [`Targets::report`] prints, the signature names of `signatures/*.toml` where one
/// exists, in its order.
pub const NAMES: &[&str] = &[
    "http_send",
    "http_poll",
    "http request layout",
    "http response layout",
    "rust_alloc",
    "rust_dealloc",
    "gateway_inflate",
    "gateway_frame",
    "gateway_send",
    "gateway_send_text",
    "frame_schedule",
    "app_notify",
    "bytes_static_vtable",
    "client_state",
    "mana_theme",
    "overlay_render",
];

/// Every target, each located on its own.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Targets {
    pub http: Found<Http>,
    pub allocator: Found<Allocator>,
    pub gateway_frames: Found<transport::GatewayFrames>,
    pub gateway_send: Found<usize>,
    pub gateway_send_text: Found<usize>,
    /// `schedule`, `closure_vtable` and `notify` are RVAs; `callbacks` is a field offset.
    pub frames: Found<transport::FrameRequests>,
    /// `bytes`'s static `Bytes` vtable, for replacing a request body.
    pub bytes_static: Found<usize>,
    /// The `ClientState` serializer `IDENTIFY` carries (the `full_ready` hook).
    pub client_state: Found<usize>,
    /// The client's theme global: every function is an RVA, `size`, `colors_size` and `layout`
    /// are sizes and offsets read from its code.
    pub mana_theme: Found<ManaTheme>,
    /// Where the theme hook applies a theme on the UI thread.
    pub overlay_render: Found<OverlayRender>,
    /// The client behaviour switches of the 2.4.23 plugins, each on its own.
    pub tweaks: Tweaks,
    /// The DM header's call buttons function ([`CallButtons`]), `func`'s RVA; NoAccidentalCalls
    /// (2.4.23) replaces the whole function. Kept apart from [`Targets::report`] like `tweaks`:
    /// a plugin's miss is not a failed build check.
    pub calls: Found<CallButtons>,
    /// `ChannelSidebar::column`'s RVA (`locate::channel::channel_sidebar`); CollapseChannels
    /// (2.4.23) replaces the whole function. Kept apart from [`Targets::report`] like `tweaks`.
    pub collapse_channels: Found<usize>,
    /// The in-app sound player's RVA (`locate::sounds::play`); NotificationVolume (2.4.27) scales
    /// the volume it is given. Kept apart from [`Targets::report`] like `tweaks`.
    pub sound_play: Found<usize>,
    /// The picker's GIF send (`locate::gif_send`), which GifPaste takes. Kept apart from
    /// [`Targets::report`] like `tweaks`.
    pub gif_send: Found<usize>,
    /// GPUI's `TextSystem::resolve_font` RVA (`locate::resolve_font`); FontChanger (2.4.27)
    /// rewrites the family it is given. Kept apart from [`Targets::report`] like `tweaks`.
    pub resolve_font: Found<usize>,
    /// The chat pane's reply and edit commands (`locate::chat::pane_commands`), as RVAs;
    /// MessageClickActions (2.4.18) runs them on a double click. Kept apart from
    /// [`Targets::report`] like `tweaks`.
    pub pane_commands: Found<PaneCommands>,
    /// The builder of the menu on a person (`locate::menu::user_menu_builder`), an RVA: it takes the
    /// person's id in its first argument after the return slot and the server's in the third; the
    /// user context menu hook reads them there. Kept apart from [`Targets::report`] like `tweaks`.
    pub user_menu: Found<usize>,
    /// The server list's entry function and render (`locate::rail`); the plugin buttons under
    /// Home (2.4.24). Kept apart from [`Targets::report`] like `tweaks`.
    pub rail: Found<Rail>,
    /// The server that is open, as the server list keeps it (`locate::rail::open_server`): the
    /// entry function, which reads it, as an RVA, and where `Rail` keeps it. The member list's
    /// marks (ForceOwnerCrown, ShowHiddenThings) read the server from it. Kept apart from
    /// [`Targets::report`] like `tweaks`.
    #[serde(default = "open_server_not_run")]
    pub open_server: Found<OpenServer>,
    /// The message's media mosaic (`locate::mosaic::mosaic`), `func` and `child` as RVAs;
    /// NoMosaic (2.4.15) detours `func`. Kept apart from [`Targets::report`] like `tweaks`.
    pub mosaic: Found<Mosaic>,
    /// The image element's `into_any_element` (`locate::image::image_into_any`, #438) as an RVA,
    /// and the element's size: the loader's `element_image_into_any` in place of a per-build
    /// signature, taken only when the size is the one the loader builds.
    pub image_into_any: Found<(usize, usize)>,
    /// Each view render of [`crate::locate::views::VIEW_TYPES`] by its loader name, as an RVA
    /// (2.4.30): the loader's `*_render` targets in place of per-build signatures.
    #[serde(default)]
    pub view_renders: Vec<(String, Found<usize>)>,
    /// The names of the signature table that a structural locator also finds
    /// ([`crate::table`]), for builds without a table of their own.
    #[serde(default)]
    pub table: Vec<(String, Found<usize>)>,
    /// The struct layouts the hooks read ([`crate::table::Layouts`]).
    pub layouts: crate::table::Layouts,
    /// What PhoeCord's settings page hooks and calls, as RVAs
    /// ([`crate::locate::settings_page`]), where the loader's own AOBs miss (Discord 2.0.x).
    #[serde(default = "settings_page_not_run")]
    pub settings_page: Found<SettingsPageFns>,
}

fn settings_page_not_run() -> Found<SettingsPageFns> {
    Err("not located by this locator code".to_owned())
}

fn stream_gates_not_run() -> Found<Vec<Patch>> {
    Err("not run on this cached result".into())
}

fn open_server_not_run() -> Found<OpenServer> {
    Err("not located by this locator code".to_owned())
}

/// Where the server list keeps the server that is open ([`crate::locate::rail::open_server`]):
/// an `Option<GuildId>` in `Rail`, its tag (1 when a server is open) a whole word at `field` and
/// the server's id at `field + 8`, read by the entry function `item` (an RVA), whose second
/// argument is the `Rail`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct OpenServer {
    pub item: usize,
    pub field: isize,
}

/// The server list's entry function and render, with where its list state sits (RVAs and field
/// offsets, [`crate::locate::rail`]): the buttons under Home (2.4.24) draw in the entry function
/// and make the list measure its entries anew from the render.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Rail {
    /// `fn(out, &Rail, index, u32, bool, window, cx) -> out`, which draws entry `index`.
    pub item: usize,
    /// `fn(out, &Rail, window, cx) -> out`, the list's render.
    pub render: usize,
    /// Where `Rail` keeps its `ListState` (a pointer to the box of an `Rc<RefCell<_>>`).
    pub field: isize,
    /// Where that box keeps the `RefCell`'s borrow count.
    pub borrow: isize,
    /// `ListState::remeasure(&self)`.
    pub remeasure: usize,
}

/// A one-instruction rewrite of the client's code ([`CodePatch`] with its site as an RVA): `len`
/// bytes at `site`, `shipped` as the build has them and `patched` as the plugin wants them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Patch {
    pub site: usize,
    pub len: usize,
    pub shipped: [u8; 4],
    pub patched: [u8; 4],
}

impl Patch {
    fn of(found: CodePatch, rva: impl Fn(usize) -> usize) -> Patch {
        Patch {
            site: rva(found.site),
            len: found.len,
            shipped: found.shipped,
            patched: found.patched,
        }
    }

    /// The bytes the build has at `site`.
    pub fn shipped(&self) -> &[u8] {
        &self.shipped[..self.len.min(4)]
    }

    /// The bytes that replace them.
    pub fn patched(&self) -> &[u8] {
        &self.patched[..self.len.min(4)]
    }
}

/// What the 2.4.23 plugins that change the client's behaviour patch or replace, each located on
/// its own: a miss turns off only the plugin (or the switch) that needs it. RVAs.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Tweaks {
    /// SpotifyTweaks `keepPlayingInVoice`: the entry of the function that pauses Spotify after
    /// 30 s of talking in voice, made to return at once.
    pub spotify_auto_pause: Found<Patch>,
    /// SpotifyTweaks `keepActivityWhenIdle`: the presence builder's idle test, made to keep the
    /// Spotify activity.
    pub spotify_idle_activity: Found<Patch>,
    /// MoreQuickReactions: the four code bytes holding the message hover bar's quick reaction
    /// count (the `3` of its `take(3)`), an `imm32`.
    pub quick_reactions: Found<usize>,
    /// SendAndForget: the entry of the function the forward dialog calls to open the one
    /// destination's channel, made to return at once.
    pub stay_after_forward: Found<Patch>,
    /// HideComposerButtons `gift`: the branch that leaves the chat bar's Nitro gift button out,
    /// made unconditional.
    pub composer_gift: Found<Patch>,
    /// AlwaysExpandRoles: the two patches that draw every role of a profile popout and leave
    /// out the "View All Roles" button (`locate::profile_roles`), in the order to write them.
    pub expand_roles: Found<[Patch; 2]>,
    /// DisableCallIdle `dmCall`: the entry of the solo DM call timer's `poll`, made to end its
    /// future at once.
    pub call_idle_dm: Found<Patch>,
    /// DisableCallIdle `guildAfk`: the entries of the server AFK move and disconnect timers'
    /// `poll`s, made to end their futures at once, in that order.
    pub call_idle_afk: Found<[Patch; 2]>,
    /// NoPendingCount `hideFriendRequestsCount`: the entry of the friend requests count, made to
    /// answer 0.
    pub no_friend_count: Found<Patch>,
    /// NoAnimations `messageFade`: the two calls to Mana's instant-motion check in the message
    /// arrival and deleted row renders, made to answer true, in that order.
    pub no_message_fade: Found<[Patch; 2]>,
    /// NoOnboardingDelay: the two 3-second waits of a server's onboarding page, made zero
    /// (`locate::onboarding`), in address order.
    pub onboarding_delay: Found<[Patch; 2]>,
    /// DontRoundMyTimestamps: relative timestamps rounded down (`locate::relative_time`), the
    /// six rounds of `relativeTime` and the next-change one made `floor`, then its `0.5` read at
    /// a `1.0`, in that order.
    pub round_down: Found<[Patch; 8]>,
    /// StreamerModeOnStream: the client's own `set_streamer_mode(enabled, automatic, cx)`
    /// (`locate::streamer_mode`), which `Host::set_streamer_mode` calls. Not a patch.
    pub streamer_mode: Found<usize>,
    /// FakeNitro `enableStreamQualityBypass`: one 4-byte patch per gated row of Phoenix's static
    /// `ApplicationStreamSettingRequirements` tables (`locate::stream::requirement_gates`), each
    /// opening the row's premium gates, in address order.
    #[serde(default = "stream_gates_not_run")]
    pub stream_gates: Found<Vec<Patch>>,
    /// The `Svg` element builders, as RVAs: what draws PhoeCord's icon buttons with the client's
    /// bundled icons (`locate::svg`). Not a patch; here so a miss is no failed build check.
    pub svg: Found<crate::locate::svg::SvgBuilders>,
}

/// The names [`Tweaks::report`] prints, in its order.
pub const TWEAK_NAMES: &[&str] = &[
    "spotify_auto_pause",
    "spotify_idle_activity",
    "quick_reactions",
    "stay_after_forward",
    "composer_gift",
    "expand_roles",
    "call_idle_dm",
    "call_idle_afk",
    "no_friend_count",
    "no_message_fade",
    "onboarding_delay",
    "round_down",
    "streamer_mode",
    "stream_gates",
    "svg",
];

impl Tweaks {
    /// Every tweak missed for the same reason.
    pub fn missed(why: &str) -> Tweaks {
        Tweaks {
            spotify_auto_pause: Err(why.to_owned()),
            spotify_idle_activity: Err(why.to_owned()),
            quick_reactions: Err(why.to_owned()),
            stay_after_forward: Err(why.to_owned()),
            composer_gift: Err(why.to_owned()),
            expand_roles: Err(why.to_owned()),
            call_idle_dm: Err(why.to_owned()),
            call_idle_afk: Err(why.to_owned()),
            no_friend_count: Err(why.to_owned()),
            no_message_fade: Err(why.to_owned()),
            onboarding_delay: Err(why.to_owned()),
            round_down: Err(why.to_owned()),
            streamer_mode: Err(why.to_owned()),
            stream_gates: Err(why.to_owned()),
            svg: Err(why.to_owned()),
        }
    }

    /// Runs every tweak's locator on `ix`; `rva` turns an address into an RVA.
    fn locate(ix: &Index<'_>, rva: impl Fn(usize) -> usize + Copy) -> Tweaks {
        use crate::locate::{
            call_idle, composer, counts, forward, message_fade, onboarding, profile_roles,
            reactions, relative_time, spotify, streamer_mode,
        };
        Tweaks {
            spotify_auto_pause: spotify::auto_pause(ix).map(|p| Patch::of(p, rva)),
            spotify_idle_activity: spotify::idle_activity(ix).map(|p| Patch::of(p, rva)),
            quick_reactions: reactions::quick_reaction_take(ix).map(rva),
            stay_after_forward: forward::stay_after_forward(ix).map(|p| Patch::of(p, rva)),
            composer_gift: composer::composer_gift(ix).map(|p| Patch::of(p, rva)),
            expand_roles: profile_roles::expand_roles(ix).map(|p| p.map(|p| Patch::of(p, rva))),
            call_idle_dm: call_idle::dm_idle_patch(ix).map(|p| Patch::of(p, rva)),
            call_idle_afk: call_idle::guild_afk_patches(ix).map(|p| p.map(|p| Patch::of(p, rva))),
            no_friend_count: counts::friend_requests_patch(ix).map(|p| Patch::of(p, rva)),
            no_message_fade: message_fade::fade_patches(ix).map(|p| p.map(|p| Patch::of(p, rva))),
            onboarding_delay: onboarding::delay_patches(ix).map(|p| p.map(|p| Patch::of(p, rva))),
            round_down: relative_time::floor_patches(ix).map(|p| p.map(|p| Patch::of(p, rva))),
            streamer_mode: streamer_mode::set_streamer_mode(ix).map(rva),
            stream_gates: crate::locate::stream::requirement_gates(ix)
                .map(|all| all.into_iter().map(|p| Patch::of(p, rva)).collect()),
            svg: crate::locate::svg::svg_builders(ix).map(|s| crate::locate::svg::SvgBuilders {
                new: rva(s.new),
                path: rva(s.path),
                into_any: rva(s.into_any),
                ..s
            }),
        }
    }

    /// One line per tweak, `(name, Ok(RVA) or Err(why))`, in [`TWEAK_NAMES`]' order. Kept apart
    /// from [`Targets::report`]: a plugin's miss is not a failed build check.
    pub fn report(&self) -> Vec<(&'static str, Result<String, String>)> {
        let patch = |p: &Found<Patch>| {
            p.as_ref()
                .map(|p| {
                    format!(
                        "{:#010x} {:02x?} -> {:02x?}",
                        p.site,
                        p.shipped(),
                        p.patched()
                    )
                })
                .map_err(Clone::clone)
        };
        let pair = |p: &Found<[Patch; 2]>| {
            p.as_ref()
                .map(|[a, b]| {
                    let one = |p: &Patch| {
                        format!(
                            "{:#010x} {:02x?} -> {:02x?}",
                            p.site,
                            p.shipped(),
                            p.patched()
                        )
                    };
                    format!("{}; {}", one(a), one(b))
                })
                .map_err(Clone::clone)
        };
        vec![
            ("spotify_auto_pause", patch(&self.spotify_auto_pause)),
            ("spotify_idle_activity", patch(&self.spotify_idle_activity)),
            (
                "quick_reactions",
                self.quick_reactions
                    .as_ref()
                    .map(|v| format!("{v:#010x}"))
                    .map_err(Clone::clone),
            ),
            ("stay_after_forward", patch(&self.stay_after_forward)),
            ("composer_gift", patch(&self.composer_gift)),
            ("expand_roles", pair(&self.expand_roles)),
            ("call_idle_dm", patch(&self.call_idle_dm)),
            ("call_idle_afk", pair(&self.call_idle_afk)),
            ("no_friend_count", patch(&self.no_friend_count)),
            ("no_message_fade", pair(&self.no_message_fade)),
            ("onboarding_delay", pair(&self.onboarding_delay)),
            (
                "round_down",
                self.round_down
                    .as_ref()
                    .map(|all| {
                        all.iter()
                            .map(|p| {
                                format!(
                                    "{:#010x} {:02x?} -> {:02x?}",
                                    p.site,
                                    p.shipped(),
                                    p.patched()
                                )
                            })
                            .collect::<Vec<_>>()
                            .join("; ")
                    })
                    .map_err(Clone::clone),
            ),
            (
                "streamer_mode",
                self.streamer_mode
                    .as_ref()
                    .map(|v| format!("{v:#010x}"))
                    .map_err(Clone::clone),
            ),
            (
                "stream_gates",
                self.stream_gates
                    .as_ref()
                    .map(|all| {
                        all.iter()
                            .map(|p| format!("{:#010x}", p.site))
                            .collect::<Vec<_>>()
                            .join(", ")
                    })
                    .map_err(Clone::clone),
            ),
            (
                "svg",
                self.svg
                    .as_ref()
                    .map(|s| format!("{s:x?}"))
                    .map_err(Clone::clone),
            ),
        ]
    }
}

impl Targets {
    /// Whether everything a full start rests on was found: the transport (`send`, the allocator,
    /// the gateway's frames and `send_text`, the frame requests, `ClientState`) and the struct
    /// layouts the settings surface reads. A build where this holds starts with every hook
    /// (`[phoenix] gate_only = "auto"`), each of which still turns off alone when its own target
    /// misses.
    #[must_use]
    pub fn core_found(&self) -> bool {
        self.http.is_ok()
            && self.allocator.is_ok()
            && self.gateway_frames.is_ok()
            && self.gateway_send_text.is_ok()
            && self.frames.is_ok()
            && self.client_state.is_ok()
            && self.layouts.switch_row.is_ok()
            && self.layouts.settings_page_byte.is_ok()
    }

    /// Runs every target's locator on `ix`: an x86-64 Windows image whose function table carries
    /// its image base, or an x86-64 Linux ELF (System V), a PIE linked at 0, whose RVAs are its
    /// link addresses (task 3.4.2).
    pub fn locate(ix: &Index<'_>) -> Targets {
        let not_x86 = || "not an x86-64 Windows or Linux image".to_owned();
        let base = match (ix.isa, ix.image.pdata) {
            (Isa::X86_64 { win64: true }, Some(pdata)) => pdata.image_base,
            (Isa::X86_64 { win64: false }, None)
                if ix.image.format == crate::image::Format::Elf =>
            {
                0
            }
            _ => {
                return Targets {
                    http: Err(not_x86()),
                    allocator: Err(not_x86()),
                    gateway_frames: Err(not_x86()),
                    gateway_send: Err(not_x86()),
                    gateway_send_text: Err(not_x86()),
                    frames: Err(not_x86()),
                    bytes_static: Err(not_x86()),
                    client_state: Err(not_x86()),
                    mana_theme: Err(not_x86()),
                    overlay_render: Err(not_x86()),
                    tweaks: Tweaks::missed(&not_x86()),
                    calls: Err(not_x86()),
                    collapse_channels: Err(not_x86()),
                    sound_play: Err(not_x86()),
                    gif_send: Err(not_x86()),
                    resolve_font: Err(not_x86()),
                    pane_commands: Err(not_x86()),
                    user_menu: Err(not_x86()),
                    rail: Err(not_x86()),
                    open_server: Err(not_x86()),
                    mosaic: Err(not_x86()),
                    image_into_any: Err(not_x86()),
                    view_renders: Vec::new(),
                    table: Vec::new(),
                    layouts: crate::table::Layouts::missed(&not_x86()),
                    settings_page: Err(not_x86()),
                };
            }
        };
        let rva = |addr: usize| addr.wrapping_sub(base);
        let http = crate::locate::http::http_transport(ix);
        let allocator = match &http {
            Ok(found) => match (found.host_alloc, found.host_dealloc) {
                (Some(alloc), Some(dealloc)) => Ok(Allocator { alloc, dealloc }),
                _ => Err("the host allocator was not found from send".to_owned()),
            },
            Err(_) => Err("needs the http transport".to_owned()),
        };
        let frames = allocator
            .as_ref()
            .map_err(|_| "needs the host allocator".to_owned())
            .and_then(|a| transport::frame_requests(ix, a.alloc))
            .map(|f| transport::FrameRequests {
                schedule: rva(f.schedule),
                callbacks: f.callbacks,
                closure_vtable: rva(f.closure_vtable),
                notify: rva(f.notify),
            });
        Targets {
            http: http.map(|h| Http {
                send: rva(h.send_fn),
                poll_vtable: rva(h.poll_vtable),
                poll: rva(h.poll_fn),
                request: h.request,
                response: h.response,
            }),
            allocator: allocator.map(|a| Allocator {
                alloc: rva(a.alloc),
                dealloc: rva(a.dealloc),
            }),
            gateway_frames: transport::gateway_frames(ix).map(|g| transport::GatewayFrames {
                inflate: rva(g.inflate),
                frame: rva(g.frame),
            }),
            gateway_send: transport::gateway_send(ix).map(rva),
            gateway_send_text: transport::gateway_send_text(ix).map(rva),
            frames,
            bytes_static: transport::bytes_static(ix).map(rva),
            client_state: transport::client_state(ix).map(rva),
            mana_theme: crate::locate::mana_theme::mana_theme(ix).map(|t| ManaTheme {
                set_global: rva(t.set_global),
                global: rva(t.global),
                sync_pool: rva(t.sync_pool),
                sync_theme: rva(t.sync_theme),
                drop_in_place: rva(t.drop_in_place),
                get_mut: rva(t.get_mut),
                ..t
            }),
            overlay_render: overlay_render(ix).map(|o| OverlayRender {
                render: rva(o.render),
                ..o
            }),
            tweaks: Tweaks::locate(ix, rva),
            calls: crate::locate::calls::call_buttons(ix).map(|c| CallButtons {
                func: rva(c.func),
                video: c.video,
            }),
            collapse_channels: crate::locate::channel::channel_sidebar(ix).map(|cs| rva(cs.column)),
            sound_play: crate::locate::sounds::play(ix).map(rva),
            gif_send: crate::locate::gif_send::send(ix).map(rva),
            resolve_font: crate::locate::resolve_font(ix).map(|f| rva(f.start)),
            pane_commands: crate::locate::chat::pane_commands(ix).map(|p| PaneCommands {
                reply: rva(p.reply),
                edit: rva(p.edit),
                ..p
            }),
            user_menu: crate::locate::menu::user_menu_builder(ix).map(rva),
            rail: crate::locate::rail::item(ix).and_then(|item| {
                let list = crate::locate::rail::list(ix)?;
                Ok(Rail {
                    item: rva(item),
                    render: rva(list.render),
                    field: list.field,
                    borrow: list.borrow,
                    remeasure: rva(list.remeasure),
                })
            }),
            open_server: crate::locate::rail::open_server(ix).map(|o| OpenServer {
                item: rva(o.item),
                field: o.field,
            }),
            mosaic: crate::locate::mosaic::mosaic(ix).map(|m| Mosaic {
                func: rva(m.func),
                child: rva(m.child),
                ..m
            }),
            image_into_any: crate::locate::image::image_into_any(ix)
                .map(|(f, size)| (rva(f), size)),
            view_renders: view_renders(ix, rva),
            table: crate::table::locate(ix, &rva),
            settings_page: crate::locate::settings_page::settings_page(ix).map(|s| {
                SettingsPageFns {
                    render: rva(s.render),
                    switch_row: rva(s.switch_row),
                    switch_label: rva(s.switch_label),
                    switch_into_any: rva(s.switch_into_any),
                }
            }),
            layouts: crate::table::Layouts::locate(ix, &rva),
        }
    }

    /// `call_buttons`, `channel_sidebar`'s column, `pane_commands` and `mosaic`, apart from [`Targets::report`] like
    /// [`Tweaks::report`]: a plugin's miss is not a failed build check.
    pub fn calls_report(&self) -> Vec<(&'static str, Result<String, String>)> {
        vec![
            (
                "call_buttons",
                self.calls
                    .as_ref()
                    .map(|c| format!("{:#010x} (video +{:#x})", c.func, c.video))
                    .map_err(Clone::clone),
            ),
            (
                "resolve_font",
                self.resolve_font
                    .as_ref()
                    .map(|&v| format!("{v:#010x}"))
                    .map_err(Clone::clone),
            ),
            (
                "sound_play",
                self.sound_play
                    .as_ref()
                    .map(|&v| format!("{v:#010x}"))
                    .map_err(Clone::clone),
            ),
            (
                "gif_send",
                self.gif_send
                    .as_ref()
                    .map(|&v| format!("{v:#010x}"))
                    .map_err(Clone::clone),
            ),
            (
                "channel_sidebar_column",
                self.collapse_channels
                    .as_ref()
                    .map(|&v| format!("{v:#010x}"))
                    .map_err(Clone::clone),
            ),
            (
                "server_list",
                self.rail
                    .as_ref()
                    .map(|r| {
                        format!(
                            "entries {:#010x}, render {:#010x}, remeasure {:#010x} (list +{:#x}, borrow +{:#x})",
                            r.item, r.render, r.remeasure, r.field, r.borrow
                        )
                    })
                    .map_err(Clone::clone),
            ),
            (
                "open_server",
                self.open_server
                    .as_ref()
                    .map(|o| format!("entries {:#010x}, open server at +{:#x}", o.item, o.field))
                    .map_err(Clone::clone),
            ),
            (
                "pane_commands",
                self.pane_commands
                    .as_ref()
                    .map(|p| format!("reply {:#010x}, edit {:#010x}", p.reply, p.edit))
                    .map_err(Clone::clone),
            ),
            (
                "mosaic",
                self.mosaic
                    .as_ref()
                    .map(|m| {
                        format!(
                            "{:#010x}, child {:#010x}, items +{:#x}/+{:#x}, stride {:#x}",
                            m.func, m.child, m.items_ptr, m.items_len, m.stride
                        )
                    })
                    .map_err(Clone::clone),
            ),
        ]
    }

    /// One line per target, `(name, Ok(RVAs) or Err(why))`, in a fixed order: what `phoecord sigs`
    /// and `phoecord check` print.
    pub fn report(&self) -> Vec<(&'static str, Result<String, String>)> {
        let hex = |v: usize| format!("{v:#010x}");
        let http = self.http.as_ref().map_err(Clone::clone);
        vec![
            ("http_send", http.clone().map(|h| hex(h.send))),
            (
                "http_poll",
                http.clone()
                    .map(|h| format!("vtable {} (poll {})", hex(h.poll_vtable), hex(h.poll))),
            ),
            (
                "http request layout",
                http.clone().map(|h| {
                    format!(
                        "body {:#x} url {:#x} method {:#x} size {:#x}",
                        h.request.body, h.request.url, h.request.method, h.request.size
                    )
                }),
            ),
            (
                "http response layout",
                http.and_then(|h| h.response.clone().map(|r| format!("{r:x?}"))),
            ),
            (
                "rust_alloc",
                self.allocator
                    .as_ref()
                    .map(|a| hex(a.alloc))
                    .map_err(Clone::clone),
            ),
            (
                "rust_dealloc",
                self.allocator
                    .as_ref()
                    .map(|a| hex(a.dealloc))
                    .map_err(Clone::clone),
            ),
            (
                "gateway_inflate",
                self.gateway_frames
                    .as_ref()
                    .map(|g| hex(g.inflate))
                    .map_err(Clone::clone),
            ),
            (
                "gateway_frame",
                self.gateway_frames
                    .as_ref()
                    .map(|g| hex(g.frame))
                    .map_err(Clone::clone),
            ),
            (
                "gateway_send",
                self.gateway_send
                    .as_ref()
                    .map(|v| hex(*v))
                    .map_err(Clone::clone),
            ),
            (
                "gateway_send_text",
                self.gateway_send_text
                    .as_ref()
                    .map(|v| hex(*v))
                    .map_err(Clone::clone),
            ),
            (
                "frame_schedule",
                self.frames
                    .as_ref()
                    .map(|f| format!("{} (callbacks +{:#x})", hex(f.schedule), f.callbacks))
                    .map_err(Clone::clone),
            ),
            (
                "app_notify",
                self.frames
                    .as_ref()
                    .map(|f| hex(f.notify))
                    .map_err(Clone::clone),
            ),
            (
                "bytes_static_vtable",
                self.bytes_static
                    .as_ref()
                    .map(|v| hex(*v))
                    .map_err(Clone::clone),
            ),
            (
                "client_state",
                self.client_state
                    .as_ref()
                    .map(|v| hex(*v))
                    .map_err(Clone::clone),
            ),
            (
                "overlay_render",
                self.overlay_render
                    .as_ref()
                    .map(|o| format!("{} ({} args)", hex(o.render), o.args))
                    .map_err(Clone::clone),
            ),
            (
                "mana_theme",
                self.mana_theme
                    .as_ref()
                    .map(|t| {
                        format!(
                            "set_global {} global {} sync {} pool {} drop {} get_mut {} \
                             size {:#x} colors {:#x} {:x?}",
                            hex(t.set_global),
                            hex(t.global),
                            hex(t.sync_theme),
                            hex(t.sync_pool),
                            hex(t.drop_in_place),
                            hex(t.get_mut),
                            t.size,
                            t.colors_size,
                            t.layout
                        )
                    })
                    .map_err(Clone::clone),
            ),
        ]
    }
}

/// `Workspace::render_overlays`, found through the GPUI builders and layouts the native modal's
/// locator needs; addresses, not RVAs.
fn overlay_render(ix: &Index<'_>) -> Found<OverlayRender> {
    let gpui = crate::locate::gpui::gpui(ix).map_err(|e| format!("needs the builders ({e})"))?;
    let layouts = crate::locate::gpui_layout::gpui_layouts(ix, &gpui)
        .map_err(|e| format!("needs the layouts ({e})"))?;
    let modal = crate::locate::modal::modal(ix, gpui.div_into_any, &layouts.div)?;
    Ok(OverlayRender {
        render: modal.overlay_render,
        args: modal.overlay_args,
    })
}
/// [`Targets::view_renders`]: every view of `VIEW_TYPES` found from its type name, given
/// `Div::into_any_element` from the GPUI builders; nothing when the builders miss.
fn view_renders(ix: &Index<'_>, rva: impl Fn(usize) -> usize) -> Vec<(String, Found<usize>)> {
    let Ok(gpui) = crate::locate::gpui::gpui(ix) else {
        return Vec::new();
    };
    crate::locate::views::VIEW_TYPES
        .iter()
        .map(|&(name, type_name)| {
            let found =
                crate::locate::views::view_render(ix, type_name.as_bytes(), gpui.div_into_any)
                    .map(&rva);
            (name.to_owned(), found)
        })
        .collect()
}
