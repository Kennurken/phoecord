//! The themes tab (task 3.1.2): PDSTheme's editor inside the setup. Six editors (general,
//! typography, colours, background, shapes, effects) change a theme project of the theme core
//! (`crate::pds`), a live Discord preview follows every change, and the project opens and saves
//! as PDSTheme's `.pds.json` and exports as CSS.
//!
//! The editors follow PDSTheme by PrikolProvider (https://github.com/PrikolProvider/PDSTheme,
//! MIT, commit ef6e60d): `qml/pages/*.qml` for the controls and their ranges, `pds/backend.py`
//! for the actions. Every value goes through the theme core's `Settings::set`, so it is
//! clamped and checked as PDSTheme checks it.

use crate::app::{App, Dialog, button_row};
use crate::pds::model::{self, FONT_FAMILIES, Project, Settings};
use crate::pds::{cssgen, phoecord, presets};
use crate::sound::Sfx;
use crate::tabs::theme_preview::{self, Picture, Words};
use crate::text::Tr;
use crate::theme::{self, color};
use crate::widgets::{self, Button, Kind, Tone};
use eframe::egui::{self, Id, Rect, Sense, StrokeKind, TextureHandle, pos2, vec2};
use egui_phosphor::regular as icon;
use serde_json::Value;
use std::collections::HashMap;
use std::path::{Path, PathBuf};

/// Where the project is kept between starts (eframe storage).
pub const STORE_KEY: &str = "theme_project";

const SECTIONS: [&str; 6] = [
    "gui-theme-nav-general",
    "gui-theme-nav-typography",
    "gui-theme-nav-colors",
    "gui-theme-nav-background",
    "gui-theme-nav-shapes",
    "gui-theme-nav-effects",
];

/// PDSTheme's accent swatches (`ColorsPage.qml`).
const SWATCHES: [&str; 9] = [
    "#2dd4bf", "#22d3ee", "#60a5fa", "#34d399", "#a3e635", "#fbbf24", "#fb7185", "#f87171",
    "#e5e7eb",
];

/// PDSTheme's text weights (`TypographyPage.qml`).
const WEIGHTS: [(i64, &str); 5] = [
    (300, "gui-theme-weight-light"),
    (400, "gui-theme-weight-regular"),
    (500, "gui-theme-weight-medium"),
    (600, "gui-theme-weight-semibold"),
    (700, "gui-theme-weight-bold"),
];

/// Longest side of the decoded background picture kept for the preview.
const PICTURE_MAX: u32 = 960;

/// Why the background picture is not shown.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PicFault {
    /// No file at the path.
    Missing,
    /// The file is there but is not a picture the setup can read.
    Undecodable,
}

/// A picture being decoded on a worker thread: `None` until it is done.
type Decoding = std::sync::Arc<std::sync::Mutex<Option<Result<image::RgbaImage, PicFault>>>>;

/// Read and decode the background picture, scaled down for the preview.
fn decode_picture(path: &Path) -> Result<image::RgbaImage, PicFault> {
    let reader = image::ImageReader::open(path).map_err(|_| PicFault::Missing)?;
    reader
        .with_guessed_format()
        .ok()
        .and_then(|r| r.decode().ok())
        .map(|img| img.thumbnail(PICTURE_MAX, PICTURE_MAX).to_rgba8())
        .ok_or(PicFault::Undecodable)
}

/// The background picture as the preview needs it.
struct Pic {
    path: String,
    decoding: Decoding,
    /// `None` while decoding or when the file could not be read or decoded.
    base: Option<image::RgbaImage>,
    fault: Option<PicFault>,
    back: Option<(i64, TextureHandle)>,
    glass: Option<(i64, TextureHandle)>,
}

pub struct State {
    pub project: Project,
    section: usize,
    /// Colour fields being typed into, by key.
    hex: HashMap<&'static str, String>,
    pic: Option<Pic>,
    /// The tab was shown in this run (PDSTheme plays its start sound once).
    greeted: bool,
}

impl State {
    /// The project kept from the last start, or PDSTheme's defaults.
    pub fn load(stored: Option<String>) -> State {
        let project = stored
            .and_then(|t| Project::from_json(&t).ok())
            .unwrap_or_default();
        State {
            project,
            section: 0,
            hex: HashMap::new(),
            pic: None,
            greeted: false,
        }
    }

    fn s(&self) -> &Settings {
        &self.project.settings
    }

    fn set(&mut self, key: &str, v: impl Into<Value>) {
        self.project.settings.set(key, &v.into());
    }

    /// Decode the background picture when it changed and build the blurred textures the
    /// preview draws.
    fn picture(&mut self, ctx: &egui::Context) -> Option<Picture<'_>> {
        let s = self.project.settings.clone();
        if s.bg_type != "image" || s.bg_image.is_empty() {
            return None;
        }
        if self.pic.as_ref().is_none_or(|p| p.path != s.bg_image) {
            // A photo can be large: decode it off the window's thread.
            let decoding: Decoding = Default::default();
            let (slot, path, ctx2) = (decoding.clone(), s.bg_image.clone(), ctx.clone());
            std::thread::spawn(move || {
                let img = decode_picture(Path::new(&path));
                if let Ok(mut g) = slot.lock() {
                    *g = Some(img);
                }
                ctx2.request_repaint();
            });
            self.pic = Some(Pic {
                path: s.bg_image.clone(),
                decoding,
                base: None,
                fault: None,
                back: None,
                glass: None,
            });
        }
        let pic = self.pic.as_mut()?;
        if pic.base.is_none()
            && pic.fault.is_none()
            && let Some(done) = pic.decoding.lock().ok().and_then(|mut g| g.take())
        {
            match done {
                Ok(img) => pic.base = Some(img),
                Err(f) => pic.fault = Some(f),
            }
        }
        let base = pic.base.as_ref()?;
        let texture = |blur: i64, name: &str| -> TextureHandle {
            // The preview is about half the size of a Discord window, the picture a little
            // bigger than the preview: a CSS blur of N px is about 0.6 N of its pixels.
            let sigma = blur as f32 * 0.6 * base.width().max(base.height()) as f32 / 960.0;
            let img = if blur > 0 {
                image::imageops::fast_blur(base, sigma)
            } else {
                base.clone()
            };
            let ci = egui::ColorImage::from_rgba_unmultiplied(
                [img.width() as usize, img.height() as usize],
                img.as_raw(),
            );
            ctx.load_texture(name, ci, egui::TextureOptions::LINEAR)
        };
        if pic.back.as_ref().is_none_or(|(b, _)| *b != s.image_blur) {
            pic.back = Some((s.image_blur, texture(s.image_blur, "pds-back")));
        }
        let glass_blur = s.image_blur + s.glass_blur;
        if s.glass_blur > 0 && pic.glass.as_ref().is_none_or(|(b, _)| *b != glass_blur) {
            pic.glass = Some((glass_blur, texture(glass_blur, "pds-glass")));
        }
        Some(Picture {
            back: &pic.back.as_ref()?.1,
            glass: pic
                .glass
                .as_ref()
                .filter(|_| s.glass_blur > 0)
                .map(|(_, t)| t),
        })
    }

    /// The picture is set but could not be read.
    /// Why the chosen picture is not shown, if it is not.
    fn picture_fault(&self) -> Option<PicFault> {
        let s = self.s();
        if s.bg_image.is_empty() {
            return None;
        }
        if !Path::new(&s.bg_image).is_file() {
            return Some(PicFault::Missing);
        }
        self.pic
            .as_ref()
            .filter(|p| p.path == s.bg_image)
            .and_then(|p| p.fault)
    }
}

/// A Vencord or Vesktop themes folder the CSS can be copied into.
pub struct Target {
    pub name: String,
    pub dir: PathBuf,
    pub on: bool,
}

/// The "save as a PhoeCord theme" dialog.
pub struct SaveTheme {
    /// The theme's file name in PhoeCord's themes folder, without `.toml`.
    id: String,
    /// A theme with that id was saved before and is replaced.
    replaces: bool,
    targets: Vec<Target>,
    /// Make it Phoenix's active theme (`theme.toml`).
    use_now: bool,
}

/// What an editor asks the window to do.
enum Action {
    Open,
    Save,
    Reset,
    Export,
    Copy,
    Surprise,
    PickImage,
    SaveToPhoeCord,
}

impl App {
    /// The themes tab fills `area` itself: a fixed header, the editors scrolling on the left and
    /// the preview on the right, or above the editors in a narrow window.
    pub(crate) fn themes_tab(&mut self, ui: &mut egui::Ui, area: Rect) {
        let ctx = ui.ctx().clone();
        if !self.themes.greeted {
            // PDSTheme's splash plays `startup` as the editor opens.
            self.themes.greeted = true;
            self.sounds.play(Sfx::Startup);
        }
        let side = if area.width() < 900.0 {
            theme::S5
        } else {
            theme::S7
        };
        let inner = Rect::from_min_max(
            pos2(area.left() + side, area.top() + theme::S5),
            pos2(area.right() - side, area.bottom() - theme::S5),
        );
        let inner = Rect::from_center_size(
            inner.center(),
            vec2(inner.width().min(1240.0), inner.height()),
        );
        let mut top = ui.new_child(
            egui::UiBuilder::new()
                .max_rect(inner)
                .layout(egui::Layout::top_down(egui::Align::Min)),
        );
        let mut action = None;
        // Header: the title with the tab's main actions beside it (below it when narrow), then
        // the editor switch.
        let export = self.tr.t("gui-theme-export");
        let copy = self.tr.t("gui-theme-copy");
        let surprise = self.tr.t("gui-theme-surprise");
        // A narrow window keeps its height for the editors: no subtitle.
        let roomy = inner.width() >= 640.0;
        let title = |ui: &mut egui::Ui, tr: &Tr| {
            ui.vertical(|ui| {
                widgets::h1(ui, tr.t("gui-theme-title"));
                if roomy {
                    widgets::muted(ui, tr.t("gui-theme-subtitle"));
                }
            });
        };
        let save = self.tr.t("gui-theme-save");
        let mut header_buttons = |ui: &mut egui::Ui| {
            // Right to left: the main action at the far right.
            if Button::new(&save, Kind::Primary)
                .icon(icon::FLOPPY_DISK)
                .show(ui)
                .on_hover_text(self.tr.t("gui-theme-save-tip"))
                .clicked()
            {
                action = Some(Action::SaveToPhoeCord);
            }
            if Button::new(&export, Kind::Secondary)
                .icon(icon::EXPORT)
                .show(ui)
                .clicked()
            {
                action = Some(Action::Export);
            }
            if widgets::icon_button(ui, icon::COPY, &copy, false).clicked() {
                action = Some(Action::Copy);
            }
            if widgets::icon_button(ui, icon::SHUFFLE, &surprise, false).clicked() {
                action = Some(Action::Surprise);
            }
        };
        if inner.width() >= 760.0 {
            top.horizontal(|ui| {
                title(ui, &self.tr);
                ui.with_layout(
                    egui::Layout::right_to_left(egui::Align::Center),
                    &mut header_buttons,
                );
            });
        } else {
            title(&mut top, &self.tr);
            top.add_space(theme::S3);
            top.with_layout(
                egui::Layout::left_to_right(egui::Align::Center).with_main_wrap(true),
                |ui| {
                    // Left to right here: the same order, read from the left.
                    if Button::new(&save, Kind::Primary)
                        .icon(icon::FLOPPY_DISK)
                        .show(ui)
                        .clicked()
                    {
                        action = Some(Action::SaveToPhoeCord);
                    }
                    if Button::new(&export, Kind::Secondary)
                        .icon(icon::EXPORT)
                        .show(ui)
                        .clicked()
                    {
                        action = Some(Action::Export);
                    }
                    if widgets::icon_button(ui, icon::COPY, &copy, false).clicked() {
                        action = Some(Action::Copy);
                    }
                    if widgets::icon_button(ui, icon::SHUFFLE, &surprise, false).clicked() {
                        action = Some(Action::Surprise);
                    }
                },
            );
        }
        top.add_space(theme::S4);
        let labels: Vec<String> = SECTIONS.iter().map(|k| self.tr.t(k)).collect();
        let pad = if inner.width() < 640.0 { 9.0 } else { 14.0 };
        egui::ScrollArea::horizontal()
            .id_salt("theme-sections")
            .show(&mut top, |ui| {
                if let Some(i) = widgets::tabs(
                    ui,
                    Id::new("theme-sections"),
                    &labels,
                    self.themes.section,
                    pad,
                ) {
                    self.themes.section = i;
                    // PDSTheme's `NavItem`.
                    self.sounds.play(Sfx::Nav);
                }
            });
        top.add_space(theme::S4);
        let body = Rect::from_min_max(pos2(inner.left(), top.cursor().top()), inner.max);

        // Body: editors and preview.
        let wide = body.width() >= 760.0;
        let (editor_rect, preview_rect) = if wide {
            let ew = (body.width() * 0.42).clamp(340.0, 480.0);
            (
                Rect::from_min_size(body.min, vec2(ew, body.height())),
                Rect::from_min_max(pos2(body.left() + ew + theme::S5, body.top()), body.max),
            )
        } else {
            let ph = (body.height() * 0.42).clamp(200.0, 320.0);
            (
                Rect::from_min_max(pos2(body.left(), body.top() + ph + theme::S4), body.max),
                Rect::from_min_size(body.min, vec2(body.width(), ph)),
            )
        };

        let words = Words {
            today: self.tr.t("gui-theme-preview-today"),
            placeholder: self.tr.t("gui-theme-preview-placeholder"),
            members: self.tr.t("gui-theme-preview-members"),
            send: self.tr.t("gui-theme-preview-send"),
            channels: self.tr.t("gui-theme-preview-channels"),
            online: self.tr.t("gui-theme-preview-online"),
            messages: [
                self.tr.t("gui-theme-preview-msg1"),
                self.tr.t("gui-theme-preview-msg2"),
                self.tr.t("gui-theme-preview-msg3"),
            ],
        };
        let settings = self.themes.project.settings.clone();
        let pic = self.themes.picture(&ctx);
        theme_preview::show(ui, preview_rect, &settings, pic, &words);
        ui.interact(preview_rect, Id::new("theme-preview"), Sense::hover())
            .on_hover_text(self.tr.t("gui-theme-preview-note"));

        let mut ed = ui.new_child(
            egui::UiBuilder::new()
                .max_rect(editor_rect)
                .layout(egui::Layout::top_down(egui::Align::Min)),
        );
        ed.set_clip_rect(editor_rect.expand2(vec2(4.0, 0.0)));
        egui::ScrollArea::vertical()
            .id_salt(("theme-editor", self.themes.section))
            .auto_shrink([false, false])
            .show(&mut ed, |ui| {
                ui.set_width(editor_rect.width() - 12.0);
                let (tr, st) = (&self.tr, &mut self.themes);
                let a = match st.section {
                    0 => general(ui, tr, st),
                    1 => typography(ui, tr, st),
                    2 => colours(ui, tr, st),
                    3 => background(ui, tr, st),
                    4 => shapes(ui, tr, st),
                    _ => effects(ui, tr, st),
                };
                if a.is_some() {
                    action = a;
                }
                ui.add_space(theme::S5);
            });

        if let Some(a) = action {
            self.theme_action(&ctx, a);
        }
    }

    fn theme_action(&mut self, ctx: &egui::Context, a: Action) {
        match a {
            Action::SaveToPhoeCord => {
                let d = self.save_theme_state();
                self.open_dialog(Dialog::SaveTheme(Box::new(d)));
            }
            Action::Surprise => {
                presets::randomize(&mut self.themes.project.settings, &mut presets::clock_rng());
                self.themes.hex.clear();
                // PDSTheme's `randomizeTheme`.
                self.sounds.play(Sfx::Magic);
            }
            Action::Reset => self.open_dialog(Dialog::ResetTheme),
            Action::Copy => {
                ctx.copy_text(cssgen::build_css(self.themes.s()));
                self.sounds.play(Sfx::Success);
                let t = self.tr.t("gui-theme-copied");
                self.toast(ctx, t, Tone::Ok);
            }
            Action::Export => {
                // PDSTheme: `click` for the export button, then `success` or `error` for the
                // saved file.
                self.sounds.play(Sfx::Click);
                let Some(mut path) = rfd::FileDialog::new()
                    .set_title(self.tr.t("gui-theme-export"))
                    .set_file_name(model::suggested_css_name(self.themes.s()))
                    .add_filter("CSS", &["css"])
                    .save_file()
                else {
                    return;
                };
                if !path.to_string_lossy().to_lowercase().ends_with(".css") {
                    path.as_mut_os_string().push(".css");
                }
                let res = std::fs::write(&path, cssgen::build_css(self.themes.s()));
                self.sounds.play(if res.is_ok() {
                    Sfx::Success
                } else {
                    Sfx::Error
                });
                self.theme_saved(ctx, res, "gui-theme-exported");
            }
            Action::Save => {
                let Some(mut path) = rfd::FileDialog::new()
                    .set_title(self.tr.t("gui-theme-project-save"))
                    .set_file_name(model::suggested_project_name(self.themes.s()))
                    .add_filter(self.tr.t("gui-theme-project-filter"), &["json"])
                    .save_file()
                else {
                    return;
                };
                // PDSTheme's rule: a name not ending in `.json` gets `.pds.json`.
                if !path.to_string_lossy().to_lowercase().ends_with(".json") {
                    path.as_mut_os_string().push(".pds.json");
                }
                let res = std::fs::write(&path, self.themes.project.to_json());
                self.theme_saved(ctx, res, "gui-theme-project-saved");
            }
            Action::Open => {
                let Some(path) = rfd::FileDialog::new()
                    .set_title(self.tr.t("gui-theme-project-open"))
                    .add_filter(self.tr.t("gui-theme-project-filter"), &["json"])
                    .pick_file()
                else {
                    return;
                };
                let loaded = std::fs::read_to_string(&path)
                    .map_err(|e| e.to_string())
                    .and_then(|t| {
                        Project::from_json_over(&t, self.themes.s().clone())
                            .map_err(|e| e.to_string())
                    });
                match loaded {
                    Ok(p) => {
                        self.themes.project = p;
                        self.themes.hex.clear();
                        let t = self.tr.t("gui-theme-project-loaded");
                        self.toast(ctx, t, Tone::Ok);
                    }
                    Err(e) => {
                        let t = self.tr.f("gui-theme-project-open-failed", &[("error", &e)]);
                        self.toast(ctx, t, Tone::Danger);
                    }
                }
            }
            Action::PickImage => {
                if let Some(path) = rfd::FileDialog::new()
                    .set_title(self.tr.t("gui-theme-bg-pick"))
                    .add_filter(
                        self.tr.t("gui-theme-bg-filter"),
                        &["png", "jpg", "jpeg", "webp", "bmp", "gif"],
                    )
                    .pick_file()
                {
                    // `setImageFromUrl`: the picture and the image mode together.
                    let p = path.to_string_lossy().into_owned();
                    self.themes.set("bgImage", p);
                    self.themes.set("bgType", "image");
                }
            }
        }
    }

    fn theme_saved(&mut self, ctx: &egui::Context, res: std::io::Result<()>, ok: &str) {
        match res {
            Ok(()) => {
                let t = self.tr.t(ok);
                self.toast(ctx, t, Tone::Ok);
            }
            Err(e) => {
                let t = self
                    .tr
                    .f("gui-theme-save-failed", &[("error", &e.to_string())]);
                self.toast(ctx, t, Tone::Danger);
            }
        }
    }

    /// PhoeCord's themes folder, `<data>/themes` (the one the Phoenix themes picker lists).
    fn themes_dir(&self) -> PathBuf {
        self.backend.mode.paths().data.join("themes")
    }

    /// The Vencord and Vesktop installs on this machine whose themes folder can take the CSS:
    /// their own folders under the user's config folder (inside the sandbox on a dry run).
    fn css_targets(&self) -> Vec<Target> {
        let (config, home) = match &self.backend.mode.sandbox {
            Some(s) => (Some(s.join("config")), Some(s.join("home"))),
            None => (dirs::config_dir(), dirs::home_dir()),
        };
        let mut apps: Vec<(&str, PathBuf)> = Vec::new();
        if let Some(c) = &config {
            apps.push(("Vencord", c.join("Vencord")));
            apps.push(("Vesktop", c.join("vesktop")));
        }
        if cfg!(target_os = "linux")
            && let Some(h) = &home
        {
            apps.push((
                "Vesktop (Flatpak)",
                h.join(".var/app/dev.vencord.Vesktop/config/vesktop"),
            ));
        }
        apps.into_iter()
            .filter(|(_, dir)| dir.is_dir())
            .map(|(name, dir)| Target {
                name: name.to_string(),
                dir: dir.join("themes"),
                on: true,
            })
            .collect()
    }

    fn save_theme_state(&self) -> SaveTheme {
        let name = phoecord::theme_name(self.themes.s());
        let id = phoecord_loader::ui::themes::id_for(&name);
        SaveTheme {
            replaces: self.themes_dir().join(format!("{id}.toml")).exists(),
            id,
            targets: self.css_targets(),
            use_now: true,
        }
    }

    /// "Save as a PhoeCord theme"; false when it should close.
    pub(crate) fn save_theme_dialog(&mut self, ui: &mut egui::Ui, d: &mut SaveTheme) -> bool {
        widgets::title(ui, self.tr.t("gui-theme-save-title"));
        ui.add_space(theme::S2);
        widgets::muted(ui, self.tr.f("gui-theme-save-body", &[("id", &d.id)]));
        if d.replaces {
            ui.add_space(theme::S1);
            widgets::caption(ui, self.tr.t("gui-theme-save-replaces"));
        }
        ui.add_space(theme::S4);
        let use_now = self.tr.t("gui-theme-save-use-now");
        ui.horizontal(|ui| {
            if widgets::switch(ui, d.use_now, &use_now).clicked() {
                d.use_now = !d.use_now;
            }
            ui.add_space(theme::S2);
            widgets::text(ui, &use_now, theme::medium(theme::T_BODY), color::TEXT);
        });
        ui.add_space(theme::S3);
        if d.targets.is_empty() {
            widgets::caption(ui, self.tr.t("gui-theme-save-no-vencord"));
        } else {
            label(ui, &self.tr.t("gui-theme-save-copy-to"));
            ui.add_space(theme::S1);
            for t in &mut d.targets {
                ui.horizontal(|ui| {
                    if widgets::switch(ui, t.on, &t.name).clicked() {
                        t.on = !t.on;
                    }
                    ui.add_space(theme::S2);
                    ui.vertical(|ui| {
                        widgets::text(ui, &t.name, theme::medium(theme::T_BODY), color::TEXT);
                        widgets::caption(ui, t.dir.display().to_string());
                    });
                });
                ui.add_space(theme::S1);
            }
        }
        let gaps = phoecord::electron_only(self.themes.s());
        if !gaps.is_empty() {
            ui.add_space(theme::S3);
            label(ui, &self.tr.t("gui-theme-gaps"));
            ui.add_space(theme::S1);
            for g in gaps {
                widgets::caption(ui, format!("• {}", self.tr.t(g.key())));
            }
        }
        ui.add_space(theme::S5);
        let save = self.tr.t("gui-theme-save-confirm");
        let cancel = self.tr.t("gui-cancel");
        match button_row(
            ui,
            vec![
                Button::new(&save, Kind::Primary).icon(icon::FLOPPY_DISK),
                Button::new(&cancel, Kind::Ghost),
            ],
        ) {
            Some(0) => {
                let ctx = ui.ctx().clone();
                match self.save_theme(d) {
                    Ok(id) => {
                        let copies = d.targets.iter().filter(|t| t.on).count().to_string();
                        let t = self
                            .tr
                            .f("gui-theme-saved", &[("id", &id), ("copies", &copies)]);
                        self.toast(&ctx, t, Tone::Ok);
                    }
                    Err(e) => {
                        let t = self.tr.f("gui-theme-save-failed", &[("error", &e)]);
                        self.toast(&ctx, t, Tone::Danger);
                    }
                }
                false
            }
            Some(1) => false,
            _ => true,
        }
    }

    fn save_theme(&self, d: &SaveTheme) -> Result<String, String> {
        let active = d
            .use_now
            .then(|| phoecord_loader::theme::user_theme_path(&self.backend.mode.paths().config));
        let dirs: Vec<&Path> = d
            .targets
            .iter()
            .filter(|t| t.on)
            .map(|t| t.dir.as_path())
            .collect();
        write_theme(
            self.themes.s(),
            &self.themes_dir(),
            &dirs,
            active.as_deref(),
        )
    }

    /// The "reset the theme" confirmation; false when it should close.
    pub(crate) fn reset_theme_dialog(&mut self, ui: &mut egui::Ui) -> bool {
        widgets::title(ui, self.tr.t("gui-theme-reset-title"));
        ui.add_space(theme::S2);
        widgets::muted(ui, self.tr.t("gui-theme-reset-body"));
        ui.add_space(theme::S5);
        let reset = self.tr.t("gui-theme-reset-confirm");
        let cancel = self.tr.t("gui-cancel");
        match button_row(
            ui,
            vec![
                Button::new(&reset, Kind::Primary).icon(icon::ARROW_COUNTER_CLOCKWISE),
                Button::new(&cancel, Kind::Ghost),
            ],
        ) {
            Some(0) => {
                // PDSTheme's `reset`: every setting back to its default; fields this version
                // does not know stay.
                self.themes.project.settings = Settings::default();
                self.themes.hex.clear();
                self.sounds.play(Sfx::Success);
                let t = self.tr.t("gui-theme-reset-done");
                let ctx = ui.ctx().clone();
                self.toast(&ctx, t, Tone::Neutral);
                false
            }
            Some(1) => false,
            _ => true,
        }
    }
}

/// Write `s` as a PhoeCord theme: `<id>.toml` and `<id>.css` in the themes folder `dir`, the CSS
/// into each of `css_dirs` (Vencord / Vesktop), and the theme made Phoenix's active one at
/// `active` (`theme.toml`) when given. Returns the id.
fn write_theme(
    s: &Settings,
    dir: &Path,
    css_dirs: &[&Path],
    active: Option<&Path>,
) -> Result<String, String> {
    use phoecord_loader::ui::themes;
    // A first save creates the folder: put the shipped themes in it first, or the loader, which
    // seeds only a missing folder, would never add them.
    themes::seed(dir).map_err(|e| e.to_string())?;
    let id = themes::save(dir, &phoecord::theme_name(s), &phoecord::phoenix_toml(s))
        .map_err(|e| e.to_string())?;
    let css = cssgen::build_css(s);
    std::fs::write(dir.join(format!("{id}.css")), &css).map_err(|e| e.to_string())?;
    for d in css_dirs {
        std::fs::create_dir_all(d)
            .and_then(|()| std::fs::write(d.join(format!("{id}.css")), &css))
            .map_err(|e| format!("{}: {e}", d.display()))?;
    }
    if let Some(active) = active {
        themes::select(dir, &id, active).map_err(|e| e.to_string())?;
    }
    Ok(id)
}

// ---------------------------------------------------------------------------------------------
// Building blocks
// ---------------------------------------------------------------------------------------------

/// A group of controls: a title and a hint, with a hairline above all but the first.
fn group(
    ui: &mut egui::Ui,
    first: bool,
    title: &str,
    hint: &str,
    body: impl FnOnce(&mut egui::Ui),
) {
    if !first {
        ui.add_space(theme::S3);
        let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 1.0), Sense::hover());
        ui.painter().rect_filled(r, 0.0, color::LINE);
        ui.add_space(theme::S4);
    }
    widgets::text(ui, title, theme::semibold(theme::T_BODY), color::TEXT);
    widgets::caption(ui, hint);
    ui.add_space(theme::S3);
    body(ui);
}

fn label(ui: &mut egui::Ui, text: &str) {
    widgets::text(ui, text, theme::medium(theme::T_CAPTION), color::MUTED);
}

/// A labelled slider over a whole-number setting; `step` and the range are PDSTheme's.
fn slider(
    ui: &mut egui::Ui,
    st: &mut State,
    key: &str,
    text: &str,
    range: std::ops::RangeInclusive<f64>,
    step: f64,
    unit: &str,
) {
    let current = match st.s().get(key) {
        Some(model::Val::Int(i)) => i as f64,
        Some(model::Val::Float(f)) => f,
        _ => return,
    };
    let mut v = current;
    label(ui, text);
    ui.spacing_mut().slider_width = (ui.available_width() - 96.0).max(120.0);
    let resp = ui.add(
        egui::Slider::new(&mut v, range)
            .trailing_fill(true)
            .step_by(step)
            .suffix(unit)
            .fixed_decimals(if step < 1.0 { 1 } else { 0 }),
    );
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Slider, true, text));
    if v != current {
        st.set(key, v);
    }
    ui.add_space(theme::S2);
}

/// One of a choice setting's values, as segmented tabs.
fn choice(
    ui: &mut egui::Ui,
    tr: &Tr,
    st: &mut State,
    key: &str,
    text: &str,
    opts: &[(&str, &str)],
) {
    label(ui, text);
    let cur = match st.s().get(key) {
        Some(model::Val::Str(v)) => v,
        _ => return,
    };
    let labels: Vec<String> = opts.iter().map(|(_, k)| tr.t(k)).collect();
    let sel = opts.iter().position(|(v, _)| *v == cur).unwrap_or(0);
    if let Some(i) = widgets::tabs(ui, Id::new(("theme-choice", key)), &labels, sel, 12.0) {
        st.set(key, opts[i].0);
    }
    ui.add_space(theme::S3);
}

fn toggle(ui: &mut egui::Ui, st: &mut State, key: &str, text: &str, hint: &str) {
    let on = matches!(st.s().get(key), Some(model::Val::Bool(true)));
    ui.horizontal(|ui| {
        if widgets::switch(ui, on, text).clicked() {
            st.set(key, !on);
        }
        ui.add_space(theme::S2);
        ui.vertical(|ui| {
            widgets::text(ui, text, theme::medium(theme::T_BODY), color::TEXT);
            if !hint.is_empty() {
                widgets::caption(ui, hint);
            }
        });
    });
    ui.add_space(theme::S3);
}

/// A colour setting: a swatch with egui's picker and the hex value, typed or pasted.
fn colour(ui: &mut egui::Ui, st: &mut State, key: &'static str, text: &str) {
    let cur = match st.s().get(key) {
        Some(model::Val::Str(v)) => v,
        _ => return,
    };
    ui.horizontal(|ui| {
        // The name first, at a fixed width so the swatches line up.
        let lw = (ui.available_width() - 150.0).clamp(80.0, 200.0);
        let (lr, _) = ui.allocate_exact_size(vec2(lw, 28.0), Sense::hover());
        let g = ui.painter().layout(
            text.to_string(),
            theme::regular(theme::T_BODY),
            color::TEXT,
            lw,
        );
        ui.painter().galley(
            pos2(lr.left(), lr.center().y - g.size().y / 2.0),
            g,
            color::TEXT,
        );
        let (r, g, b) = crate::pds::color::hex_to_rgb(&cur);
        let mut rgb = [r, g, b];
        let resp = egui::color_picker::color_edit_button_srgb(ui, &mut rgb);
        resp.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::ColorButton, true, text));
        // An edge, so a dark colour still reads against the window.
        ui.painter().rect_stroke(
            resp.rect,
            theme::radius(4),
            theme::stroke(1.0, color::LINE_STRONG),
            StrokeKind::Inside,
        );
        if rgb != [r, g, b] {
            st.set(key, format!("#{:02x}{:02x}{:02x}", rgb[0], rgb[1], rgb[2]));
            st.hex.remove(key);
        }
        let buf = st.hex.entry(key).or_insert_with(|| cur.clone());
        let edit = ui.add(
            egui::TextEdit::singleline(buf)
                .font(egui::FontId::monospace(theme::T_BODY))
                .desired_width(84.0)
                .margin(egui::Margin::symmetric(8, 5)),
        );
        if edit.lost_focus() {
            let typed = buf.clone();
            st.set(key, typed);
            st.hex.remove(key);
        } else if !edit.has_focus() && *buf != cur {
            *buf = cur.clone();
        }
    });
    ui.add_space(theme::S1);
}

fn text_field(ui: &mut egui::Ui, value: &mut String, text: &str, hint: &str) {
    widgets::field(ui, text, value, hint);
    ui.add_space(theme::S2);
}

fn font_select(ui: &mut egui::Ui, st: &mut State, key: &str, text: &str) {
    label(ui, text);
    let cur = match st.s().get(key) {
        Some(model::Val::Str(v)) => v,
        _ => return,
    };
    let mut picked = None;
    egui::ComboBox::from_id_salt(("theme-font", key))
        .selected_text(&cur)
        .width(ui.available_width().min(320.0))
        .show_ui(ui, |ui| {
            for f in FONT_FAMILIES {
                if ui.selectable_label(cur == *f, *f).clicked() {
                    picked = Some(*f);
                }
            }
        });
    if let Some(f) = picked {
        st.set(key, f);
    }
    ui.add_space(theme::S2);
}

// ---------------------------------------------------------------------------------------------
// The six editors
// ---------------------------------------------------------------------------------------------

fn general(ui: &mut egui::Ui, tr: &Tr, st: &mut State) -> Option<Action> {
    let mut action = None;
    group(
        ui,
        true,
        &tr.t("gui-theme-identity"),
        &tr.t("gui-theme-identity-hint"),
        |ui| {
            let s = &mut st.project.settings;
            text_field(
                ui,
                &mut s.theme_name,
                &tr.t("gui-theme-name"),
                "Midnight Tide",
            );
            text_field(
                ui,
                &mut s.theme_version,
                &tr.t("gui-theme-version"),
                "1.0.0",
            );
            text_field(
                ui,
                &mut s.theme_description,
                &tr.t("gui-theme-description"),
                &tr.t("gui-theme-description-ph"),
            );
            text_field(
                ui,
                &mut s.theme_author,
                &tr.t("gui-theme-author"),
                &tr.t("gui-theme-author-ph"),
            );
        },
    );
    group(
        ui,
        false,
        &tr.t("gui-theme-presets"),
        &tr.t("gui-theme-presets-hint"),
        |ui| {
            let cols = if ui.available_width() >= 420.0 { 2 } else { 1 };
            let gap = theme::S2;
            let w = (ui.available_width() - gap * (cols as f32 - 1.0)) / cols as f32;
            for row in presets::PRESETS.chunks(cols) {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = gap;
                    for p in row {
                        if preset_tile(ui, tr, st.s(), p, w).clicked() {
                            p.apply(&mut st.project.settings);
                            st.hex.clear();
                        }
                    }
                });
                ui.add_space(gap - ui.spacing().item_spacing.y);
            }
            ui.add_space(theme::S2);
            let surprise = tr.t("gui-theme-surprise");
            if Button::new(&surprise, Kind::Secondary)
                .icon(icon::SHUFFLE)
                .show(ui)
                .on_hover_text(tr.t("gui-theme-surprise-tip"))
                .clicked()
            {
                action = Some(Action::Surprise);
            }
        },
    );
    group(
        ui,
        false,
        &tr.t("gui-theme-project"),
        &tr.t("gui-theme-project-hint"),
        |ui| {
            let open = tr.t("gui-theme-project-open");
            let save = tr.t("gui-theme-project-save");
            let reset = tr.t("gui-theme-reset");
            match button_row(
                ui,
                vec![
                    Button::new(&open, Kind::Secondary).icon(icon::FOLDER_OPEN),
                    Button::new(&save, Kind::Secondary).icon(icon::FLOPPY_DISK),
                    Button::new(&reset, Kind::Danger).icon(icon::ARROW_COUNTER_CLOCKWISE),
                ],
            ) {
                Some(0) => action = Some(Action::Open),
                Some(1) => action = Some(Action::Save),
                Some(2) => action = Some(Action::Reset),
                _ => {}
            }
        },
    );
    group(
        ui,
        false,
        &tr.t("gui-theme-phoenix"),
        &tr.t("gui-theme-phoenix-hint"),
        |ui| {
            label(ui, &tr.t("gui-theme-gaps"));
            ui.add_space(theme::S1);
            for g in phoecord::electron_only(st.s()) {
                widgets::text(
                    ui,
                    format!("•  {}", tr.t(g.key())),
                    theme::regular(theme::T_BODY),
                    color::TEXT,
                );
            }
        },
    );
    action
}

/// A preset: its name and four dots of its palette; selected when the editor holds its colours.
fn preset_tile(
    ui: &mut egui::Ui,
    tr: &Tr,
    s: &Settings,
    p: &presets::Preset,
    w: f32,
) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(vec2(w, 52.0), Sense::click());
    let name = tr.t(&format!("gui-theme-preset-{}", p.key));
    resp.widget_info(|| egui::WidgetInfo::selected(egui::WidgetType::Button, true, false, &name));
    let on = s.accent == p.accent && s.bg_primary == p.bg_primary;
    let hover = crate::motion::tween(
        ui.ctx(),
        resp.id.with("h"),
        resp.hovered() as u8 as f32,
        crate::motion::dur::HOVER,
        crate::motion::out_cubic,
    );
    let painter = ui.painter();
    let fill = if on {
        color::SELECTED
    } else {
        theme::lerp_color(color::SURFACE, color::RAISED, hover)
    };
    let edge = if on { color::ROSE } else { color::LINE };
    painter.rect(
        rect,
        theme::radius(theme::R_TILE),
        fill,
        theme::stroke(1.0, edge),
        StrokeKind::Inside,
    );
    let mut x = rect.left() + 14.0;
    for (i, hex) in [p.accent, p.bg_primary, p.bg_secondary, p.text_color]
        .iter()
        .enumerate()
    {
        let c = theme_preview::col(hex, 1.0);
        let r = if i == 0 { 9.0 } else { 7.0 };
        painter.circle(
            pos2(x + r, rect.center().y),
            r,
            c,
            theme::stroke(1.0, color::LINE_STRONG),
        );
        x += r * 2.0 - 3.0;
    }
    painter.text(
        pos2(x + 14.0, rect.center().y),
        egui::Align2::LEFT_CENTER,
        &name,
        theme::medium(theme::T_BODY),
        color::TEXT,
    );
    widgets::focus_ring(ui, &resp, rect, theme::R_TILE);
    resp
}

fn typography(ui: &mut egui::Ui, tr: &Tr, st: &mut State) -> Option<Action> {
    group(
        ui,
        true,
        &tr.t("gui-theme-fonts"),
        &tr.t("gui-theme-fonts-hint"),
        |ui| {
            font_select(ui, st, "fontFamily", &tr.t("gui-theme-font-ui"));
            font_select(ui, st, "codeFont", &tr.t("gui-theme-font-code"));
            widgets::caption(ui, tr.t("gui-theme-font-note"));
        },
    );
    group(
        ui,
        false,
        &tr.t("gui-theme-size"),
        &tr.t("gui-theme-size-hint"),
        |ui| {
            // PDSTheme's sliders are narrower than the ranges a file may hold.
            slider(
                ui,
                st,
                "baseSize",
                &tr.t("gui-theme-base-size"),
                12.0..=20.0,
                1.0,
                " px",
            );
            slider(
                ui,
                st,
                "messageSize",
                &tr.t("gui-theme-message-size"),
                12.0..=22.0,
                1.0,
                " px",
            );
            slider(
                ui,
                st,
                "letterSpacing",
                &tr.t("gui-theme-letter-spacing"),
                -0.5..=1.5,
                0.1,
                " px",
            );
            label(ui, &tr.t("gui-theme-weight"));
            let cur = st.s().font_weight;
            let mut picked = None;
            let name = |w: i64| {
                WEIGHTS
                    .iter()
                    .find(|(v, _)| *v == w)
                    .map(|(_, k)| tr.t(k))
                    .unwrap_or_else(|| w.to_string())
            };
            egui::ComboBox::from_id_salt("theme-weight")
                .selected_text(name(cur))
                .width(ui.available_width().min(320.0))
                .show_ui(ui, |ui| {
                    for (v, k) in WEIGHTS {
                        if ui.selectable_label(cur == v, tr.t(k)).clicked() {
                            picked = Some(v);
                        }
                    }
                });
            if let Some(v) = picked {
                st.set("fontWeight", v);
            }
        },
    );
    None
}

fn colours(ui: &mut egui::Ui, tr: &Tr, st: &mut State) -> Option<Action> {
    group(
        ui,
        true,
        &tr.t("gui-theme-accent"),
        &tr.t("gui-theme-accent-hint"),
        |ui| {
            colour(ui, st, "accent", &tr.t("gui-theme-accent-color"));
            ui.add_space(theme::S2);
            ui.horizontal_wrapped(|ui| {
                for hex in SWATCHES {
                    let (r, resp) = ui.allocate_exact_size(vec2(26.0, 26.0), Sense::click());
                    resp.widget_info(|| {
                        egui::WidgetInfo::labeled(egui::WidgetType::Button, true, hex)
                    });
                    let on = st.s().accent == hex;
                    let p = ui.painter();
                    p.circle_filled(r.center(), 11.0, theme_preview::col(hex, 1.0));
                    if on || resp.hovered() {
                        p.circle_stroke(
                            r.center(),
                            12.5,
                            theme::stroke(1.5, if on { color::TEXT } else { color::MUTED }),
                        );
                    }
                    widgets::focus_ring(ui, &resp, r, 13);
                    if resp.clicked() {
                        st.set("accent", hex);
                        st.hex.remove("accent");
                    }
                }
            });
            widgets::caption(ui, tr.t("gui-theme-accent-tip"));
        },
    );
    group(
        ui,
        false,
        &tr.t("gui-theme-surfaces"),
        &tr.t("gui-theme-surfaces-hint"),
        |ui| {
            colour(ui, st, "bgPrimary", &tr.t("gui-theme-bg-primary"));
            colour(ui, st, "bgSecondary", &tr.t("gui-theme-bg-secondary"));
            colour(ui, st, "bgTertiary", &tr.t("gui-theme-bg-tertiary"));
            colour(ui, st, "textColor", &tr.t("gui-theme-text"));
            colour(ui, st, "mutedColor", &tr.t("gui-theme-muted"));
            ui.add_space(theme::S3);
            slider(
                ui,
                st,
                "surfaceOpacity",
                &tr.t("gui-theme-opacity"),
                35.0..=100.0,
                1.0,
                " %",
            );
            widgets::caption(ui, tr.t("gui-theme-opacity-hint"));
        },
    );
    None
}

fn background(ui: &mut egui::Ui, tr: &Tr, st: &mut State) -> Option<Action> {
    let mut action = None;
    group(
        ui,
        true,
        &tr.t("gui-theme-bg-type"),
        &tr.t("gui-theme-bg-type-hint"),
        |ui| {
            choice(
                ui,
                tr,
                st,
                "bgType",
                "",
                &[
                    ("solid", "gui-theme-bg-solid"),
                    ("gradient", "gui-theme-bg-gradient"),
                    ("image", "gui-theme-bg-image"),
                ],
            );
        },
    );
    match st.s().bg_type.as_str() {
        "solid" => group(
            ui,
            false,
            &tr.t("gui-theme-bg-solid-title"),
            &tr.t("gui-theme-bg-solid-hint"),
            |ui| colour(ui, st, "bgColor", &tr.t("gui-theme-bg-color")),
        ),
        "gradient" => group(
            ui,
            false,
            &tr.t("gui-theme-bg-gradient-title"),
            &tr.t("gui-theme-bg-gradient-hint"),
            |ui| {
                colour(ui, st, "gradColor1", &tr.t("gui-theme-bg-color1"));
                colour(ui, st, "gradColor2", &tr.t("gui-theme-bg-color2"));
                ui.add_space(theme::S2);
                slider(
                    ui,
                    st,
                    "gradAngle",
                    &tr.t("gui-theme-bg-angle"),
                    0.0..=360.0,
                    1.0,
                    "°",
                );
            },
        ),
        _ => group(
            ui,
            false,
            &tr.t("gui-theme-bg-image-title"),
            &tr.t("gui-theme-bg-image-hint"),
            |ui| {
                let path = st.s().bg_image.clone();
                let name = if path.is_empty() {
                    tr.t("gui-theme-bg-none")
                } else {
                    Path::new(&path)
                        .file_name()
                        .map(|n| n.to_string_lossy().into_owned())
                        .unwrap_or(path.clone())
                };
                widgets::text(ui, name, theme::medium(theme::T_BODY), color::TEXT);
                if let Some(fault) = st.picture_fault() {
                    let key = match fault {
                        PicFault::Missing => "gui-theme-bg-missing",
                        PicFault::Undecodable => "gui-theme-bg-unreadable",
                    };
                    widgets::pill(ui, Id::new("theme-bg-broken"), &tr.t(key), Tone::Warn);
                }
                ui.add_space(theme::S2);
                let pick = tr.t("gui-theme-bg-pick");
                let remove = tr.t("gui-theme-bg-remove");
                match button_row(
                    ui,
                    vec![
                        Button::new(&pick, Kind::Secondary).icon(icon::IMAGE),
                        Button::new(&remove, Kind::Ghost).enabled(!path.is_empty()),
                    ],
                ) {
                    Some(0) => action = Some(Action::PickImage),
                    // `clearImage`.
                    Some(1) => st.set("bgImage", ""),
                    _ => {}
                }
                ui.add_space(theme::S3);
                slider(
                    ui,
                    st,
                    "imageBlur",
                    &tr.t("gui-theme-bg-blur"),
                    0.0..=40.0,
                    1.0,
                    " px",
                );
                slider(
                    ui,
                    st,
                    "imageBrightness",
                    &tr.t("gui-theme-bg-brightness"),
                    20.0..=120.0,
                    1.0,
                    " %",
                );
                choice(
                    ui,
                    tr,
                    st,
                    "imageFit",
                    &tr.t("gui-theme-bg-fit"),
                    &[
                        ("cover", "gui-theme-bg-fit-cover"),
                        ("contain", "gui-theme-bg-fit-contain"),
                        ("stretch", "gui-theme-bg-fit-stretch"),
                    ],
                );
                toggle(
                    ui,
                    st,
                    "embedImage",
                    &tr.t("gui-theme-bg-embed"),
                    &tr.t("gui-theme-bg-embed-hint"),
                );
                widgets::caption(ui, tr.t("gui-theme-bg-note"));
            },
        ),
    }
    action
}

fn shapes(ui: &mut egui::Ui, tr: &Tr, st: &mut State) -> Option<Action> {
    group(
        ui,
        true,
        &tr.t("gui-theme-radius-title"),
        &tr.t("gui-theme-radius-hint"),
        |ui| {
            slider(
                ui,
                st,
                "radius",
                &tr.t("gui-theme-radius"),
                0.0..=28.0,
                1.0,
                " px",
            );
            widgets::caption(ui, tr.t("gui-theme-radius-note"));
        },
    );
    group(
        ui,
        false,
        &tr.t("gui-theme-buttons"),
        &tr.t("gui-theme-buttons-hint"),
        |ui| {
            choice(
                ui,
                tr,
                st,
                "buttonStyle",
                &tr.t("gui-theme-button-style"),
                &[
                    ("filled", "gui-theme-shape-filled"),
                    ("soft", "gui-theme-shape-soft"),
                    ("outline", "gui-theme-shape-outline"),
                    ("glass", "gui-theme-shape-glass"),
                ],
            )
        },
    );
    group(
        ui,
        false,
        &tr.t("gui-theme-avatars"),
        &tr.t("gui-theme-avatars-hint"),
        |ui| {
            choice(
                ui,
                tr,
                st,
                "avatarShape",
                &tr.t("gui-theme-avatar-shape"),
                &[
                    ("circle", "gui-theme-shape-circle"),
                    ("squircle", "gui-theme-shape-squircle"),
                    ("square", "gui-theme-shape-square"),
                ],
            )
        },
    );
    group(
        ui,
        false,
        &tr.t("gui-theme-messages"),
        &tr.t("gui-theme-messages-hint"),
        |ui| {
            choice(
                ui,
                tr,
                st,
                "messageStyle",
                &tr.t("gui-theme-message-style"),
                &[
                    ("flat", "gui-theme-shape-flat"),
                    ("bubble", "gui-theme-shape-bubble"),
                ],
            )
        },
    );
    group(
        ui,
        false,
        &tr.t("gui-theme-scrollbars"),
        &tr.t("gui-theme-scrollbars-hint"),
        |ui| {
            choice(
                ui,
                tr,
                st,
                "scrollbarStyle",
                &tr.t("gui-theme-scrollbar"),
                &[
                    ("accent", "gui-theme-scroll-accent"),
                    ("minimal", "gui-theme-scroll-minimal"),
                    ("hidden", "gui-theme-scroll-hidden"),
                ],
            )
        },
    );
    None
}

fn effects(ui: &mut egui::Ui, tr: &Tr, st: &mut State) -> Option<Action> {
    group(
        ui,
        true,
        &tr.t("gui-theme-glass"),
        &tr.t("gui-theme-glass-hint"),
        |ui| {
            slider(
                ui,
                st,
                "glassBlur",
                &tr.t("gui-theme-glass-blur"),
                0.0..=30.0,
                1.0,
                " px",
            );
            widgets::caption(ui, tr.t("gui-theme-glass-note"));
        },
    );
    group(
        ui,
        false,
        &tr.t("gui-theme-motion"),
        &tr.t("gui-theme-motion-hint"),
        |ui| {
            toggle(
                ui,
                st,
                "hoverAnimations",
                &tr.t("gui-theme-hover"),
                &tr.t("gui-theme-hover-hint"),
            );
            choice(
                ui,
                tr,
                st,
                "animationSpeed",
                &tr.t("gui-theme-speed"),
                &[
                    ("fast", "gui-theme-speed-fast"),
                    ("normal", "gui-theme-speed-normal"),
                    ("slow", "gui-theme-speed-slow"),
                ],
            );
            toggle(
                ui,
                st,
                "accentGlow",
                &tr.t("gui-theme-glow"),
                &tr.t("gui-theme-glow-hint"),
            );
        },
    );
    group(
        ui,
        false,
        &tr.t("gui-theme-css"),
        &tr.t("gui-theme-css-hint"),
        |ui| {
            let resp = ui.add(
                egui::TextEdit::multiline(&mut st.project.settings.custom_css)
                    .font(egui::FontId::monospace(theme::T_CAPTION + 0.5))
                    .hint_text(egui::RichText::new(tr.t("gui-theme-css-ph")).color(color::FAINT))
                    .desired_rows(8)
                    .desired_width(ui.available_width())
                    .margin(egui::Margin::symmetric(12, 10))
                    .code_editor(),
            );
            resp.widget_info(|| {
                egui::WidgetInfo::labeled(egui::WidgetType::TextEdit, true, tr.t("gui-theme-css"))
            });
            ui.add_space(theme::S1);
            widgets::caption(ui, tr.t("gui-theme-css-note"));
        },
    );
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture(name: &str) -> std::path::PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/pds")
            .join(name)
    }

    #[test]
    fn every_picture_the_picker_offers_decodes() {
        // bg.webp (cwebp, lossless) and bg.bmp (sips) are bg.png written by other tools.
        let png = decode_picture(&fixture("bg.png")).unwrap();
        for name in ["bg.webp", "bg.bmp"] {
            let img = decode_picture(&fixture(name)).unwrap_or_else(|e| panic!("{name}: {e:?}"));
            assert_eq!(img.dimensions(), png.dimensions(), "{name}");
            assert_eq!(img.as_raw(), png.as_raw(), "{name}");
        }
    }

    #[test]
    fn a_missing_file_and_a_broken_one_are_told_apart() {
        assert_eq!(
            decode_picture(&fixture("no-such.png")).unwrap_err(),
            PicFault::Missing
        );
        let dir = tempfile::tempdir().unwrap();
        let bad = dir.path().join("bad.webp");
        std::fs::write(&bad, b"RIFF\0\0\0\0WEBPnot a picture").unwrap();
        assert_eq!(decode_picture(&bad).unwrap_err(), PicFault::Undecodable);
    }

    #[test]
    fn a_first_start_holds_pdstheme_defaults() {
        assert_eq!(State::load(None).project.settings, Settings::default());
        assert_eq!(
            State::load(Some("not json".into())).project.settings,
            Settings::default()
        );
    }

    #[test]
    fn the_kept_project_comes_back_with_unknown_fields() {
        let text = r##"{"app":"PDSTheme","format":1,"settings":{"accent":"#fb7185","later":1},"extra":true}"##;
        let st = State::load(Some(text.into()));
        assert_eq!(st.s().accent, "#fb7185");
        let saved = st.project.to_json();
        assert!(saved.contains("\"later\": 1"), "{saved}");
        assert!(saved.contains("\"extra\": true"), "{saved}");
    }

    #[test]
    fn edits_go_through_the_theme_cores_checks() {
        let mut st = State::load(None);
        st.set("radius", 99.0);
        assert_eq!(st.s().radius, 28);
        st.set("accent", "#ABC");
        assert_eq!(st.s().accent, "#aabbcc");
        st.set("buttonStyle", "wobbly");
        assert_eq!(st.s().button_style, "filled");
        st.set("letterSpacing", 0.30000000000000004);
        assert_eq!(st.s().letter_spacing, 0.30000000000000004);
    }

    #[test]
    fn a_saved_theme_lands_where_phoenix_and_vencord_read_it() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("data/themes");
        let vencord = tmp.path().join("Vencord/themes");
        let active = tmp.path().join("config/theme.toml");
        std::fs::create_dir_all(active.parent().unwrap()).unwrap();
        let mut s = Settings::default();
        presets::PRESETS[1].apply(&mut s);
        s.theme_name = "Ember Night".into();
        let id = write_theme(&s, &dir, &[vencord.as_path()], Some(&active)).unwrap();
        assert_eq!(id, "ember-night");
        // The shipped themes were put in first.
        assert!(dir.join("default.toml").exists());
        let css = cssgen::build_css(&s);
        assert_eq!(
            std::fs::read_to_string(dir.join("ember-night.css")).unwrap(),
            css
        );
        assert_eq!(
            std::fs::read_to_string(vencord.join("ember-night.css")).unwrap(),
            css
        );
        // Phoenix's active file is the saved theme, and the theme engine reads it cleanly.
        let saved = std::fs::read_to_string(dir.join("ember-night.toml")).unwrap();
        assert_eq!(std::fs::read_to_string(&active).unwrap(), saved);
        let (theme, problems) = phoecord_loader::theme::Theme::from_toml(&saved, "x").unwrap();
        assert!(problems.is_empty(), "{problems:?}");
        assert_eq!(theme.name, "Ember Night");
        // Saving again after an edit replaces the same files.
        s.accent = "#ffffff".into();
        assert_eq!(write_theme(&s, &dir, &[], None).unwrap(), "ember-night");
        assert!(
            std::fs::read_to_string(dir.join("ember-night.toml"))
                .unwrap()
                .contains("\"#ffffff\"")
        );
    }

    #[test]
    fn a_missing_picture_is_reported() {
        let mut st = State::load(None);
        st.set("bgImage", "/no/such/picture.png");
        assert_eq!(st.picture_fault(), Some(PicFault::Missing));
        st.set("bgImage", "");
        assert_eq!(st.picture_fault(), None);
    }
}
