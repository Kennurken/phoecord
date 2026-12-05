//! The Install tab's Discord build row (task 2.4.22): the installed Phoenix build next to the one
//! PhoeCord supports, a warning when they differ, and the download of Discord's own package with
//! its progress, cancel and the "install" step. State and jobs: `crate::discord_build`.

use crate::app::{App, button_row};
use crate::discord_build::{Fail, Step, Verdict};
use crate::motion::{self, dur};
use crate::theme::{self, color};
use crate::widgets::{self, Button, Kind, Tone};
use eframe::egui::{self, Id, Rect, Sense, vec2};
use egui_phosphor::regular as icon;
use phoecord_installer::discover::Client;

const MB: f64 = 1_048_576.0;

fn mb(bytes: u64) -> String {
    format!("{:.1}", bytes as f64 / MB)
}

impl App {
    pub(crate) fn discord_build_row(&mut self, ui: &mut egui::Ui, phoenix: &Client) {
        let installed = phoenix.version.as_deref();
        let verdict = self.discord.verdict(installed);
        let step = self.discord.step.clone();
        let supported = self.discord.supported().map(str::to_string);
        let (pill, tone) = match (&step, verdict) {
            (Step::Unchecked | Step::Checking, _) => ("gui-dbuild-pill-checking", Tone::Neutral),
            (Step::Staged { .. } | Step::Installing, _) => ("gui-dbuild-pill-ready", Tone::Neutral),
            (_, Verdict::Supported) => ("gui-dbuild-pill-ok", Tone::Ok),
            (_, Verdict::Older) => ("gui-dbuild-pill-older", Tone::Warn),
            (_, Verdict::Newer) => ("gui-dbuild-pill-newer", Tone::Warn),
            (_, Verdict::Unknown) => ("gui-dbuild-pill-unknown", Tone::Neutral),
        };
        let unknown = self.tr.t("gui-dbuild-unknown-version");
        egui::Frame::new()
            .fill(color::SURFACE)
            .stroke(theme::stroke(1.0, color::LINE))
            .corner_radius(theme::radius(theme::R_TILE))
            .inner_margin(egui::Margin::symmetric(16, 14))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal(|ui| {
                    widgets::text(
                        ui,
                        self.tr.t("gui-dbuild-title"),
                        theme::semibold(theme::T_BODY),
                        color::TEXT,
                    );
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        widgets::pill(ui, Id::new("dbuild-pill"), &self.tr.t(pill), tone);
                    });
                });
                widgets::text(
                    ui,
                    self.tr.f(
                        "gui-dbuild-versions",
                        &[
                            ("installed", installed.unwrap_or(&unknown)),
                            ("supported", supported.as_deref().unwrap_or(&unknown)),
                        ],
                    ),
                    theme::regular(theme::T_CAPTION),
                    color::MUTED,
                );
                ui.add_space(theme::S3);
                self.discord_build_body(ui, phoenix, verdict, &step, supported.as_deref());
            });
    }

    fn discord_build_body(
        &mut self,
        ui: &mut egui::Ui,
        phoenix: &Client,
        verdict: Verdict,
        step: &Step,
        supported: Option<&str>,
    ) {
        let ctx = ui.ctx().clone();
        let size = self.discord.distro().map(|d| d.size);
        let line = |ui: &mut egui::Ui, s: String| {
            ui.scope(|ui| {
                ui.set_max_width(620.0f32.min(ui.available_width()));
                widgets::caption(ui, s);
            });
        };
        match step {
            Step::Unchecked | Step::Checking => {
                indeterminate(ui, &ctx);
            }
            Step::Downloading {
                done,
                total,
                started,
            } => {
                let frac = if *total == 0 {
                    0.0
                } else {
                    *done as f32 / *total as f32
                };
                let shown = motion::tween(
                    &ctx,
                    Id::new("dbuild-bar"),
                    frac,
                    dur::SMALL,
                    motion::out_cubic,
                );
                let pct = format!("{:.0}", frac * 100.0);
                bar(
                    ui,
                    shown,
                    &self.tr.f("gui-dbuild-progress-a11y", &[("pct", &pct)]),
                );
                ui.add_space(theme::S2);
                let now = ctx.input(|i| i.time);
                let speed = started.and_then(|(t0, b0)| {
                    let secs = now - t0;
                    (secs > 0.5 && *done > b0).then(|| (*done - b0) as f64 / MB / secs)
                });
                let text = match speed {
                    Some(s) => self.tr.f(
                        "gui-dbuild-progress",
                        &[
                            ("done", &mb(*done)),
                            ("total", &mb(*total)),
                            ("speed", &format!("{s:.1}")),
                        ],
                    ),
                    None => self.tr.f(
                        "gui-dbuild-progress-start",
                        &[("done", &mb(*done)), ("total", &mb(*total))],
                    ),
                };
                // The numbers change every chunk: monospace digits keep the line from jittering.
                ui.allocate_ui_with_layout(
                    vec2(ui.available_width(), 36.0),
                    egui::Layout::left_to_right(egui::Align::Center),
                    |ui| {
                        widgets::text(
                            ui,
                            text,
                            egui::FontId::monospace(theme::T_CAPTION),
                            color::MUTED,
                        );
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            let cancel = self.tr.t("gui-dbuild-cancel");
                            if Button::new(&cancel, Kind::Ghost)
                                .icon(icon::X)
                                .show(ui)
                                .clicked()
                            {
                                self.discord.cancel();
                            }
                        });
                    },
                );
            }
            Step::Unpacking => {
                indeterminate(ui, &ctx);
                ui.add_space(theme::S2);
                line(ui, self.tr.t("gui-dbuild-unpacking"));
            }
            Step::Installing => {
                indeterminate(ui, &ctx);
                ui.add_space(theme::S2);
                line(ui, self.tr.t("gui-dbuild-installing"));
            }
            Step::Staged { version, running } => {
                if *running {
                    widgets::text(
                        ui,
                        self.tr.t("gui-dbuild-running"),
                        theme::regular(theme::T_CAPTION),
                        color::WARN,
                    );
                } else {
                    line(ui, self.tr.f("gui-dbuild-staged", &[("version", version)]));
                }
                ui.add_space(theme::S3);
                let install = self.tr.t("gui-dbuild-install");
                if button_row(
                    ui,
                    vec![Button::new(&install, Kind::Secondary).icon(icon::ARROW_CIRCLE_UP)],
                ) == Some(0)
                {
                    self.discord.install(&self.backend, phoenix.root.clone());
                }
            }
            Step::Idle | Step::Failed(_) | Step::InstallFailed(_) => {
                match verdict {
                    Verdict::Supported => line(ui, self.tr.t("gui-dbuild-ok")),
                    Verdict::Newer => line(ui, self.tr.t("gui-dbuild-newer")),
                    Verdict::Unknown if phoenix.version.is_none() => {
                        line(ui, self.tr.t("gui-dbuild-unreadable"))
                    }
                    Verdict::Unknown => line(ui, self.tr.t("gui-dbuild-no-list")),
                    Verdict::Older => {
                        let s = supported.unwrap_or_default();
                        match size {
                            Some(size) => line(
                                ui,
                                self.tr.f(
                                    "gui-dbuild-older",
                                    &[
                                        ("supported", s),
                                        ("mb", &format!("{:.0}", size as f64 / MB)),
                                    ],
                                ),
                            ),
                            None => line(ui, self.tr.t("gui-dbuild-no-package")),
                        }
                    }
                }
                let error = match step {
                    Step::Failed(f) => Some(self.dbuild_fail(f, size.unwrap_or(0))),
                    Step::InstallFailed(why) => {
                        Some(self.tr.f("gui-dbuild-err-install", &[("why", why)]))
                    }
                    _ => None,
                };
                if let Some(e) = &error {
                    ui.add_space(theme::S2);
                    ui.horizontal_top(|ui| {
                        widgets::text(ui, icon::WARNING_CIRCLE, theme::icon(15.0), color::DANGER);
                        ui.vertical(|ui| {
                            ui.set_max_width(600.0f32.min(ui.available_width()));
                            widgets::text(
                                ui,
                                e.as_str(),
                                theme::regular(theme::T_CAPTION),
                                color::DANGER,
                            );
                        });
                    });
                }
                let offer = verdict == Verdict::Older && size.is_some();
                if offer {
                    ui.add_space(theme::S3);
                    let label = if self.discord.partial > 0 {
                        self.tr.f(
                            "gui-dbuild-resume",
                            &[
                                ("done", &mb(self.discord.partial)),
                                ("total", &mb(size.unwrap_or(0))),
                            ],
                        )
                    } else {
                        self.tr.f(
                            "gui-dbuild-download",
                            &[("version", supported.unwrap_or_default())],
                        )
                    };
                    let again = self.tr.t("gui-dbuild-retry");
                    let mut b =
                        vec![Button::new(&label, Kind::Secondary).icon(icon::DOWNLOAD_SIMPLE)];
                    if matches!(step, Step::InstallFailed(_)) {
                        b.push(Button::new(&again, Kind::Ghost).icon(icon::ARROWS_CLOCKWISE));
                    }
                    match button_row(ui, b) {
                        Some(0) => self.discord.download(&self.backend),
                        Some(1) => self.discord.check(&self.backend, true),
                        _ => {}
                    }
                }
            }
        }
    }

    /// Plain words for a failed download, with what to do next.
    fn dbuild_fail(&self, f: &Fail, size: u64) -> String {
        match f {
            Fail::Network => self.tr.t("gui-dbuild-err-network"),
            Fail::Hash => self.tr.t("gui-dbuild-err-hash"),
            // The package, then its unpacked files (about three times its size).
            Fail::DiskFull => self.tr.f(
                "gui-dbuild-err-disk",
                &[("mb", &format!("{:.0}", (size * 4) as f64 / MB))],
            ),
            Fail::Server => self.tr.t("gui-dbuild-err-server"),
            Fail::Refused => self.tr.t("gui-dbuild-err-refused"),
            Fail::Other(why) => self.tr.f("gui-dbuild-err-other", &[("why", why)]),
            Fail::Cancelled => String::new(),
        }
    }
}

/// A thin determinate bar, labelled for screen readers.
fn bar(ui: &mut egui::Ui, frac: f32, label: &str) {
    let (r, resp) =
        ui.allocate_exact_size(vec2(ui.available_width().min(520.0), 4.0), Sense::hover());
    resp.widget_info(|| {
        egui::WidgetInfo::labeled(egui::WidgetType::ProgressIndicator, true, label)
    });
    ui.painter().rect_filled(r, theme::radius(2), color::RAISED);
    let fill = Rect::from_min_size(r.min, vec2(r.width() * frac.clamp(0.0, 1.0), r.height()));
    ui.painter()
        .rect_filled(fill, theme::radius(2), color::ROSE);
}

/// The running bar of a step whose length is unknown (the install tab's phase rows use the same).
fn indeterminate(ui: &mut egui::Ui, ctx: &egui::Context) {
    let (r, _) = ui.allocate_exact_size(vec2(ui.available_width().min(520.0), 4.0), Sense::hover());
    ui.painter().rect_filled(r, theme::radius(2), color::RAISED);
    let t = if motion::reduced(ctx) {
        0.3
    } else {
        (ctx.input(|i| i.time) as f32 * 0.9).fract()
    };
    let x0 = r.left() + (r.width() + 90.0) * motion::in_out_cubic(t) - 90.0;
    let seg = Rect::from_x_y_ranges(x0.max(r.left())..=(x0 + 90.0).min(r.right()), r.y_range());
    if seg.width() > 0.0 {
        ui.painter().rect_filled(seg, theme::radius(2), color::ROSE);
    }
    if !motion::reduced(ctx) {
        ctx.request_repaint();
    }
}
