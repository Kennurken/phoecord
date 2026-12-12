//! The signature names of `signatures/phoenix.toml` that a structural locator also finds, so a
//! Discord build without a table of its own (2.0.x Stable and Canary) still gets those hooks.
//!
//! Each name here was checked against the AOB table of 0.1.0.2498: the structural value equals the
//! table's (`phoecord check` on that build prints both). A name whose locator misses stays a miss
//! for that name only; the loader then falls back to the build's table, when it has one.

use crate::{Found, index::Index, locate};

pub mod elements;
pub mod lists;
pub mod menus;
pub mod misc;
pub mod pictures;
pub mod settings;
pub mod views;
pub mod volume;

/// The table names [`locate`] covers, in the order it reports them.
pub const NAMES: &[&str] = &[
    "element_div",
    "element_into_any",
    "element_push_child",
    "element_style",
    "element_text",
    "element_input_bar",
    "element_input_into_any",
    "dismiss_build",
    "dismiss_register",
    "layer_host_render",
    "member_row_build",
    "message_menu_push",
    "message_menu_after_anchor",
    "message_menu_build_call",
    "user_menu_push",
    "user_menu_after_anchor",
    "channel_menu_push",
    "channel_menu_after_anchor",
    "server_menu_push",
    "server_menu_after_anchor",
    "server_menu_dispatch",
    "server_menu_submenu",
    "server_menu_records",
    "voice_user_row",
    "settings_header",
    "settings_title",
    "settings_sidebar_push",
    "settings_sidebar_row",
    "settings_sidebar_row_vtable",
    "settings_sidebar_clone_context",
    "settings_sidebar_clone_weak",
    "settings_sidebar_list",
    "link_suspicious_download",
    "link_protocol_trusted",
    "jump_rejection",
    "last_editable_pick",
    "dm_list_ids",
    "volume_user_ceiling",
    "volume_stream_ceiling",
    "volume_engine_ceiling",
    "volume_menu_slider_call",
    "volume_stream_slider_drag",
    "volume_stream_slider_fill",
    "volume_stream_slider_keys",
    "avatar_crop_zoom_slider_call",
    "picture_url_avatar",
    "picture_url_user_banner",
    "picture_url_guild_banner",
    "picture_url_channel_icon",
    "picture_url_guild_icon",
    "picture_url_decoration",
    "picture_attachment_url",
    "element_group",
    "element_style_default",
    "element_layout",
    "element_click",
    "element_id",
    "element_input_value",
    "element_input_read",
    "element_input_new",
    "modifier_update",
    "element_image",
    "element_image_source",
    "avatar_render",
    "avatar_render_2",
    "avatar_render_3",
    "avatar_render_4",
    "banner_render",
    "banner_render_2",
    "banner_render_3",
    "profile_roles_render",
    "composer_buttons_render",
    "reaction_add",
    "reaction_command_step",
    "reaction_command_step_twin",
];

/// Every name of [`NAMES`] with its RVA (`rva` turns an address into one), or why it missed.
pub fn locate(ix: &Index<'_>, rva: &dyn Fn(usize) -> usize) -> Vec<(String, Found<usize>)> {
    let mut found: Vec<(String, Found<usize>)> = Vec::new();
    let mut put = |name: &str, value: Found<usize>| found.push((name.to_owned(), value.map(rva)));

    let gpui = locate::gpui::gpui(ix);
    let from_gpui = |pick: fn(&locate::gpui::Gpui) -> Option<usize>| {
        gpui.as_ref()
            .map_err(Clone::clone)
            .and_then(|g| pick(g).ok_or_else(|| "not on this build".to_owned()))
    };
    put("element_div", from_gpui(|g| Some(g.div_new)));
    put("element_into_any", from_gpui(|g| Some(g.div_into_any)));
    put("element_push_child", from_gpui(|g| g.div_push_any));
    put("element_style", from_gpui(|g| Some(g.div_style_mut)));
    put("element_text", from_gpui(|g| g.str_into_any));

    let fields = locate::fields::text_fields(ix);
    put(
        "element_input_bar",
        fields
            .as_ref()
            .map(|f| f.text_input_new)
            .map_err(Clone::clone),
    );
    put(
        "element_input_into_any",
        fields
            .as_ref()
            .map(|f| f.text_input_into_any)
            .map_err(Clone::clone),
    );

    let dismiss = locate::dismiss_stack::dismiss_stack(ix);
    put(
        "dismiss_build",
        dismiss.as_ref().map(|d| d.build).map_err(Clone::clone),
    );
    put(
        "dismiss_register",
        dismiss.as_ref().map(|d| d.register).map_err(Clone::clone),
    );

    put("layer_host_render", locate::settings::settings_layer(ix));
    // Only the row builder of 0.1.0.2498's shape, `(out, &item, _, &view, ..)`: on Discord 2.0.x the
    // member row locator finds the name builder instead, `(user_id, ..) -> node`
    // (`MemberName::Builder`), which ForceOwnerCrown's hook must not take for it.
    put(
        "member_row_build",
        locate::rows::member_row(ix).and_then(|row| match row.name {
            locate::rows::MemberName::Builder { .. } => Err(
                "2.0.x has no member row builder of 0.1.0.2498's shape (found the name builder)"
                    .to_owned(),
            ),
            _ => Ok(row.func),
        }),
    );
    put(
        "message_menu_push",
        locate::menu::message_context_menu(ix).map(|menu| menu.vec_push),
    );
    let menu = locate::menu::message_context_menu(ix);
    put(
        "message_menu_after_anchor",
        menu.as_ref()
            .map_err(Clone::clone)
            .and_then(|m| menus::after_anchor(ix, m)),
    );
    put(
        "message_menu_build_call",
        menu.as_ref()
            .map_err(Clone::clone)
            .and_then(|m| menus::build_call(ix, m.build_fn)),
    );

    let section = locate::settings::settings_section(ix);
    let title = section
        .as_ref()
        .map_err(Clone::clone)
        .and_then(|s| locate::settings::settings_title(ix, s.page_offset));
    put(
        "settings_header",
        title.as_ref().map(|t| t.header).map_err(Clone::clone),
    );
    put(
        "settings_title",
        title.as_ref().map(|t| t.name).map_err(Clone::clone),
    );
    put(
        "settings_sidebar_push",
        section
            .as_ref()
            .map_err(Clone::clone)
            .and_then(|s| locate::settings::settings_sidebar_rows(ix, s.page_offset))
            .map(|rows| rows.push),
    );
    found.extend(menus::target_names(ix, rva));
    found.extend(views::names(ix, rva));
    found.extend(settings::names(ix, rva));
    found.extend(misc::names(ix, rva));
    found.extend(lists::names(ix, rva));
    found.extend(volume::names(ix, rva));
    found.extend(pictures::names(ix, rva));
    found.extend(elements::names(ix, rva));
    found
}

/// The text field as `hooks::input` builds and reads one: `TextInput`'s size (what its
/// constructor writes), its placeholder and the `FieldState`'s `pending_value`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct TextField {
    pub bar_len: usize,
    pub placeholder: usize,
    pub pending_value: usize,
}

fn text_field(ix: &Index<'_>) -> Found<TextField> {
    let fields = locate::fields::text_fields(ix)?;
    let placeholder = match fields.layout.placeholders {
        locate::fields::Placeholders::Elements { text_input, .. } => text_input,
        other => return Err(format!("TextInput placeholder not decoded: {other:x?}")),
    };
    Ok(TextField {
        bar_len: fields.layout.text_input_size,
        placeholder,
        pending_value: fields.layout.pending_value,
    })
}

/// The switch row's layout as the loader's settings page builds one (`hooks::switch::RowLayout`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct SwitchRow {
    /// The row `Switch::new` writes.
    pub len: usize,
    /// The part of the row the label setter copies back.
    pub labelled: usize,
    /// The `Rc` pointer of `on_change`, its vtable after it.
    pub on_change: usize,
}

/// The names [`Layouts::report`] prints.
pub const LAYOUT_NAMES: &[&str] = &[
    "switch row layout",
    "settings page byte",
    "text input size",
    "menu item size",
    "menu icon",
    "sidebar captures",
    "sidebar list call",
    "view layout",
    "viewer layout",
    "text field",
    "interactivity",
    "modifier state",
    "avatar",
    "member nodes",
];

/// The struct layouts the loader's hooks read, decoded from the code of a build without a
/// hand-written entry. Each is on its own: a miss keeps only its hooks off.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Layouts {
    pub switch_row: Found<SwitchRow>,
    /// The byte of the client state that holds the open settings page.
    pub settings_page_byte: Found<usize>,
    /// `TextInput`'s size, which the settings search bar is built with.
    pub text_input_len: Found<usize>,
    /// One message menu entry record's size.
    #[serde(default = "not_decoded")]
    pub menu_item_size: Found<usize>,
    /// Where a menu entry record keeps its icon, and the client's icon names by id
    /// (`hooks::context_menu`, issue #497).
    #[serde(default = "not_decoded")]
    pub menu_icon: Found<locate::menu::MenuIcon>,
    /// A settings sidebar row's click closure (`hooks::settings_sidebar::CaptureLayout`).
    #[serde(default = "not_decoded")]
    pub sidebar_captures: Found<settings::Captures>,
    /// The call that hands the settings sidebar its finished list, where the list function is
    /// inlined (2.0.x): an RVA.
    #[serde(default = "not_decoded")]
    pub sidebar_list_call: Found<usize>,
    /// What the view wraps read in the views (`hooks::view_layout::ViewLayout`), field by field.
    #[serde(default = "not_decoded")]
    pub view_layout: Found<views::ViewLayoutFound>,
    /// The media viewer's zoom and pan and the window's mouse (`hooks::image_zoom::ViewerLayout`).
    #[serde(default = "not_decoded")]
    pub viewer_layout: Found<views::ViewerLayoutFound>,
    /// The text field `hooks::input` builds (`TextInput`'s size, its placeholder, the state's
    /// pending value).
    #[serde(default = "not_decoded")]
    pub text_field: Found<TextField>,
    /// The `Interactivity` offsets `hooks::element` writes into PhoeCord's divs.
    #[serde(default = "not_decoded")]
    pub interactivity: Found<elements::InteractivityLayout>,
    /// Where `modifier_update` keeps Shift (`hooks::behaviour`, ShowAllMessageButtons): the
    /// argument pointing to the window input state and the Shift byte in it.
    #[serde(default = "not_decoded")]
    pub modifier_state: Found<elements::ModifierState>,
    /// The avatar in its cell as `hooks::avatar` reads it (its length and size byte).
    #[serde(default = "not_decoded")]
    pub avatar: Found<elements::AvatarLayout>,
    /// The member list's name builder and node functions where rows are UI nodes (2.0.x,
    /// `hooks::member_nodes`).
    #[serde(default = "not_decoded")]
    pub member_nodes: Found<views::MemberNodes>,
}

fn not_decoded<T>() -> Found<T> {
    Err("not decoded by this locator code".to_owned())
}

impl Layouts {
    /// Every layout missed for `why` (an image the locators cannot read).
    #[must_use]
    pub fn missed(why: &str) -> Layouts {
        Layouts {
            switch_row: Err(why.to_owned()),
            settings_page_byte: Err(why.to_owned()),
            text_input_len: Err(why.to_owned()),
            menu_item_size: Err(why.to_owned()),
            menu_icon: Err(why.to_owned()),
            sidebar_captures: Err(why.to_owned()),
            sidebar_list_call: Err(why.to_owned()),
            view_layout: Err(why.to_owned()),
            viewer_layout: Err(why.to_owned()),
            text_field: Err(why.to_owned()),
            interactivity: Err(why.to_owned()),
            modifier_state: Err(why.to_owned()),
            avatar: Err(why.to_owned()),
            member_nodes: Err(why.to_owned()),
        }
    }

    /// Decodes every layout on `ix`; `rva` turns an address into an RVA.
    pub fn locate(ix: &Index<'_>, rva: &dyn Fn(usize) -> usize) -> Layouts {
        let menu = locate::menu::message_context_menu(ix);
        Layouts {
            switch_row: switch_row(ix),
            settings_page_byte: locate::settings::settings_section(ix).map(|s| s.page_offset),
            text_input_len: locate::fields::text_fields(ix).map(|f| f.layout.text_input_size),
            menu_item_size: menu.as_ref().map(|m| m.layout.size).map_err(Clone::clone),
            menu_icon: menu.and_then(|m| locate::menu::menu_icon(ix, &m)),
            sidebar_captures: settings::captures(ix),
            sidebar_list_call: settings::list_call(ix).map(rva),
            view_layout: views::view_layout(ix),
            viewer_layout: views::viewer_layout(ix),
            text_field: text_field(ix),
            interactivity: elements::interactivity_layout(ix),
            modifier_state: elements::modifier_update(ix).map(|update| update.state),
            avatar: elements::avatar_layout(ix),
            member_nodes: views::member_nodes(ix, rva),
        }
    }

    /// One line per layout, for `phoecord sigs` and the loader's log.
    #[must_use]
    pub fn report(&self) -> Vec<(&'static str, Result<String, String>)> {
        let hex = |v: &Found<usize>| v.as_ref().map(|v| format!("{v:#x}")).map_err(Clone::clone);
        vec![
            (
                "switch row layout",
                self.switch_row
                    .as_ref()
                    .map(|r| format!("{r:x?}"))
                    .map_err(Clone::clone),
            ),
            ("settings page byte", hex(&self.settings_page_byte)),
            ("text input size", hex(&self.text_input_len)),
            ("menu item size", hex(&self.menu_item_size)),
            (
                "menu icon",
                self.menu_icon
                    .as_ref()
                    .map(|i| {
                        format!(
                            "field {:#x}, none {:#x}, {} names",
                            i.field,
                            i.none,
                            i.names.len()
                        )
                    })
                    .map_err(Clone::clone),
            ),
            (
                "sidebar captures",
                self.sidebar_captures
                    .as_ref()
                    .map(|c| format!("{c:x?}"))
                    .map_err(Clone::clone),
            ),
            ("sidebar list call", hex(&self.sidebar_list_call)),
            (
                "view layout",
                self.view_layout
                    .as_ref()
                    .map(|v| format!("{v:x?}"))
                    .map_err(Clone::clone),
            ),
            (
                "viewer layout",
                self.viewer_layout
                    .as_ref()
                    .map(|v| format!("{v:x?}"))
                    .map_err(Clone::clone),
            ),
            (
                "text field",
                self.text_field
                    .as_ref()
                    .map(|v| format!("{v:x?}"))
                    .map_err(Clone::clone),
            ),
            (
                "interactivity",
                self.interactivity
                    .as_ref()
                    .map(|v| format!("{v:x?}"))
                    .map_err(Clone::clone),
            ),
            (
                "modifier state",
                self.modifier_state
                    .as_ref()
                    .map(|v| format!("{v:x?}"))
                    .map_err(Clone::clone),
            ),
            (
                "avatar",
                self.avatar
                    .as_ref()
                    .map(|v| format!("{v:x?}"))
                    .map_err(Clone::clone),
            ),
            (
                "member nodes",
                self.member_nodes
                    .as_ref()
                    .map(|v| format!("{v:x?}"))
                    .map_err(Clone::clone),
            ),
        ]
    }
}

/// `Switch`'s size and `on_change` from its decoded layout; the labelled part is the one constant
/// copy `Switch::label` makes of the row it takes by value (0x1e8 on 0.1.0.2498).
fn switch_row(ix: &Index<'_>) -> Found<SwitchRow> {
    let gpui = locate::gpui::gpui(ix)?;
    let layouts = locate::gpui_layout::gpui_layouts(ix, &gpui)?;
    let switch = layouts.switch;
    let label = ix.func(gpui.switch_label)?;
    let steps = label.flat_steps();
    let regs = locate::regs_of(ix, &steps);
    let mut lens = locate::copies(ix, &steps, &regs)
        .into_iter()
        .map(|copy| copy.len)
        .filter(|&len| len > switch.on_change.min(switch.size) / 2 && len < switch.size)
        .collect::<Vec<_>>();
    lens.sort_unstable();
    lens.dedup();
    let labelled = crate::one("Switch::label row copy", &lens)?;
    Ok(SwitchRow {
        len: switch.size,
        labelled,
        on_change: switch.on_change,
    })
}
