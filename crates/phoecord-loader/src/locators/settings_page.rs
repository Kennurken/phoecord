//! Locator for the user settings section render and the Mana builders PhoeCord's native page
//! (task 2.3.3) needs, all checked against Phoenix `0.1.0.2208` only.
//!
//! The render's own entry (`ACCESSOR_AOB`, from the 2.3.3 settings probe, `phoecord-recon`
//! issue #3) is unique on its own: a 48-byte prologue, no masking needed. The developer page
//! (`page = 16`, `byte [self+0x61f]`, `ken-static-2.3.3-2026-11-28.md`) builds its Developer Mode
//! switch through two Mana/GPUI library calls PhoeCord's own row reuses directly rather than
//! re-implementing their layout: the switch-row builder (`div`-like, 213 call sites across the
//! binary, its own 64-byte prologue independently unique) and the append that splices a built row
//! into the page's root content. The append's own bytes are not usable as a locator: its entry is
//! an ICF-folded `jmp rel32` + padding shape shared by 34,858 places in `.text`, and the real body
//! it jumps to has a prologue matching 407 places — both far too generic. It and the
//! `with_description` setter right before it are instead found by their **fixed-offset `call
//! rel32`** from the render's own (unique) entry — a call site inside a uniquely-found function is
//! itself unique, the same reasoning [`gateway`](super::gateway) and [`theme`](super::theme) use
//! for a second fact, just simpler: no second string anchor needed, only arithmetic on an address
//! already proven unique (`ken-static-2.3.3-mana-abi-2026-11-29.md`, "real addresses").

use super::{Found, Image, LocatorError, exactly_one};
use crate::aob::Pattern;

/// The render's entry, the switch-row builder, and the two calls the developer page makes right
/// before its own epilogue to finish and append a row: `with_description(row, text) -> row`, then
/// `append(page_root, row)`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SettingsPage {
    pub render_rva: u32,
    pub switch_row_rva: u32,
    pub with_description_rva: u32,
    pub append_rva: u32,
}

/// The render's own 48-byte prologue (`phoecord-recon` issue #3, the 2.3.3 settings probe):
/// unique on its own, no masking needed.
const RENDER_AOB: &str = "55 41 57 41 56 41 55 41 54 56 57 53 48 81 EC F8 08 00 00 48 8D AC 24 80 00 00 00 48 C7 85 70 08 00 00 FE FF FF FF 4C 89 8D 90 07 00 00 4C 89 85";

/// The switch-row builder's own 64-byte prologue: unique on its own, confirmed by one call site
/// inside the render (`+0x870`), of 213 across the whole binary.
const SWITCH_ROW_AOB: &str = "55 56 57 53 48 81 EC 08 04 00 00 48 8D AC 24 80 00 00 00 48 C7 85 80 03 00 00 FE FF FF FF 44 88 CE 48 89 CB C6 85 60 03 00 00 18 48 89 95 68 03 00 00 4C 89 85 70 03 00 00 C6 85 58 03 00 00 02";

/// Offset of the `call rel32` to `with_description`, from the render's own entry (`0.1.0.2208`).
const WITH_DESCRIPTION_CALL_OFFSET: u32 = 0x293b;
/// Offset of the `call rel32` to `append`, from the render's own entry (`0.1.0.2208`).
const APPEND_CALL_OFFSET: u32 = 0x294f;

/// Reads the `call rel32` at `site` (an RVA within `image.text`) and resolves its target.
fn call_target(image: &Image<'_>, site: u32) -> Result<u32, LocatorError> {
    let bad = |why: &str| LocatorError::Bad {
        what: format!("call at {site:#x}"),
        why: why.into(),
    };
    let bytes = image.text.at(site).ok_or_else(|| bad("outside .text"))?;
    let five = bytes.get(..5).ok_or_else(|| bad("truncated"))?;
    if five[0] != 0xE8 {
        return Err(bad("not a call rel32 (another build moved it)"));
    }
    let rel = i32::from_le_bytes([five[1], five[2], five[3], five[4]]);
    let target = (site as i64) + 5 + i64::from(rel);
    u32::try_from(target).map_err(|_| bad("target out of RVA range"))
}

/// Locates the render, the switch-row builder, and the two fixed-offset calls the developer page
/// makes from it.
pub fn find(image: &Image<'_>) -> Located<SettingsPage> {
    let render_pattern = Pattern::parse(RENDER_AOB).expect("locator AOB is a fixed, valid pattern");
    let render_rva = exactly_one(
        "user settings section render",
        render_pattern
            .find_all(image.text.bytes)
            .map(|off| image.text.rva + off as u32),
    )?;
    let switch_row_pattern =
        Pattern::parse(SWITCH_ROW_AOB).expect("locator AOB is a fixed, valid pattern");
    let switch_row_rva = exactly_one(
        "settings switch-row builder",
        switch_row_pattern
            .find_all(image.text.bytes)
            .map(|off| image.text.rva + off as u32),
    )?;
    let with_description_rva = call_target(image, render_rva + WITH_DESCRIPTION_CALL_OFFSET)?;
    let append_rva = call_target(image, render_rva + APPEND_CALL_OFFSET)?;
    Ok(Found::new(
        SettingsPage {
            render_rva,
            switch_row_rva,
            with_description_rva,
            append_rva,
        },
        "render: masked AOB on its own 48-byte prologue, unique alone; switch-row builder: its \
         own 64-byte prologue, unique alone; with_description/append: fixed-offset call rel32 \
         from the render's entry, itself already unique (phoecord-recon, 2026-11-29)",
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

    /// An image with the render at `0x1000`, the switch-row builder at `0x1100`, and the two
    /// calls at the real offsets, each `call rel32` to a distinct made-up target.
    fn image_with_calls(with_description_to: u32, append_to: u32) -> Image<'static> {
        let render = pattern_bytes(RENDER_AOB);
        let switch_row = pattern_bytes(SWITCH_ROW_AOB);
        let mut text = vec![0xCCu8; 0x4000];
        text[0x20..0x20 + render.len()].copy_from_slice(&render);
        text[0x120..0x120 + switch_row.len()].copy_from_slice(&switch_row);
        let text_rva = 0x1000u32;
        let site_of = |offset: u32| 0x20 + offset as usize;
        let mut put_call = |offset: u32, to_rva: u32| {
            let at = site_of(offset);
            let site_rva = text_rva + 0x20 + offset;
            let rel = to_rva as i64 - (site_rva as i64 + 5);
            text[at] = 0xE8;
            text[at + 1..at + 5].copy_from_slice(&(rel as i32).to_le_bytes());
        };
        put_call(WITH_DESCRIPTION_CALL_OFFSET, with_description_to);
        put_call(APPEND_CALL_OFFSET, append_to);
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
    fn finds_render_switch_row_and_resolves_both_calls() {
        let img = image_with_calls(0x9000, 0xa000);
        let found = find(&img).unwrap();
        assert_eq!(found.value.render_rva, 0x1020);
        assert_eq!(found.value.switch_row_rva, 0x1120);
        assert_eq!(found.value.with_description_rva, 0x9000);
        assert_eq!(found.value.append_rva, 0xa000);
    }

    #[test]
    fn a_moved_call_is_bad_not_guessed() {
        let mut img = image_with_calls(0x9000, 0xa000);
        // Corrupt the append call's opcode byte (as if another build moved it).
        let at = 0x20 + APPEND_CALL_OFFSET as usize;
        let text = img.text.bytes.to_vec().into_boxed_slice();
        let mut text = text;
        text[at] = 0x90;
        img.text.bytes = Box::leak(text);
        assert!(matches!(find(&img), Err(LocatorError::Bad { .. })));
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
