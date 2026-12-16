//! The pictures to show instead of the client's own (task 2.3.8): a user's banner and an avatar
//! decoration. The picture URL hook of the loader reads [`shared_pictures`]. The loader fills it
//! from `[plugins.picture_hook]`, and the USRBG and Decor plugins (task 3.2.7) from their
//! databases.
//!
//! The hook runs inside Phoenix, and each of its two detours can miss on a build. For each detour
//! that is on in this process the loader calls [`PictureOverrides::mark_hooked`] with its
//! [`Picture`]; a plugin whose kind is not hooked fetches nothing and leaves the client's data
//! alone, since a banner or decoration it adds there would point at a picture the Discord CDN
//! does not have.
//!
//! On a proxy launch (every launch of Discord 2.0.x, whose REST answers the loader cannot read)
//! the plugins run in the proxy, not next to the hook. The loader then says over its pipe that its
//! banner detour is in (`pictures.sub`); the proxy holds [`PictureOverrides::hook_remotely`] for
//! as long as that connection lasts and pushes every change of its banners
//! ([`PictureOverrides::generation`]) to the loader's copy, which the detour reads (#978).

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex, OnceLock, PoisonError, RwLock};
use std::time::Duration;

/// The longest URL accepted.
pub const MAX_URL: usize = 2048;

/// The two kinds of picture the hook replaces, one detour each.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Picture {
    Banner,
    Decoration,
}

/// Replacement picture URLs: banners by user id, decorations by the decoration's asset.
#[derive(Debug, Default)]
pub struct PictureOverrides {
    banners: RwLock<HashMap<u64, String>>,
    decorations: RwLock<HashMap<String, String>>,
    banner_hooked: AtomicBool,
    decoration_hooked: AtomicBool,
    /// Loaders whose detour of that kind reads a copy of these overrides (a proxy launch).
    banner_remote: AtomicUsize,
    decoration_remote: AtomicUsize,
    /// Counts every change, so a copy elsewhere can follow them.
    generation: Mutex<u64>,
    changed: Condvar,
}

/// A loader's detour reads a copy of the overrides while this is held
/// ([`PictureOverrides::hook_remotely`]).
#[derive(Debug)]
pub struct RemoteHook {
    model: Arc<PictureOverrides>,
    kind: Picture,
}

impl Drop for RemoteHook {
    fn drop(&mut self) {
        self.model.remote(self.kind).fetch_sub(1, Ordering::AcqRel);
    }
}

/// An `https` URL with a host part, no spaces or control characters, at most [`MAX_URL`] bytes.
fn usable(url: &str) -> bool {
    url.len() <= MAX_URL
        && url.strip_prefix("https://").is_some_and(|r| !r.is_empty())
        && !url.chars().any(|c| c.is_whitespace() || c.is_control())
}

impl PictureOverrides {
    /// Shows `url` as `user`'s banner. `false`: the URL is not accepted.
    pub fn set_banner(&self, user: u64, url: &str) -> bool {
        let ok = usable(url);
        if ok {
            self.banners
                .write()
                .unwrap_or_else(PoisonError::into_inner)
                .insert(user, url.to_string());
            self.bump();
        }
        ok
    }

    /// Lets the client's own banner of `user` show again.
    pub fn remove_banner(&self, user: u64) {
        let removed = self
            .banners
            .write()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(&user)
            .is_some();
        if removed {
            self.bump();
        }
    }

    pub fn banner(&self, user: u64) -> Option<String> {
        self.banners
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .get(&user)
            .cloned()
    }

    /// Shows `url` for the decoration `asset`. `false`: no asset or the URL is not accepted.
    pub fn set_decoration(&self, asset: &str, url: &str) -> bool {
        let ok = !asset.is_empty() && usable(url);
        if ok {
            self.decorations
                .write()
                .unwrap_or_else(PoisonError::into_inner)
                .insert(asset.to_string(), url.to_string());
            self.bump();
        }
        ok
    }

    /// Lets the client's own picture of the decoration `asset` show again.
    pub fn remove_decoration(&self, asset: &str) {
        let removed = self
            .decorations
            .write()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(asset)
            .is_some();
        if removed {
            self.bump();
        }
    }

    /// Every banner override, by user id.
    pub fn banners(&self) -> Vec<(u64, String)> {
        self.banners
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .iter()
            .map(|(user, url)| (*user, url.clone()))
            .collect()
    }

    fn bump(&self) {
        *self
            .generation
            .lock()
            .unwrap_or_else(PoisonError::into_inner) += 1;
        self.changed.notify_all();
    }

    /// How many changes there were so far.
    pub fn generation(&self) -> u64 {
        *self
            .generation
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }

    /// Waits up to `limit` for a change after generation `seen`; returns the generation then.
    pub fn wait_changed(&self, seen: u64, limit: Duration) -> u64 {
        let guard = self
            .generation
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        let (guard, _) = self
            .changed
            .wait_timeout_while(guard, limit, |g| *g == seen)
            .unwrap_or_else(PoisonError::into_inner);
        *guard
    }

    pub fn decoration(&self, asset: &str) -> Option<String> {
        self.decorations
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .get(asset)
            .cloned()
    }

    fn flag(&self, kind: Picture) -> &AtomicBool {
        match kind {
            Picture::Banner => &self.banner_hooked,
            Picture::Decoration => &self.decoration_hooked,
        }
    }

    /// Says that the picture URL hook's detour for `kind` reads these overrides in this process
    /// (an in-process launch on Phoenix).
    pub fn mark_hooked(&self, kind: Picture) {
        self.flag(kind).store(true, Ordering::Release);
    }

    fn remote(&self, kind: Picture) -> &AtomicUsize {
        match kind {
            Picture::Banner => &self.banner_remote,
            Picture::Decoration => &self.decoration_remote,
        }
    }

    /// Says that a loader's detour for `kind` reads a copy of these overrides, pushed to it, until
    /// the guard is dropped (the proxy, while a loader is subscribed).
    pub fn hook_remotely(self: &Arc<Self>, kind: Picture) -> RemoteHook {
        self.remote(kind).fetch_add(1, Ordering::AcqRel);
        RemoteHook {
            model: self.clone(),
            kind,
        }
    }

    /// Whether the picture URL hook's detour for `kind` reads these overrides, here or as a copy
    /// a loader is pushed.
    pub fn hooked(&self, kind: Picture) -> bool {
        self.flag(kind).load(Ordering::Acquire) || self.remote(kind).load(Ordering::Acquire) > 0
    }

    pub fn is_empty(&self) -> bool {
        self.banners
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .is_empty()
            && self
                .decorations
                .read()
                .unwrap_or_else(PoisonError::into_inner)
                .is_empty()
    }
}

/// The overrides of this process, which the picture URL hook reads.
pub fn shared_pictures() -> Arc<PictureOverrides> {
    static SHARED: OnceLock<Arc<PictureOverrides>> = OnceLock::new();
    SHARED.get_or_init(Arc::default).clone()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_banner_and_a_decoration_are_kept_by_their_keys() {
        let p = PictureOverrides::default();
        assert!(p.is_empty());
        assert!(p.set_banner(7, "https://example.org/b.png"));
        assert!(p.set_decoration("a_asset", "https://example.org/d.png"));
        assert!(!p.is_empty());
        assert_eq!(p.banner(7).as_deref(), Some("https://example.org/b.png"));
        assert_eq!(p.banner(8), None);
        assert_eq!(
            p.decoration("a_asset").as_deref(),
            Some("https://example.org/d.png")
        );
        assert_eq!(p.decoration("other"), None);
        p.remove_banner(7);
        assert_eq!(p.banner(7), None);
        p.remove_decoration("a_asset");
        assert_eq!(p.decoration("a_asset"), None);
    }

    #[test]
    fn each_kind_is_hooked_on_its_own() {
        let p = PictureOverrides::default();
        assert!(!p.hooked(Picture::Banner) && !p.hooked(Picture::Decoration));
        p.mark_hooked(Picture::Banner);
        assert!(p.hooked(Picture::Banner));
        assert!(!p.hooked(Picture::Decoration));
        p.mark_hooked(Picture::Decoration);
        assert!(p.hooked(Picture::Decoration));
    }

    #[test]
    fn a_remote_hook_counts_while_it_is_held() {
        let p = Arc::new(PictureOverrides::default());
        let first = p.hook_remotely(Picture::Banner);
        let second = p.hook_remotely(Picture::Banner);
        assert!(p.hooked(Picture::Banner));
        assert!(!p.hooked(Picture::Decoration));
        drop(first);
        assert!(p.hooked(Picture::Banner), "another loader still reads it");
        drop(second);
        assert!(!p.hooked(Picture::Banner));
    }

    #[test]
    fn each_change_moves_the_generation_and_wakes_a_waiter() {
        let p = Arc::new(PictureOverrides::default());
        let g = p.generation();
        p.remove_banner(7);
        assert_eq!(p.generation(), g, "nothing was removed");
        assert!(!p.set_banner(7, "http://example.org/b.png"));
        assert_eq!(p.generation(), g, "a refused URL changes nothing");
        let seen = p.generation();
        let waiter = {
            let p = p.clone();
            std::thread::spawn(move || p.wait_changed(seen, Duration::from_secs(10)))
        };
        std::thread::sleep(Duration::from_millis(20));
        assert!(p.set_banner(7, "https://example.org/b.png"));
        assert_ne!(waiter.join().unwrap(), seen);
        assert_eq!(
            p.banners(),
            vec![(7, "https://example.org/b.png".to_string())]
        );
        let g = p.generation();
        p.remove_banner(7);
        assert!(p.set_decoration("a", "https://example.org/d.png"));
        p.remove_decoration("a");
        assert_eq!(p.generation(), g + 3);
        assert_eq!(p.wait_changed(g + 3, Duration::ZERO), g + 3);
    }

    #[test]
    fn only_clean_https_urls_are_accepted() {
        let p = PictureOverrides::default();
        let long = format!("https://example.org/{}", "a".repeat(MAX_URL));
        for bad in [
            "",
            "https://",
            "http://example.org/a.png",
            "file:///c:/a.png",
            "https://example.org/a b.png",
            "https://example.org/a\n.png",
            long.as_str(),
        ] {
            assert!(!p.set_banner(7, bad), "{bad:?}");
            assert!(!p.set_decoration("a", bad), "{bad:?}");
        }
        assert!(!p.set_decoration("", "https://example.org/a.png"));
        assert!(p.is_empty());
    }
}
