//! Saving the theme project as a PhoeCord theme (task 3.1.3): a `theme.toml` of Phoenix palette
//! tokens (2.3.1) next to the project's own CSS, so the same look applies to the native client
//! too, not only to Electron ones.
//!
//! Phoenix's palette is 749 named colours (`phoecord_loader::theme::tokens`), not a stylesheet,
//! so only PDSTheme's background, text and accent colours have anywhere to go: [`color_tokens`]
//! maps them onto the same tokens the Vencord importer (task 2.3.2,
//! `phoecord_loader::theme::import::MAP`) already uses for the same surfaces, so a theme saved
//! here and one imported from a Vencord CSS file land on the same Phoenix colours. Everything
//! else PDSTheme can do — fonts, radius, button/avatar/message shape, scrollbars, a gradient or
//! solid background, animation, custom CSS — has no Phoenix token at all; [`electron_only`]
//! reports which of those are in use, for the tab to show.
//!
//! The background picture is Phoenix's own `[background]` (task 3.1.4): [`baked_background`]
//! bakes the blur and brightness the editor applies as a CSS filter into the picture's own
//! pixels first, since Phoenix draws a `[background]` picture as it is and cannot blur
//! (`docs/phase-3/ai/ledger.md`'s 3.1.4 progress entry calls this out as 3.1.3's job). A solid
//! or gradient background has no picture to bake and stays Electron only.

use super::color::rgba;
use super::cssgen::{self, Shade};
use super::model::Settings;
use image::RgbaImage;

/// PDSTheme colour → Phoenix palette token, read off the three surfaces PDSTheme shades in
/// [`cssgen::derive`] (so the saved colour carries the same opacity the live preview shows) and
/// the plain text and accent fields. PDSTheme has no separate link colour, so `accent` stands in
/// for `text-link` too, the same way its single accent already colours every interactive state
/// in the CSS export.
pub fn color_tokens(s: &Settings) -> Vec<(&'static str, String)> {
    let ui = cssgen::derive(s);
    let shaded = |shade: &Shade| rgba(&shade.hex, shade.alpha);
    vec![
        ("background-base-low", shaded(&ui.chat)),
        ("background-base-lower", shaded(&ui.sidebar)),
        ("background-base-lowest", shaded(&ui.rail)),
        ("background-brand", s.accent.clone()),
        ("text-link", s.accent.clone()),
        ("text-default", s.text_color.clone()),
        ("text-muted", s.muted_color.clone()),
    ]
}

/// `name` for a `theme.toml`, empty text falling back as [`Theme::from_toml`] would.
fn theme_name(s: &Settings) -> &str {
    let t = s.theme_name.trim();
    if t.is_empty() { "PhoeCord theme" } else { t }
}

/// A TOML string literal: PDSTheme's own project may hold quotes or backslashes in its text
/// fields (`model::Project::to_json` keeps them verbatim), so this escapes like
/// `phoecord_loader::theme::import::Imported::to_toml` does, not like `format!("{value:?}")`
/// (Rust's escapes are not TOML's).
fn toml_str(s: &str) -> String {
    let mut out = String::from("\"");
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            c if c.is_control() => {}
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

/// The `theme.toml` text: `name`, `[colors]` ([`color_tokens`]), and `[background]` when
/// `background` names a picture already saved next to where this file will live (relative
/// paths in `[background]` resolve against the theme file's own folder,
/// `phoecord_loader::theme::Background::from_table`).
pub fn to_toml(s: &Settings, background: Option<&str>) -> String {
    let mut out = format!("name = {}\n\n[colors]\n", toml_str(theme_name(s)));
    for (token, value) in color_tokens(s) {
        out.push_str(&format!("{token} = {}\n", toml_str(&value)));
    }
    if let Some(image) = background {
        out.push_str("\n[background]\nimage = ");
        out.push_str(&toml_str(image));
        out.push('\n');
    }
    out
}

/// Fluent keys naming what PDSTheme can do that Phoenix's palette has no token for at all, for
/// the tab to list after a save (`docs/phase-3/ai/plan.md`'s 3.1.3: "values with no token listed
/// as Electron only, shown in the tab"). The first four are always true: nothing in 2.3.1's
/// palette can set a font, a shape (radius, button, avatar or message style), a scrollbar style
/// or run an animation. The rest depend on the project: `customCss` only when it holds something,
/// and the background only when it is not a decodable picture — a solid or gradient background
/// has no token, but a picture is Phoenix's own `[background]` (3.1.4) and drops off the list,
/// the way that task's ruling said it would once it landed.
pub fn electron_only(s: &Settings) -> Vec<&'static str> {
    let mut keys = vec![
        "gui-theme-electron-only-font",
        "gui-theme-electron-only-shape",
        "gui-theme-electron-only-scrollbar",
        "gui-theme-electron-only-animation",
    ];
    if !s.custom_css.trim().is_empty() {
        keys.push("gui-theme-electron-only-custom-css");
    }
    if s.bg_type != "image" || s.bg_image.trim().is_empty() {
        keys.push("gui-theme-electron-only-background");
    }
    keys
}

/// The project's background picture with its blur and brightness baked into its own pixels
/// ([`electron_only`]'s doc; 3.1.4's ledger entry on background blur). `None` when there is no
/// picture to bake (`bgType` is not `"image"`, or the field is empty); `Some(Err(_))` when the
/// file cannot be read or decoded, the same two faults the editor's own preview reports
/// (`tabs/themes.rs`'s `PicFault`), carrying the path so the caller can say which file failed.
pub fn baked_background(s: &Settings) -> Option<Result<RgbaImage, String>> {
    if s.bg_type != "image" || s.bg_image.trim().is_empty() {
        return None;
    }
    let decoded = image::ImageReader::open(&s.bg_image)
        .ok()
        .and_then(|r| r.with_guessed_format().ok())
        .and_then(|r| r.decode().ok());
    let Some(img) = decoded else {
        return Some(Err(s.bg_image.clone()));
    };
    // The live preview's own calibration (`tabs/themes.rs`'s `Pic::picture`): a CSS
    // `blur(Npx)` is about 0.6 N of the picture's own pixels when it is shown near its native
    // size, which a background drawn behind the whole window is.
    let sigma = s.image_blur as f32 * 0.6;
    let img = img.to_rgba8();
    let blurred = if sigma > 0.0 {
        image::imageops::fast_blur(&img, sigma)
    } else {
        img
    };
    Some(Ok(brightened(blurred, s.image_brightness)))
}

/// `filter: brightness(pct%)` baked into the pixels: every colour channel scaled by
/// `pct / 100` and clamped, alpha untouched — the same CSS filter `cssgen::build_css` writes
/// for an Electron client (`filter: blur(…) brightness(…)` on the wallpaper layer), applied here
/// to the pixels themselves since Phoenix's `[background]` cannot filter at render time.
fn brightened(mut img: RgbaImage, pct: i64) -> RgbaImage {
    let factor = pct as f32 / 100.0;
    for pixel in img.pixels_mut() {
        for channel in &mut pixel.0[..3] {
            *channel = (f32::from(*channel) * factor).round().clamp(0.0, 255.0) as u8;
        }
    }
    img
}

#[cfg(test)]
mod tests {
    use super::*;
    use phoecord_loader::theme::{Theme, tokens};

    #[test]
    fn every_mapped_token_is_a_real_phoenix_token() {
        let s = Settings::default();
        for (token, _) in color_tokens(&s) {
            assert!(tokens::token_index(token).is_some(), "{token}");
        }
    }

    #[test]
    fn the_toml_loads_back_as_a_theme_with_every_colour() {
        let s = Settings {
            theme_name: "Midnight\"Tide".into(),
            ..Settings::default()
        };
        let text = to_toml(&s, None);
        let (theme, problems) = Theme::from_toml(&text, "x").unwrap();
        assert!(problems.is_empty(), "{problems:?}");
        assert_eq!(theme.name, "Midnight\"Tide");
        assert_eq!(theme.colors.len(), color_tokens(&s).len());
        assert!(theme.background.is_none());
    }

    #[test]
    fn an_empty_name_falls_back_like_a_bare_theme_file() {
        let s = Settings {
            theme_name: "   ".into(),
            ..Settings::default()
        };
        let (theme, _) = Theme::from_toml(&to_toml(&s, None), "x").unwrap();
        assert_eq!(theme.name, "PhoeCord theme");
    }

    #[test]
    fn a_background_image_is_written_and_resolved_next_to_the_file() {
        let s = Settings::default();
        let text = to_toml(&s, Some("night-bg.png"));
        let (theme, problems) =
            Theme::from_toml_at(&text, "x", Some(std::path::Path::new("/themes"))).unwrap();
        assert!(problems.is_empty(), "{problems:?}");
        assert_eq!(
            theme.background.unwrap().image,
            std::path::PathBuf::from("/themes/night-bg.png")
        );
    }

    #[test]
    fn electron_only_always_lists_what_has_no_token_and_adds_custom_css_and_background() {
        let mut s = Settings {
            bg_type: "solid".into(),
            ..Settings::default()
        };
        let base = electron_only(&s);
        assert!(base.contains(&"gui-theme-electron-only-font"));
        assert!(base.contains(&"gui-theme-electron-only-background"));
        assert!(!base.contains(&"gui-theme-electron-only-custom-css"));

        s.custom_css = "body { color: red; }".into();
        assert!(electron_only(&s).contains(&"gui-theme-electron-only-custom-css"));

        s.bg_type = "image".into();
        s.bg_image = "wall.png".into();
        assert!(!electron_only(&s).contains(&"gui-theme-electron-only-background"));
    }

    #[test]
    fn no_background_setting_bakes_nothing() {
        let mut s = Settings {
            bg_type: "gradient".into(),
            ..Settings::default()
        };
        assert!(baked_background(&s).is_none());
        s.bg_type = "image".into();
        s.bg_image = String::new();
        assert!(baked_background(&s).is_none());
    }

    #[test]
    fn a_missing_background_file_is_reported_with_its_path() {
        let s = Settings {
            bg_type: "image".into(),
            bg_image: "/does/not/exist.png".into(),
            ..Settings::default()
        };
        assert_eq!(baked_background(&s), Some(Err(s.bg_image.clone())));
    }

    #[test]
    fn brightness_scales_channels_and_leaves_alpha() {
        let mut img = RgbaImage::new(1, 1);
        img.put_pixel(0, 0, image::Rgba([100, 200, 50, 128]));
        let out = brightened(img, 50);
        assert_eq!(out.get_pixel(0, 0).0, [50, 100, 25, 128]);
    }

    #[test]
    fn a_real_picture_is_decoded_blurred_and_brightened() {
        let dir =
            std::env::temp_dir().join(format!("phoecord-bake-{}-{}", std::process::id(), line!()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("bg.png");
        let mut img = RgbaImage::new(4, 4);
        for p in img.pixels_mut() {
            *p = image::Rgba([200, 200, 200, 255]);
        }
        img.save(&path).unwrap();

        let s = Settings {
            bg_type: "image".into(),
            bg_image: path.to_string_lossy().into_owned(),
            image_blur: 0,
            image_brightness: 50,
            ..Settings::default()
        };
        let baked = baked_background(&s).unwrap().unwrap();
        assert_eq!(baked.dimensions(), (4, 4));
        assert_eq!(baked.get_pixel(0, 0).0, [100, 100, 100, 255]);

        let _ = std::fs::remove_dir_all(&dir);
    }
}
