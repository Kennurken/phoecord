//! A theme project saved as a PhoeCord theme (task 3.1.3): the stylesheet for Electron clients,
//! and for Phoenix a `theme.toml` of the 2.3.1 palette tokens, with what has no token listed as
//! Electron only.
//!
//! This mapping is PhoeCord's own, not part of PDSTheme. Phoenix's palette holds flat colours, so
//! each surface is the theme's surface colour laid over the window's background at the theme's
//! surface opacity (what the stylesheet's `rgba()` surfaces look like over a plain background),
//! and the accent, text and muted colours go to the tokens that carry them. Which token paints
//! which part of the client is read from the token names and Discord's own CSS variables
//! (`docs/plugins/themes.md`), not yet checked on a running client (2.5.1).

use super::color::{mix, norm_hex};
use super::cssgen::derive;
use super::model::Settings;
use std::collections::BTreeMap;

/// A part of the theme Phoenix does not draw (yet): the stylesheet has it, `theme.toml` does
/// not. Task 3.1.4 takes items off this list as it finds a way to draw them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Gap {
    /// Fonts, sizes, weight, letter spacing.
    Typography,
    /// A two-colour gradient: Phoenix gets the colour halfway between.
    Gradient,
    /// The background picture with its blur, brightness and fit.
    Image,
    /// Surfaces see-through below 100 %: Phoenix gets them blended into solid colours.
    Opacity,
    /// Corner radius, button, avatar and message styles.
    Shapes,
    /// Frosted panels.
    Glass,
    /// Hover animations and the accent glow.
    Motion,
    CustomCss,
}

impl Gap {
    /// The setup's string for this item.
    pub fn key(self) -> &'static str {
        match self {
            Gap::Typography => "gui-theme-gap-typography",
            Gap::Gradient => "gui-theme-gap-gradient",
            Gap::Image => "gui-theme-gap-image",
            Gap::Opacity => "gui-theme-gap-opacity",
            Gap::Shapes => "gui-theme-gap-shapes",
            Gap::Glass => "gui-theme-gap-glass",
            Gap::Motion => "gui-theme-gap-motion",
            Gap::CustomCss => "gui-theme-gap-css",
        }
    }
}

/// What of `s` only Electron clients get, in the editors' order.
pub fn electron_only(s: &Settings) -> Vec<Gap> {
    let mut out = vec![Gap::Typography];
    match s.bg_type.as_str() {
        "gradient" => out.push(Gap::Gradient),
        "image" if !s.bg_image.is_empty() => out.push(Gap::Image),
        _ => {}
    }
    if s.surface_opacity < 100 {
        out.push(Gap::Opacity);
    }
    out.push(Gap::Shapes);
    if s.glass_blur > 0 {
        out.push(Gap::Glass);
    }
    if s.hover_animations || s.accent_glow {
        out.push(Gap::Motion);
    }
    if !s.custom_css.trim().is_empty() {
        out.push(Gap::CustomCss);
    }
    out
}

/// The colour behind the panels: the solid background, the middle of the gradient, or the
/// background colour under a picture (Phoenix draws no picture).
fn window(s: &Settings) -> String {
    match s.bg_type.as_str() {
        "gradient" => mix(&s.grad_color1, &s.grad_color2, 0.5),
        _ => norm_hex(&s.bg_color, "#000000"),
    }
}

/// Phoenix palette token → `#rrggbb`, for every token the mapping sets.
pub fn tokens(s: &Settings) -> BTreeMap<&'static str, String> {
    let d = derive(s);
    let base = window(s);
    // A derived surface laid over the window: `mix` by its alpha is `rgba()` over a solid.
    let over = |hex: &str, alpha: f64| mix(&base, hex, alpha);
    let chat = over(&d.chat.hex, d.chat.alpha);
    let sidebar = over(&d.sidebar.hex, d.sidebar.alpha);
    let rail = over(&d.rail.hex, d.rail.alpha);
    let user_panel = over(&d.user_panel.hex, d.user_panel.alpha);
    let floating = over(&d.floating.hex, d.floating.alpha);
    let composer = over(&d.composer.hex, d.composer.alpha);
    let embed = over(&d.embed.hex, d.embed.alpha);
    let accent = norm_hex(&s.accent, "#5865f2");
    let text = norm_hex(&s.text_color, "#ffffff");
    let muted = norm_hex(&s.muted_color, "#949ba4");
    let on_chat = |hex: &str, alpha: f64| mix(&chat, hex, alpha);
    let on_side = |hex: &str, alpha: f64| mix(&sidebar, hex, alpha);
    let (thumb, track) = match s.scrollbar_style.as_str() {
        "accent" => (on_chat(&accent, 0.75), on_chat(&text, 0.06)),
        "minimal" => (on_chat(&text, 0.22), chat.clone()),
        // Hidden: the bar takes the chat's own colour.
        _ => (chat.clone(), chat.clone()),
    };

    let mut m = BTreeMap::new();
    let mut set = |tokens: &[&'static str], value: &str| {
        for t in tokens {
            m.insert(*t, value.to_string());
        }
    };
    // Surfaces.
    set(
        &[
            "background-base-low",
            "chat-background",
            "chat-background-default",
        ],
        &chat,
    );
    set(&["background-base-lower"], &sidebar);
    set(&["background-base-lowest"], &rail);
    set(&["background-secondary-alt"], &user_panel);
    set(&["background-surface-high"], &floating);
    set(&["background-surface-higher"], &mix(&floating, &text, 0.03));
    set(
        &["background-surface-highest"],
        &mix(&floating, &text, 0.06),
    );
    set(
        &["chat-input-background", "input-background-default"],
        &composer,
    );
    set(&["background-code"], &embed);
    set(
        &["background-mod-subtle", "interactive-background-hover"],
        &on_chat(&text, 0.05),
    );
    set(&["background-mod-normal"], &on_chat(&text, 0.08));
    set(&["background-mod-strong"], &on_chat(&text, 0.12));
    set(
        &[
            "interactive-background-selected",
            "interactive-background-active",
        ],
        &on_side(&accent, 0.14),
    );
    set(&["message-background-hover"], &on_chat(&text, 0.03));
    set(&["mention-background"], &on_chat(&accent, 0.18));
    set(
        &["message-mentioned-background-default"],
        &on_chat(&accent, 0.10),
    );
    // The accent.
    set(
        &[
            "background-brand",
            "background-accent",
            "text-brand",
            "text-link",
            "mention-foreground",
            "border-focus",
            "input-border-active",
            "chat-input-send-button-active-background",
            "control-brand-foreground",
            "control-brand-foreground-new",
        ],
        &accent,
    );
    // Text.
    set(
        &[
            "text-default",
            "text-strong",
            "input-text-default",
            "interactive-text-hover",
            "interactive-text-active",
            "interactive-icon-hover",
            "interactive-icon-active",
        ],
        &text,
    );
    set(
        &[
            "text-muted",
            "text-subtle",
            "chat-text-muted",
            "channel-icon",
            "interactive-text-default",
            "interactive-icon-default",
            "input-placeholder-text-default",
            "channel-text-area-placeholder",
        ],
        &muted,
    );
    // Edges.
    set(&["border-subtle"], &on_chat(&text, 0.06));
    set(
        &["border-muted", "input-border-default"],
        &on_chat(&text, 0.10),
    );
    set(&["border-normal"], &on_chat(&text, 0.16));
    set(&["border-strong"], &on_chat(&text, 0.24));
    // Scrollbars.
    set(&["scrollbar-auto-thumb", "scrollbar-thin-thumb"], &thumb);
    set(&["scrollbar-auto-track", "scrollbar-thin-track"], &track);
    m
}

/// The `theme.toml` for Phoenix, named after the theme (written the way `phoecord theme import`
/// writes its files).
pub fn phoenix_toml(s: &Settings) -> String {
    let imported = phoecord_loader::theme::import::Imported {
        colors: tokens(s)
            .into_iter()
            .map(|(k, v)| (k.to_string(), v))
            .collect(),
        ..Default::default()
    };
    imported.to_toml(&theme_name(s))
}

/// The theme's name, or "PDSTheme" when it has none.
pub fn theme_name(s: &Settings) -> String {
    match s.theme_name.trim() {
        "" => "PDSTheme".to_string(),
        n => n.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pds::presets::PRESETS;
    use phoecord_loader::theme::{Theme, tokens::token_index};

    fn toml(s: &Settings) -> String {
        phoenix_toml(s)
    }

    #[test]
    fn every_key_is_a_phoenix_token() {
        for key in tokens(&Settings::default()).keys() {
            assert!(token_index(key).is_some(), "{key} is not a palette token");
        }
    }

    #[test]
    fn every_preset_loads_in_the_theme_engine_without_problems() {
        for p in &PRESETS {
            let mut s = Settings::default();
            p.apply(&mut s);
            let (theme, problems) = Theme::from_toml(&toml(&s), "x").unwrap();
            assert!(problems.is_empty(), "{}: {problems:?}", p.key);
            assert_eq!(theme.colors.len(), tokens(&s).len());
            assert_eq!(theme.name, s.theme_name);
        }
    }

    #[test]
    fn opaque_surfaces_keep_their_colours() {
        let mut s = Settings::default();
        s.set("surfaceOpacity", &100.into());
        s.set("bgType", &"solid".into());
        let t = tokens(&s);
        assert_eq!(t["background-base-low"], s.bg_primary);
        assert_eq!(t["background-base-lower"], s.bg_secondary);
        assert_eq!(t["background-base-lowest"], s.bg_tertiary);
        assert_eq!(t["background-brand"], s.accent);
        assert_eq!(t["text-default"], s.text_color);
        assert_eq!(t["text-muted"], s.muted_color);
    }

    #[test]
    fn see_through_surfaces_blend_into_the_background() {
        let mut s = Settings::default();
        s.set("bgType", &"solid".into());
        s.set("bgColor", &"#000000".into());
        s.set("bgPrimary", &"#ffffff".into());
        s.set("surfaceOpacity", &50.into());
        assert_eq!(
            tokens(&s)["background-base-low"],
            mix("#000000", "#ffffff", 0.5)
        );
    }

    #[test]
    fn a_hidden_scrollbar_takes_the_chats_colour() {
        let mut s = Settings::default();
        s.set("scrollbarStyle", &"hidden".into());
        let t = tokens(&s);
        assert_eq!(t["scrollbar-auto-thumb"], t["background-base-low"]);
    }

    #[test]
    fn electron_only_follows_the_settings() {
        let mut s = Settings::default();
        s.set("bgType", &"solid".into());
        s.set("surfaceOpacity", &100.into());
        s.set("glassBlur", &0.into());
        s.set("hoverAnimations", &false.into());
        s.set("accentGlow", &false.into());
        assert_eq!(electron_only(&s), vec![Gap::Typography, Gap::Shapes]);
        s.set("bgType", &"image".into());
        s.set("bgImage", &"/a.png".into());
        s.set("customCss", &"a { }".into());
        s.set("glassBlur", &10.into());
        assert_eq!(
            electron_only(&s),
            vec![
                Gap::Typography,
                Gap::Image,
                Gap::Shapes,
                Gap::Glass,
                Gap::CustomCss
            ]
        );
    }
}
