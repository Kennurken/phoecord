//! Locator for the client's colour builder (task 3.1.4): `fn(out: &mut Hsla, rgba: u32)`.
//!
//! Phoenix builds every colour it draws from a packed `0xRRGGBBAA` (red in the top byte) through
//! this one function: it byte-swaps the value, divides by 255 in a helper and converts to HSL.
//! Literal colours in the client's code and palette colours go through it alike (about 2730 call
//! sites on `0.1.0.2208`), so a detour at its entry ([`crate::hooks::colour_remap`]) can draw any
//! colour as another one (`theme.toml`'s `[remap]`).
//!
//! The compiler emitted **three copies** of it on `0.1.0.2208` (the main one and two with a
//! handful of callers each; `phoecord-recon`, "3.1.4 prep", 2026-12-04). Their bodies are the
//! same, but each calls its own RGBA -> float helper (three helpers, different code), so only the
//! bytes up to that call are shared. All of them are hooked: a colour built through a missed copy
//! would keep its own value. The masked AOB covers the prologue (stack size and save-slot offsets masked)
//! up to the call into the RGBA → float helper and the first loads of its result; it matches
//! exactly those three on that build.
//!
//! Every match must also start a function (`.pdata`) and its helper call must land in `.text`:
//! two facts on top of the bytes, so a lookalike elsewhere in the binary is refused rather than
//! hooked. The helpers are not compared: on `0.1.0.2208` each copy calls a different one. More
//! than [`MAX_COPIES`] matches is `Ambiguous`.
//!
//! Checked against Phoenix `0.1.0.2208` only (static; the detour has not run live yet).

use super::{Found, Image, LocatorError};
use crate::aob::Pattern;

/// The builder's prologue through the call into its helper and the first loads of its result.
pub(crate) const BUILDER_AOB: &str = "56 57 48 83 EC ?? 44 0F 29 4C 24 ?? 44 0F 29 44 24 ?? \
     0F 29 7C 24 ?? 0F 29 74 24 ?? 48 89 CE 48 8D 7C 24 ?? 48 89 F9 E8 ?? ?? ?? ?? \
     F3 0F 10 0F F3 0F 10 47 04 F3 0F 10 57 08 0F 28 D8 F3 0F 5F";

/// Offset of the `call rel32` (`E8`) into the helper inside a match.
const HELPER_CALL: usize = 39;

/// Most copies the locator accepts (3 on `0.1.0.2208`).
pub const MAX_COPIES: usize = 8;

/// The colour builder's copies.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ColourBuilders {
    /// Entry RVAs of every copy, ascending.
    pub rvas: Vec<u32>,
    /// RVA of the RGBA → float helper each copy calls, in the order of `rvas`.
    pub helper_rvas: Vec<u32>,
}

/// Locates every copy of the colour builder.
pub fn find(image: &Image<'_>) -> Result<Found<ColourBuilders>, LocatorError> {
    const WHAT: &str = "rgba -> Hsla colour builder";
    let pattern = Pattern::parse(BUILDER_AOB).expect("locator AOB is a fixed, valid pattern");
    let text = image.text.bytes;
    let mut rvas = Vec::new();
    let mut helper_rvas = Vec::new();
    for off in pattern.find_all(text) {
        let rva = image.text.rva + off as u32;
        if image.functions.binary_search_by_key(&rva, |f| f.0).is_err() {
            return Err(LocatorError::Bad {
                what: WHAT.into(),
                why: format!("a match at {rva:#x} does not start a function"),
            });
        }
        let at = off + HELPER_CALL;
        let rel = i32::from_le_bytes(text[at + 1..at + 5].try_into().expect("4 bytes"));
        let helper = rva as i64 + HELPER_CALL as i64 + 5 + rel as i64;
        let text_end = image.text.rva as i64 + text.len() as i64;
        if helper < image.text.rva as i64 || helper >= text_end {
            return Err(LocatorError::Bad {
                what: WHAT.into(),
                why: format!("the match at {rva:#x} calls {helper:#x}, outside .text"),
            });
        }
        rvas.push(rva);
        helper_rvas.push(helper as u32);
    }
    if rvas.is_empty() {
        return Err(LocatorError::Missing { what: WHAT.into() });
    }
    if rvas.len() > MAX_COPIES {
        return Err(LocatorError::Ambiguous {
            what: WHAT.into(),
            count: rvas.len(),
        });
    }
    let how = format!(
        "masked AOB on the builder's prologue, {} cop{} each starting a function and calling a \
         helper in .text (phoecord-recon, 2026-12-04)",
        rvas.len(),
        if rvas.len() == 1 { "y" } else { "ies" }
    );
    Ok(Found::new(ColourBuilders { rvas, helper_rvas }, how))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::locators::Region;

    fn pattern_bytes() -> Vec<u8> {
        BUILDER_AOB
            .split_whitespace()
            .map(|t| {
                if t == "??" {
                    0x28
                } else {
                    u8::from_str_radix(t, 16).unwrap()
                }
            })
            .collect()
    }

    const TEXT_RVA: u32 = 0x1000;
    const HELPER: u32 = 0x1F00;

    /// A copy of the builder at `at`, its call aimed at `helper`.
    fn put(text: &mut [u8], at: usize, helper: u32) {
        let bytes = pattern_bytes();
        text[at..at + bytes.len()].copy_from_slice(&bytes);
        let call = at + HELPER_CALL;
        let next = TEXT_RVA as i64 + call as i64 + 5;
        let rel = (helper as i64 - next) as i32;
        text[call + 1..call + 5].copy_from_slice(&rel.to_le_bytes());
    }

    fn image(copies: &[(usize, u32)], functions: &[usize]) -> Image<'static> {
        let mut text = vec![0xCCu8; 0x1000];
        for &(at, helper) in copies {
            put(&mut text, at, helper);
        }
        Image {
            text: Region {
                rva: TEXT_RVA,
                bytes: Box::leak(text.into_boxed_slice()),
            },
            rdata: Region {
                rva: 0x8000,
                bytes: &[],
            },
            functions: functions
                .iter()
                .map(|&at| (TEXT_RVA + at as u32, TEXT_RVA + at as u32 + 0x80))
                .collect(),
            image_base: 0,
        }
    }

    #[test]
    fn finds_every_copy_like_the_three_on_the_real_build() {
        let at = [0x100, 0x400, 0x700];
        let img = image(&at.map(|a| (a, HELPER)), &at);
        let found = find(&img).unwrap().value;
        assert_eq!(found.rvas, at.map(|a| TEXT_RVA + a as u32).to_vec());
        assert_eq!(found.helper_rvas, vec![HELPER; 3]);
    }

    #[test]
    fn no_copy_is_missing() {
        let img = image(&[], &[]);
        assert!(matches!(find(&img), Err(LocatorError::Missing { .. })));
    }

    #[test]
    fn a_match_inside_a_function_is_refused() {
        let img = image(&[(0x100, HELPER), (0x404, HELPER)], &[0x100, 0x400]);
        assert!(matches!(find(&img), Err(LocatorError::Bad { .. })));
    }

    #[test]
    fn copies_may_call_different_helpers_like_on_the_real_build() {
        let img = image(&[(0x100, HELPER), (0x400, HELPER + 0x70)], &[0x100, 0x400]);
        let found = find(&img).unwrap().value;
        assert_eq!(found.helper_rvas, vec![HELPER, HELPER + 0x70]);
    }

    #[test]
    fn a_helper_call_out_of_text_is_refused() {
        let img = image(&[(0x100, HELPER), (0x400, 0x9000)], &[0x100, 0x400]);
        assert!(matches!(find(&img), Err(LocatorError::Bad { .. })));
    }

    #[test]
    fn too_many_copies_are_ambiguous() {
        let at: Vec<usize> = (0..=MAX_COPIES).map(|i| 0x80 + i * 0x100).collect();
        let copies: Vec<_> = at.iter().map(|&a| (a, HELPER)).collect();
        let img = image(&copies, &at);
        assert!(matches!(
            find(&img),
            Err(LocatorError::Ambiguous { count, .. }) if count == MAX_COPIES + 1
        ));
    }
}
