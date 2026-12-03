//! The toolbox surface (task 2.3.23): after `ChromeView`'s render, the switches of
//! [`crate::ui::toolbox`] pinned over the window's top right corner
//! ([`Builders::overlay`]). They are the client's own switch rows ([`crate::hooks::switch`])
//! with the settings page's click handler.
//!
//! The render of 0.1.0.2208 returns an element on both of its paths, and the position, inset and
//! size fields of a style are read statically (private recon note
//! `re-2-3-23-title-bar-and-position-2026-12-01.md`). Without the style functions nothing is
//! drawn: unpinned rows would take the window's room. Where the switches land and what they
//! cover is only known on a running client. **Not run on Phoenix** (2.5.1).

use crate::hooks::abi::Memory;
use crate::hooks::account::Source;
use crate::hooks::element::{Builders, Placement, holds_element};
use crate::hooks::guard::LogFn;
use crate::hooks::switch::Switches;
use crate::hooks::view_wrap::{RenderCall, ViewHook};
use crate::ui::settings_view;
use crate::ui::toolbox::{Toolbox, items};
use std::sync::atomic::{AtomicBool, Ordering};

/// The start of the element ids: other surfaces' rows have ids of their own.
const ID_PREFIX: &str = "phoecord-box";

/// The settings page's switches, and whether the toolbox was clicked open.
pub trait ToolboxSource: Source {
    fn toolbox_open(&self) -> bool;
}

/// The surface.
pub struct ToolboxHook<M, S> {
    memory: M,
    builders: Builders,
    switches: Switches,
    source: S,
    wanted: Toolbox,
    log: LogFn,
    off: AtomicBool,
}

impl<M: Memory + Send + Sync + 'static, S: ToolboxSource> ToolboxHook<M, S> {
    /// # Safety
    /// `builders`, with their styling, and `switches` must be the client's own functions, and the
    /// surface registered only on `ChromeView`'s render in that client.
    pub unsafe fn new(
        memory: M,
        builders: Builders,
        switches: Switches,
        source: S,
        wanted: Toolbox,
        log: LogFn,
    ) -> ToolboxHook<M, S> {
        ToolboxHook {
            memory,
            builders,
            switches,
            source,
            wanted,
            log,
            off: AtomicBool::new(false),
        }
    }

    /// Turns the surface off for the rest of the run, saying why the first time.
    fn turn_off(&self, why: &str) {
        if !self.off.swap(true, Ordering::AcqRel) {
            (self.log)(&format!("toolbox surface: off ({why})"));
        }
    }
}

impl<M: Memory + Send + Sync + 'static, S: ToolboxSource> ViewHook for ToolboxHook<M, S> {
    fn after(&self, call: &RenderCall) {
        if self.off.load(Ordering::Acquire) {
            return;
        }
        // Checked before anything is built: an element made for nothing would never be dropped.
        if !holds_element(&self.memory, call.out) {
            self.turn_off("the render's output is not an element");
            return;
        }
        let shown = items(
            &self.source.items(),
            &self.wanted.plugins,
            self.source.toolbox_open(),
        );
        let at = Placement {
            top: self.wanted.top,
            right: self.wanted.right,
            from_bottom: false,
        };
        // SAFETY: `new`'s contract: the functions are the client's own, and this runs from the
        // wrap of `ChromeView`'s render, right after it, on the UI thread. The rows are used
        // once, right here.
        let drawn = unsafe {
            let children = settings_view::children_with(
                &shown,
                &self.switches,
                &mut self.source.actions(),
                ID_PREFIX,
            );
            self.builders.overlay(&self.memory, call.out, &children, at)
        };
        match drawn {
            Ok(true) => {}
            Ok(false) => self.turn_off("the switches cannot be pinned in this client"),
            Err(e) => self.turn_off(&format!("nothing added: {e:?}")),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::found::View;
    use crate::hooks::element::stand_in;
    use crate::hooks::switch::stand_in as switches;
    use crate::ui::settings_view::{Action, Actions, Item};
    use std::sync::{Arc, Mutex, MutexGuard};

    struct Out(usize);

    impl Memory for Out {
        fn read(&self, addr: usize, buf: &mut [u8]) -> bool {
            let word = addr
                .checked_sub(self.0)
                .filter(|off| *off < 32 && off % 8 == 0)
                .map(|off| [0x11u64, 0x22, 0x33, 0][off / 8]);
            match word {
                Some(w) if buf.len() == 8 => {
                    buf.copy_from_slice(&w.to_le_bytes());
                    true
                }
                _ => false,
            }
        }
    }

    #[derive(Default)]
    struct Fixed {
        open: AtomicBool,
        actions: Mutex<Actions>,
    }

    impl Source for Arc<Fixed> {
        fn items(&self) -> Arc<Vec<Item>> {
            Arc::new(vec![Item::Switch {
                label: "name of a".into(),
                on: true,
                action: Action::Enable { plugin: "a".into() },
            }])
        }

        fn actions(&self) -> MutexGuard<'_, Actions> {
            self.actions.lock().unwrap()
        }
    }

    impl ToolboxSource for Arc<Fixed> {
        fn toolbox_open(&self) -> bool {
            self.open.load(Ordering::Acquire)
        }
    }

    type Surface = ToolboxHook<Out, Arc<Fixed>>;

    fn surface(out: usize, builders: Builders) -> (Surface, Arc<Fixed>, Arc<Mutex<Vec<String>>>) {
        let source = Arc::new(Fixed::default());
        let lines = Arc::new(Mutex::new(Vec::new()));
        let sink = lines.clone();
        let log: LogFn = Arc::new(move |line: &str| sink.lock().unwrap().push(line.into()));
        let wanted = Toolbox {
            plugins: vec!["a".into()],
            top: 4.0,
            right: 160.0,
        };
        // SAFETY: the functions are the stand-ins; nothing is registered in a client.
        let surface = unsafe {
            ToolboxHook::new(
                Out(out),
                builders,
                switches::SWITCHES,
                source.clone(),
                wanted,
                log,
            )
        };
        (surface, source, lines)
    }

    fn call(out: usize) -> RenderCall {
        RenderCall {
            view: View::WindowChrome,
            out,
            state: 0x10,
            window: 0x20,
            cx: 0x40,
        }
    }

    #[test]
    fn the_switch_is_pinned_over_the_window_and_the_window_keeps_its_size() {
        let mut out = [0x11u64, 0x22, 0x33, 0];
        let at = (&raw mut out) as usize;
        let (surface, source, lines) = surface(at, stand_in::BUILDERS);
        switches::take();
        stand_in::take();
        stand_in::take_looks();
        surface.after(&call(at));
        let rows: Vec<String> = switches::take().into_iter().map(|r| r.id).collect();
        assert_eq!(rows, ["phoecord-box-toolbox"]);
        assert_ne!(out, [0x11, 0x22, 0x33, 0]);
        let looks = stand_in::take_looks();
        let [holder, root] = &looks[..] else {
            panic!("two divs: {looks:?}");
        };
        assert_eq!(holder.layout.position, 1);
        assert_eq!(holder.layout.top, (0, 4.0));
        assert_eq!(holder.layout.right, (0, 160.0));
        assert_eq!(root.layout.width, (2, 1.0));
        assert_eq!(root.layout.height, (2, 1.0));
        assert!(lines.lock().unwrap().is_empty());
        // Clicked open, the plugin's switch comes under it.
        source.open.store(true, Ordering::Release);
        let mut out = [0x11u64, 0x22, 0x33, 0];
        let at = (&raw mut out) as usize;
        let (mut surface, ..) = (surface, ());
        surface.memory = Out(at);
        surface.after(&call(at));
        let rows: Vec<String> = switches::take().into_iter().map(|r| r.id).collect();
        assert_eq!(rows, ["phoecord-box-toolbox", "phoecord-box-plugin-a"]);
    }

    #[test]
    fn without_styling_or_with_another_layout_the_window_is_left_alone() {
        let unstyled = Builders {
            styling: None,
            ..stand_in::BUILDERS
        };
        for (builders, other_layout) in [(unstyled, false), (stand_in::BUILDERS, true)] {
            let mut out = [0x11u64, 0x22, 0x33, 0];
            let at = (&raw mut out) as usize;
            let (surface, _, lines) = surface(at, builders);
            switches::take();
            stand_in::OTHER_LAYOUT.set(other_layout);
            surface.after(&call(at));
            surface.after(&call(at));
            stand_in::OTHER_LAYOUT.set(false);
            assert_eq!(out, [0x11, 0x22, 0x33, 0]);
            // Built once at most: the surface is off afterwards.
            assert_eq!(switches::take().len(), 1);
            assert_eq!(lines.lock().unwrap().len(), 1);
        }
    }

    #[test]
    fn an_output_that_is_no_element_turns_the_surface_off_before_building() {
        let mut out = [0x11u64, 0x22, 0x33, 0];
        let at = (&raw mut out) as usize;
        let (surface, _, lines) = surface(at, stand_in::BUILDERS);
        switches::take();
        surface.after(&call(0xdead_0000));
        surface.after(&call(at));
        assert!(switches::take().is_empty());
        assert_eq!(lines.lock().unwrap().len(), 1);
    }
}
