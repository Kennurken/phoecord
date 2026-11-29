//! Locator for the user settings section render and the GPUI calls PhoeCord's native page
//! (task 2.3.3) needs, all checked against Phoenix `0.1.0.2208` only.
//!
//! The render's own entry (`RENDER_AOB`, from the 2.3.3 settings probe, `phoecord-recon`
//! issue #3) is unique on its own: a 48-byte prologue, no masking needed. The three GPUI
//! functions the hook calls are too generic to match by their own bytes (ICF-folded thunks shared
//! thousands of times), so each is found by a **fixed-offset instruction inside the render**, an
//! address already proven unique (`ken-static-2.3.3-mana-abi-2026-11-29.md`,
//! `re-2-3-10-render-abi-2026-11-29.md`):
//!
//! - `div()` and the `&'static Location` the developer page passes it: the `lea rdx` at `+0x7f2`
//!   and the `call` at `+0x800`;
//! - `Div::child::<AnyElement>` (`(out, parent, child) -> out`: pushes a 32-byte element onto the
//!   parent's children, then moves the `0x88`-byte parent into `out`; ken's notes called it
//!   `with_description`): the `call` at `+0x293b`;
//! - `<Div as IntoElement>::into_any_element` (`(out, div) -> out`, writes the 32-byte element;
//!   ken's notes called it `append`, but it is a `jmp` to GPUI's `into_any_element`): the `call`
//!   at `+0x294f`.

use super::{Found, Image, LocatorError, exactly_one};
use crate::aob::Pattern;

/// The render's entry and the GPUI calls the hook makes, as RVAs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SettingsPage {
    pub render_rva: u32,
    /// `gpui::div(out, &'static Location)`.
    pub div_rva: u32,
    /// The `Location` the developer page passes to `div()`.
    pub div_location_rva: u32,
    /// `Div::child::<AnyElement>(out, parent, child)`.
    pub child_rva: u32,
    /// `<Div as IntoElement>::into_any_element(out, div)`.
    pub into_any_rva: u32,
}

/// The render's own 48-byte prologue (`phoecord-recon` issue #3, the 2.3.3 settings probe):
/// unique on its own, no masking needed.
const RENDER_AOB: &str = "55 41 57 41 56 41 55 41 54 56 57 53 48 81 EC F8 08 00 00 48 8D AC 24 80 00 00 00 48 C7 85 70 08 00 00 FE FF FF FF 4C 89 8D 90 07 00 00 4C 89 85";

/// Offset of the `lea rdx, [rip+rel32]` that loads `div()`'s `Location` (`0.1.0.2208`).
const DIV_LOCATION_LEA_OFFSET: u32 = 0x7f2;
/// Offset of the `call rel32` to `div()` (`0.1.0.2208`).
const DIV_CALL_OFFSET: u32 = 0x800;
/// Offset of the `call rel32` to `Div::child::<AnyElement>` (`0.1.0.2208`).
const CHILD_CALL_OFFSET: u32 = 0x293b;
/// Offset of the `call rel32` to `into_any_element` (`0.1.0.2208`).
const INTO_ANY_CALL_OFFSET: u32 = 0x294f;

fn bad(site: u32, why: &str) -> LocatorError {
    LocatorError::Bad {
        what: format!("instruction at {site:#x}"),
        why: why.into(),
    }
}

/// Reads the `call rel32` at `site` (an RVA within `image.text`) and resolves its target.
fn call_target(image: &Image<'_>, site: u32) -> Result<u32, LocatorError> {
    let bytes = image
        .text
        .at(site)
        .ok_or_else(|| bad(site, "outside .text"))?;
    let five = bytes.get(..5).ok_or_else(|| bad(site, "truncated"))?;
    if five[0] != 0xE8 {
        return Err(bad(site, "not a call rel32 (another build moved it)"));
    }
    let rel = i32::from_le_bytes([five[1], five[2], five[3], five[4]]);
    let target = (site as i64) + 5 + i64::from(rel);
    u32::try_from(target).map_err(|_| bad(site, "target out of RVA range"))
}

/// Reads the `lea rdx, [rip+rel32]` (`48 8D 15`) at `site` and resolves what it loads.
fn lea_rdx_target(image: &Image<'_>, site: u32) -> Result<u32, LocatorError> {
    let bytes = image
        .text
        .at(site)
        .ok_or_else(|| bad(site, "outside .text"))?;
    let seven = bytes.get(..7).ok_or_else(|| bad(site, "truncated"))?;
    if seven[..3] != [0x48, 0x8D, 0x15] {
        return Err(bad(
            site,
            "not a lea rdx, [rip+rel32] (another build moved it)",
        ));
    }
    let rel = i32::from_le_bytes([seven[3], seven[4], seven[5], seven[6]]);
    let target = (site as i64) + 7 + i64::from(rel);
    u32::try_from(target).map_err(|_| bad(site, "target out of RVA range"))
}

/// Locates the render and resolves the GPUI calls from fixed offsets inside it.
pub fn find(image: &Image<'_>) -> Located<SettingsPage> {
    let render_pattern = Pattern::parse(RENDER_AOB).expect("locator AOB is a fixed, valid pattern");
    let render_rva = exactly_one(
        "user settings section render",
        render_pattern
            .find_all(image.text.bytes)
            .map(|off| image.text.rva + off as u32),
    )?;
    let div_location_rva = lea_rdx_target(image, render_rva + DIV_LOCATION_LEA_OFFSET)?;
    let div_rva = call_target(image, render_rva + DIV_CALL_OFFSET)?;
    let child_rva = call_target(image, render_rva + CHILD_CALL_OFFSET)?;
    let into_any_rva = call_target(image, render_rva + INTO_ANY_CALL_OFFSET)?;
    Ok(Found::new(
        SettingsPage {
            render_rva,
            div_rva,
            div_location_rva,
            child_rva,
            into_any_rva,
        },
        "render: its own 48-byte prologue, unique alone; div, its Location, Div::child and \
         into_any_element: fixed-offset instructions inside the render (phoecord-recon, \
         2026-11-29)",
    ))
}

type Located<T> = Result<Found<T>, LocatorError>;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::locators::Region;

    fn pattern_bytes(pattern: &str) -> Vec<u8> {
        pattern
            .split_whitespace()
            .map(|t| {
                if t == "??" {
                    0x90
                } else {
                    u8::from_str_radix(t, 16).unwrap()
                }
            })
            .collect()
    }

    /// An image with the render at `0x1020` and the four instructions at their real offsets.
    fn image_with_calls(break_into_any: bool) -> Image<'static> {
        let render = pattern_bytes(RENDER_AOB);
        let mut text = vec![0xCCu8; 0x4000];
        text[0x20..0x20 + render.len()].copy_from_slice(&render);
        let text_rva = 0x1000u32;
        let mut put = |offset: u32, opcode: &[u8], to_rva: u32| {
            let at = 0x20 + offset as usize;
            let len = opcode.len() + 4;
            let site_rva = text_rva + 0x20 + offset;
            let rel = to_rva as i64 - (site_rva as i64 + len as i64);
            text[at..at + opcode.len()].copy_from_slice(opcode);
            text[at + opcode.len()..at + len].copy_from_slice(&(rel as i32).to_le_bytes());
        };
        put(DIV_LOCATION_LEA_OFFSET, &[0x48, 0x8D, 0x15], 0x7000);
        put(DIV_CALL_OFFSET, &[0xE8], 0x8000);
        put(CHILD_CALL_OFFSET, &[0xE8], 0x9000);
        put(INTO_ANY_CALL_OFFSET, &[0xE8], 0xa000);
        if break_into_any {
            text[0x20 + INTO_ANY_CALL_OFFSET as usize] = 0x90;
        }
        Image {
            text: Region {
                rva: text_rva,
                bytes: Box::leak(text.into_boxed_slice()),
            },
            rdata: Region { rva: 0, bytes: &[] },
            functions: vec![],
            image_base: 0,
        }
    }

    #[test]
    fn finds_the_render_and_resolves_every_instruction() {
        let found = find(&image_with_calls(false)).unwrap();
        assert_eq!(
            found.value,
            SettingsPage {
                render_rva: 0x1020,
                div_rva: 0x8000,
                div_location_rva: 0x7000,
                child_rva: 0x9000,
                into_any_rva: 0xa000,
            }
        );
    }

    #[test]
    fn a_moved_call_is_bad_not_guessed() {
        assert!(matches!(
            find(&image_with_calls(true)),
            Err(LocatorError::Bad { .. })
        ));
    }

    #[test]
    fn missing_render_is_not_guessed() {
        let img = Image {
            text: Region {
                rva: 0x1000,
                bytes: &[0xCC; 0x100],
            },
            rdata: Region { rva: 0, bytes: &[] },
            functions: vec![],
            image_base: 0,
        };
        assert!(matches!(
            find(&img),
            Err(LocatorError::Missing { what }) if what == "user settings section render"
        ));
    }
}
