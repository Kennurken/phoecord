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
        http::{RequestLayout, ResponseLayout},
        mana_theme::ManaTheme,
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
}

/// The names [`Tweaks::report`] prints, in its order.
pub const TWEAK_NAMES: &[&str] = &[
    "spotify_auto_pause",
    "spotify_idle_activity",
    "quick_reactions",
    "stay_after_forward",
    "composer_gift",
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
        }
    }

    /// Runs every tweak's locator on `ix`; `rva` turns an address into an RVA.
    fn locate(ix: &Index<'_>, rva: impl Fn(usize) -> usize + Copy) -> Tweaks {
        use crate::locate::{composer, forward, reactions, spotify};
        Tweaks {
            spotify_auto_pause: spotify::auto_pause(ix).map(|p| Patch::of(p, rva)),
            spotify_idle_activity: spotify::idle_activity(ix).map(|p| Patch::of(p, rva)),
            quick_reactions: reactions::quick_reaction_take(ix).map(rva),
            stay_after_forward: forward::stay_after_forward(ix).map(|p| Patch::of(p, rva)),
            composer_gift: composer::composer_gift(ix).map(|p| Patch::of(p, rva)),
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
        ]
    }
}

impl Targets {
    /// Runs every target's locator on `ix`, an x86-64 Windows image whose function table carries
    /// its image base.
    pub fn locate(ix: &Index<'_>) -> Targets {
        let not_x86 = || "not an x86-64 Windows image".to_owned();
        let base = match (ix.isa, ix.image.pdata) {
            (Isa::X86_64 { win64: true }, Some(pdata)) => pdata.image_base,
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
        }
    }

    /// `call_buttons` and `channel_sidebar`'s column, apart from [`Targets::report`] like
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
                "channel_sidebar_column",
                self.collapse_channels
                    .as_ref()
                    .map(|&v| format!("{v:#010x}"))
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
