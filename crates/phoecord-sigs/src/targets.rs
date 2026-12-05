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
        http::{RequestLayout, ResponseLayout},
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
        }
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
        ]
    }
}
