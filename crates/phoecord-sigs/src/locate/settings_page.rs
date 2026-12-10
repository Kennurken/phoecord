//! What PhoeCord's native settings page calls besides the element builders: the user settings
//! section's render (the hook) and the client's switch row, its label setter and its
//! `into_any_element` (`phoecord-loader`'s `locators::settings_page`, whose masked AOBs miss on
//! Discord 2.0.x). On 0.1.0.2498 each equals that locator's result.

use crate::{
    Found,
    index::{Index, Op},
    locate::{fields, gpui, gpui_layout, settings},
};

/// The functions, as addresses.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct SettingsPageFns {
    /// The user settings section's render.
    pub render: usize,
    /// `Switch::new(out, id_ptr, id_len, checked)`.
    pub switch_row: usize,
    /// The setter that drops the row's old label and takes a new `SharedString`: the one callee of
    /// `Switch::label` (which takes the row by value) that reads the label's tag byte from the
    /// row in its second argument.
    pub switch_label: usize,
    /// `<Switch as IntoElement>::into_any_element(out, row)`.
    pub switch_into_any: usize,
}

/// How many steps of the setter's head are looked at for the label read.
const HEAD: usize = 24;

/// Locates [`SettingsPageFns`].
pub fn settings_page(ix: &Index<'_>) -> Found<SettingsPageFns> {
    let render = settings::settings_section(ix)?.func;
    let builders = gpui::gpui(ix)?;
    let label_at = gpui_layout::gpui_layouts(ix, &builders)?.switch.label;
    let row = ix.isa.arg(1).ok_or("ISA has no second argument register")?;
    let mut setters = ix
        .func(builders.switch_label)?
        .calls()
        .into_iter()
        .filter(|&callee| {
            ix.func(callee).is_ok_and(|func| {
                func.flat_steps().iter().take(HEAD).any(|step| {
                    matches!(step.op, Op::Load { base, offset, size: 1, .. }
                        if base == row && usize::try_from(offset).ok() == Some(label_at))
                })
            })
        })
        .collect::<Vec<_>>();
    setters.sort_unstable();
    setters.dedup();
    let switch_label = crate::one("switch row label setter", &setters)?;
    let (switch_into_any, _) = fields::into_any(ix, "Switch")?;
    Ok(SettingsPageFns {
        render,
        switch_row: builders.switch_new,
        switch_label,
        switch_into_any,
    })
}
