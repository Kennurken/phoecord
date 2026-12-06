//! The picture URL hook (task 2.3.8): another picture for a user's banner and for an avatar
//! decoration.
//!
//! Phoenix builds a picture's URL with one function per kind of asset. Two are detoured. Each
//! detour calls the original with the same arguments and then, if
//! [`PictureOverrides`] has a URL for that user or asset, puts it in place of the returned
//! `String`, allocated by the client's own allocator. Without one, or when anything fails, the
//! client keeps what the original built.
//!
//! Windows x64, read statically on 0.1.0.2208 (private recon notes, 2.3.8) and **not run on
//! Phoenix** (2.5.1); `out` is the `String` record, which the function returns:
//!
//! | Builder | Arguments |
//! |:---|:---|
//! | user banner | `out, media_config, user_id, hash_ptr, hash_len, options` |
//! | avatar decoration | `out, media_config, asset_ptr, asset_len, options` |
//!
//! Open: whether the client asks for the banner of a user who has none (2.5.1).
//!
//! No built-in plugin fills the overrides yet (USRBG and Decor are out of v1.0), so the hook is
//! installed only when `config.toml` names some. It is read once, when the loader starts:
//!
//! ```toml
//! [plugins.picture_hook]
//! enabled = true
//! banners = { "123456789012345678" = "https://example.org/banner.png" }
//! decorations = { "an_asset" = "https://example.org/decoration.png" }
//! ```

use super::abi::Memory;
use crate::found::{LocatorError, PictureUrl, Scan};
use phoecord_plugins::picture_overrides::PictureOverrides;
use phoecord_transport::config::Config;

/// The hook's table in `config.toml`.
pub const ID: &str = "picture_hook";

/// The longest decoration asset read; anything longer is a wrong reading.
const MAX_ASSET: usize = 256;

/// One detoured function.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Builder {
    UserBanner,
    Decoration,
}

impl Builder {
    pub const ALL: [Builder; 2] = [Builder::UserBanner, Builder::Decoration];

    pub fn name(self) -> &'static str {
        match self {
            Builder::UserBanner => "user banner",
            Builder::Decoration => "avatar decoration",
        }
    }

    /// The entry of this builder in this build.
    pub fn locate(self, scan: &Scan<'_>) -> Result<u32, LocatorError> {
        let builds = match self {
            Builder::UserBanner => PictureUrl::UserBanner,
            Builder::Decoration => PictureUrl::DecorationPreset,
        };
        scan.picture_url(builds).map(|found| found.rva)
    }
}

/// Whether the user switched the hook on.
pub fn wanted(cfg: &Config) -> bool {
    cfg.is_enabled(ID)
}

/// How many of the configured pictures were taken.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Filled {
    pub accepted: usize,
    pub refused: usize,
}

/// Puts the pictures of `config.toml` into `model`. A bad entry is counted and left out.
pub fn fill(cfg: &Config, model: &PictureOverrides) -> Filled {
    let mut filled = Filled::default();
    let Some(table) = cfg.plugins.get(ID) else {
        return filled;
    };
    for key in ["banners", "decorations"] {
        let Some(value) = table.get(key) else {
            continue;
        };
        let Some(entries) = value.as_table() else {
            filled.refused += 1;
            continue;
        };
        for (name, url) in entries {
            let taken = url.as_str().is_some_and(|url| match key {
                "banners" => name.parse().is_ok_and(|user| model.set_banner(user, url)),
                _ => model.set_decoration(name, url),
            });
            if taken {
                filled.accepted += 1;
            } else {
                filled.refused += 1;
            }
        }
    }
    filled
}

/// The decoration asset the client passed, or `None` when it cannot be one.
pub fn read_asset(mem: &dyn Memory, ptr: usize, len: usize) -> Option<String> {
    if ptr == 0 || len == 0 || len > MAX_ASSET {
        return None;
    }
    let mut bytes = vec![0u8; len];
    if !mem.read(ptr, &mut bytes) {
        return None;
    }
    String::from_utf8(bytes).ok()
}

#[cfg(all(windows, target_arch = "x86_64"))]
pub use install::{attach, prepare};

#[cfg(all(windows, target_arch = "x86_64"))]
mod install {
    use super::{Builder, read_asset};
    use crate::hook::{HookError, HookSet};
    use crate::hooks::detour::ProcessMemory;
    use crate::hooks::gateway_send::{put_string, read_frame};
    use crate::hooks::guard::{Breaker, LogFn};
    use phoecord_plugins::picture_overrides::PictureOverrides;
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
    use std::sync::{Arc, OnceLock};

    struct State {
        model: Arc<PictureOverrides>,
        /// The client's `__rust_alloc` and `__rust_dealloc`.
        allocator: (usize, usize),
        log: LogFn,
        breaker: Breaker,
    }

    static STATE: OnceLock<State> = OnceLock::new();
    static BANNER: AtomicUsize = AtomicUsize::new(0);
    static DECORATION: AtomicUsize = AtomicUsize::new(0);
    static REFUSED: AtomicBool = AtomicBool::new(false);

    type BannerFn = unsafe extern "C-unwind" fn(
        *mut usize,
        *const u8,
        u64,
        *const u8,
        usize,
        *const u8,
    ) -> *mut usize;

    type DecorationFn = unsafe extern "C-unwind" fn(
        *mut usize,
        *const u8,
        *const u8,
        usize,
        *const u8,
    ) -> *mut usize;

    /// Gives the detours what they need. The first call wins; returns whether this was it.
    pub fn attach(allocator: (usize, usize), model: Arc<PictureOverrides>, log: LogFn) -> bool {
        STATE
            .set(State {
                model,
                allocator,
                log,
                breaker: Breaker::new(super::ID),
            })
            .is_ok()
    }

    /// Prepares the detour of `builder` over the function at `target` (not active until the set
    /// is installed).
    ///
    /// # Safety
    /// [`attach`] was called with the client's own allocator shims, and `target` is the entry of
    /// `builder`'s function, located by its signature, with enough relocatable bytes at its start.
    pub unsafe fn prepare(
        set: &mut HookSet,
        builder: Builder,
        target: usize,
    ) -> Result<(), HookError> {
        let (detour, original) = match builder {
            Builder::UserBanner => (user_banner as BannerFn as *const (), &BANNER),
            Builder::Decoration => (decoration as DecorationFn as *const (), &DECORATION),
        };
        if original.load(Ordering::Acquire) != 0 {
            return Err(HookError::Detour(format!(
                "the {} detour is already prepared",
                builder.name()
            )));
        }
        // SAFETY: forwarded from the caller's contract; each detour has the signature and ABI of
        // the function it covers and passes every argument to it.
        let hook = unsafe { set.add(target as *const (), detour) }?;
        // Stored before the set is installed, so a detour never runs without it.
        original.store(hook.original() as usize, Ordering::Release);
        Ok(())
    }

    unsafe extern "C-unwind" fn user_banner(
        out: *mut usize,
        config: *const u8,
        user: u64,
        hash: *const u8,
        hash_len: usize,
        options: *const u8,
    ) -> *mut usize {
        // SAFETY: the trampoline of the function this detour covers, stored before the detour
        // was enabled; the arguments are the client's own.
        let returned = unsafe {
            let original: BannerFn = std::mem::transmute(BANNER.load(Ordering::Acquire));
            original(out, config, user, hash, hash_len, options)
        };
        replace(out as usize, |model| model.banner(user));
        returned
    }

    unsafe extern "C-unwind" fn decoration(
        out: *mut usize,
        config: *const u8,
        asset: *const u8,
        asset_len: usize,
        options: *const u8,
    ) -> *mut usize {
        // SAFETY: as in `user_banner`.
        let returned = unsafe {
            let original: DecorationFn = std::mem::transmute(DECORATION.load(Ordering::Acquire));
            original(out, config, asset, asset_len, options)
        };
        replace(out as usize, |model| {
            model.decoration(&read_asset(&ProcessMemory, asset as usize, asset_len)?)
        });
        returned
    }

    /// Puts the override `find` knows, if any, into the `String` the original just built at `out`.
    fn replace(out: usize, find: impl FnOnce(&PictureOverrides) -> Option<String>) {
        let Some(state) = STATE.get() else { return };
        state.breaker.guard(
            &state.log,
            || (),
            || {
                let Some(url) = find(&state.model) else {
                    return;
                };
                let Some((cap, ptr, _)) = read_frame(&ProcessMemory, out) else {
                    return;
                };
                let (alloc, dealloc) = state.allocator;
                // SAFETY: the client's allocator shims (`attach`); `out` is the `String` the
                // original just wrote, owned by its caller; an accepted URL is never empty.
                let put = unsafe { put_string(alloc, dealloc, out, cap, ptr, url.as_bytes()) };
                if !put && !REFUSED.swap(true, Ordering::Relaxed) {
                    (state.log)(&format!(
                        "{}: the client's allocator refused a URL; its own is kept",
                        super::ID
                    ));
                }
            },
        );
    }

    #[cfg(test)]
    mod tests {
        use super::*;
        use std::alloc::Layout;
        use std::hint::black_box;
        use std::sync::Mutex;

        /// The allocation size to refuse; 0 refuses none.
        static REFUSE: AtomicUsize = AtomicUsize::new(0);
        static FREED: AtomicUsize = AtomicUsize::new(0);

        extern "C" fn alloc(size: usize, align: usize) -> *mut u8 {
            if size == REFUSE.load(Ordering::Relaxed) {
                return std::ptr::null_mut();
            }
            // SAFETY: the test asks for non-zero sizes only.
            unsafe { std::alloc::alloc(Layout::from_size_align(size, align).unwrap()) }
        }

        extern "C" fn dealloc(ptr: *mut u8, size: usize, align: usize) {
            FREED.fetch_add(1, Ordering::Relaxed);
            // SAFETY: every buffer here came from `alloc` with this layout.
            unsafe { std::alloc::dealloc(ptr, Layout::from_size_align(size, align).unwrap()) }
        }

        /// What a client builder does: a `String` in its allocator, written to `out`.
        fn build(out: *mut usize, text: &str) -> *mut usize {
            let p = alloc(text.len(), 1);
            assert!(!p.is_null());
            // SAFETY: `p` holds `text.len()` bytes and `out` is a three-word record.
            unsafe {
                std::ptr::copy_nonoverlapping(text.as_ptr(), p, text.len());
                out.write(text.len());
                out.add(1).write(p as usize);
                out.add(2).write(text.len());
            }
            out
        }

        // Stand-ins with the client functions' signatures.
        #[inline(never)]
        unsafe extern "C-unwind" fn banner_stand_in(
            out: *mut usize,
            _config: *const u8,
            user: u64,
            _hash: *const u8,
            hash_len: usize,
            options: *const u8,
        ) -> *mut usize {
            let text = format!("cdn/banner/{user}/{hash_len}/{}", options as usize);
            build(out, black_box(&text))
        }

        #[inline(never)]
        unsafe extern "C-unwind" fn decoration_stand_in(
            out: *mut usize,
            _config: *const u8,
            _asset: *const u8,
            asset_len: usize,
            options: *const u8,
        ) -> *mut usize {
            let text = format!("cdn/decoration/{asset_len}/{}", options as usize);
            build(out, black_box(&text))
        }

        /// Calls a builder and takes the `String` it left, freeing it as the client would.
        fn taken(call: impl FnOnce(*mut usize) -> *mut usize) -> String {
            let mut record = [0usize; 3];
            let out = record.as_mut_ptr();
            assert_eq!(call(out), out);
            let [cap, ptr, len] = record;
            // SAFETY: the record describes a live buffer of the test allocator.
            let text = unsafe {
                String::from_utf8(std::slice::from_raw_parts(ptr as *const u8, len).to_vec())
            }
            .unwrap();
            dealloc(ptr as *mut u8, cap, 1);
            text
        }

        fn banner(user: u64) -> String {
            let f = black_box(banner_stand_in as BannerFn);
            let null = std::ptr::null();
            // SAFETY: the stand-in only writes the record.
            taken(|out| unsafe { f(out, null, user, null, 3, 5 as *const u8) })
        }

        fn decoration_of(asset: &[u8], len: usize) -> String {
            let f = black_box(decoration_stand_in as DecorationFn);
            let null = std::ptr::null();
            // SAFETY: the stand-in only writes the record.
            taken(|out| unsafe { f(out, null, asset.as_ptr(), len, 5 as *const u8) })
        }

        /// The detours' state is one per process, so one test walks through every case.
        #[test]
        fn the_detours_replace_only_what_has_an_override_and_are_removed() {
            let model = Arc::new(PictureOverrides::default());
            assert!(model.set_banner(7, "https://example.org/a-much-longer-banner-url.png"));
            assert!(model.set_decoration("a_asset", "https://e.org/d.png"));
            let lines = Arc::new(Mutex::new(Vec::<String>::new()));
            let sink = lines.clone();
            let log: LogFn = Arc::new(move |l| sink.lock().unwrap().push(l.to_string()));
            assert!(attach(
                (alloc as *const () as usize, dealloc as *const () as usize),
                model,
                log
            ));

            let mut set = HookSet::new();
            // SAFETY: each stand-in has its builder's signature.
            unsafe {
                prepare(
                    &mut set,
                    Builder::UserBanner,
                    banner_stand_in as BannerFn as usize,
                )
                .unwrap();
                prepare(
                    &mut set,
                    Builder::Decoration,
                    decoration_stand_in as DecorationFn as usize,
                )
                .unwrap();
                assert!(prepare(&mut set, Builder::UserBanner, 1).is_err());
            }
            set.install_all().unwrap();

            // An override replaces the URL and frees the original's buffer (plus the caller's own).
            let before = FREED.load(Ordering::Relaxed);
            assert_eq!(
                banner(7),
                "https://example.org/a-much-longer-banner-url.png"
            );
            assert_eq!(FREED.load(Ordering::Relaxed), before + 2);
            assert_eq!(decoration_of(b"a_asset", 7), "https://e.org/d.png");

            // No override: every argument reached the original and its answer stays.
            let before = FREED.load(Ordering::Relaxed);
            assert_eq!(banner(8), "cdn/banner/8/3/5");
            assert_eq!(FREED.load(Ordering::Relaxed), before + 1);
            assert_eq!(decoration_of(b"other", 5), "cdn/decoration/5/5");
            // A length that cannot be an asset's is not read.
            assert_eq!(
                decoration_of(b"a_asset", usize::MAX),
                format!("cdn/decoration/{}/5", usize::MAX)
            );
            assert!(lines.lock().unwrap().is_empty());

            // The allocator refuses the override's size only (the original's is another): the
            // client keeps its own URL, and it is logged once.
            REFUSE.store("https://e.org/d.png".len(), Ordering::Relaxed);
            for _ in 0..2 {
                assert_eq!(decoration_of(b"a_asset", 7), "cdn/decoration/7/5");
            }
            REFUSE.store(0, Ordering::Relaxed);
            assert_eq!(lines.lock().unwrap().len(), 1);

            set.uninstall_all().unwrap();
            assert_eq!(banner(7), "cdn/banner/7/3/5");
            assert_eq!(decoration_of(b"a_asset", 7), "cdn/decoration/7/5");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hooks::abi::Memory;
    use crate::signatures::SignatureSet;
    use std::sync::atomic::{AtomicUsize, Ordering};

    fn config(text: &str) -> Config {
        // Tests run in parallel: each call needs its own directory.
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let dir = std::env::temp_dir().join(format!(
            "phoecord-cdn-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("config.toml");
        std::fs::write(&path, text).unwrap();
        Config::load(&path).unwrap()
    }

    #[test]
    fn the_hook_is_off_unless_switched_on() {
        assert!(!wanted(&config("")));
        assert!(!wanted(&config(
            "[plugins.picture_hook]\nbanners = { \"7\" = \"https://e.org/b.png\" }\n"
        )));
        assert!(wanted(&config("[plugins.picture_hook]\nenabled = true\n")));
    }

    #[test]
    fn the_config_fills_the_model_and_counts_what_it_refuses() {
        let cfg = config(concat!(
            "[plugins.picture_hook]\nenabled = true\n",
            "banners = { \"7\" = \"https://e.org/b.png\", \"bob\" = \"https://e.org/x.png\", ",
            "\"8\" = \"http://e.org/x.png\", \"9\" = 5 }\n",
            "decorations = { a_asset = \"https://e.org/d.png\" }\n",
        ));
        let model = PictureOverrides::default();
        assert_eq!(
            fill(&cfg, &model),
            Filled {
                accepted: 2,
                refused: 3
            }
        );
        assert_eq!(model.banner(7).as_deref(), Some("https://e.org/b.png"));
        assert_eq!(model.banner(8), None);
        assert_eq!(
            model.decoration("a_asset").as_deref(),
            Some("https://e.org/d.png")
        );
    }

    #[test]
    fn tables_of_the_wrong_type_are_refused_not_fatal() {
        let cfg = config("[plugins.picture_hook]\nenabled = true\nbanners = \"no\"\n");
        let model = PictureOverrides::default();
        assert_eq!(
            fill(&cfg, &model),
            Filled {
                accepted: 0,
                refused: 1
            }
        );
        assert!(model.is_empty());
    }

    struct Fake(Vec<u8>);
    impl Memory for Fake {
        fn read(&self, addr: usize, buf: &mut [u8]) -> bool {
            let Some(src) = addr
                .checked_sub(0x1000)
                .and_then(|off| self.0.get(off..off.checked_add(buf.len())?))
            else {
                return false;
            };
            buf.copy_from_slice(src);
            true
        }
    }

    #[test]
    fn an_asset_is_read_only_when_it_is_sane() {
        let mem = Fake(b"a_asset\xff".to_vec());
        assert_eq!(read_asset(&mem, 0x1000, 7).as_deref(), Some("a_asset"));
        assert_eq!(read_asset(&mem, 0x1000, 0), None);
        assert_eq!(read_asset(&mem, 0x1000, 8), None, "not UTF-8");
        assert_eq!(read_asset(&mem, 0x1000, 9), None, "unreadable");
        assert_eq!(read_asset(&mem, 0x1000, usize::MAX), None, "huge");
        assert_eq!(read_asset(&mem, 0, 7), None, "null");
    }

    #[test]
    fn each_builder_is_located_by_its_own_signature() {
        let set =
            SignatureSet::parse("[build.\"1\"]\npicture_url_user_banner = { aob = \"11\" }\n")
                .unwrap();
        let version = crate::version::ClientVersion {
            file_version: Some("1".into()),
            text_hash: "00".into(),
            text_rva: 0x1000,
            text_len: 0,
        };
        let (_, sigs) = set.select(&version).unwrap();
        let scan = Scan {
            sigs,
            text: &[0u8, 0x11],
            text_rva: 0x1000,
            image_len: 0x2000,
            structural: None,
            build: "",
        };
        assert_eq!(Builder::UserBanner.locate(&scan), Ok(0x1001));
        assert_eq!(
            Builder::Decoration.locate(&scan),
            Err(LocatorError::Missing("picture_url_decoration"))
        );
    }
}
