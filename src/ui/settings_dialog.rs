//! Settings: theme, stretch presets, debayer method, cache, and a collapsed Advanced section.
use crate::{i18n::t, tf};
use egui::{Stroke, Ui};

use crate::types::{AppSettings, DebayerAlgorithm, StfPreset, ThemeMode};
use crate::ui::theme::{regular, semibold, Palette};
use crate::ui::widgets::{caption, segmented, Btn, Kind};
use crate::ui::UiAction;

pub fn show(
    ctx: &egui::Context,
    p: &Palette,
    open: &mut bool,
    settings: &mut AppSettings,
    cache_info: (usize, f64),
    actions: &mut Vec<UiAction>,
) {
    if !*open {
        return;
    }
    let mut still_open = *open;
    egui::Window::new(egui::RichText::new(t("Settings")).font(semibold(16.0)))
        .open(&mut still_open)
        .collapsible(false)
        .resizable(false)
        .default_width(460.0)
        .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
        .show(ctx, |ui| {
            ui.set_width(460.0);
            ui.spacing_mut().item_spacing.y = 8.0;

            section(ui, p, t("Appearance"), |ui| {
                let modes = [ThemeMode::Auto, ThemeMode::Light, ThemeMode::Dark];
                let labels: Vec<String> = vec!["Auto".into(), t("Light").into(), t("Dark").into()];
                let sel = modes.iter().position(|m| *m == settings.theme_mode);
                if let Some(i) = segmented(ui, p, &labels, sel, 30.0) {
                    settings.theme_mode = modes[i];
                }
                if settings.theme_mode == ThemeMode::Auto {
                    ui.horizontal(|ui| {
                        muted(ui, p, t("Light from"));
                        ui.add(egui::DragValue::new(&mut settings.light_from_hour).range(0..=23).suffix(":00"));
                        muted(ui, p, t("until"));
                        ui.add(egui::DragValue::new(&mut settings.light_until_hour).range(0..=23).suffix(":00"));
                        muted(ui, p, t("(local time)"));
                    });
                }
            });

            section(ui, p, "Stretch", |ui| {
                ui.horizontal(|ui| {
                    muted(ui, p, t("Default"));
                    let labels: Vec<String> = StfPreset::ALL.iter().map(|s| s.label().to_string()).collect();
                    let sel = StfPreset::ALL.iter().position(|s| *s == settings.stf_preset);
                    if let Some(i) = segmented(ui, p, &labels, sel, 28.0) {
                        settings.stf_preset = StfPreset::ALL[i];
                    }
                });
                ui.horizontal(|ui| {
                    muted(ui, p, t("Target background"));
                    for preset in StfPreset::ALL {
                        ui.label(egui::RichText::new(preset.label()).font(regular(12.5)).color(p.text2));
                        let v = &mut settings.stf_targets[preset.index()];
                        if ui.add(egui::DragValue::new(v).range(0.02..=0.5).speed(0.002).fixed_decimals(3)).changed() {
                            actions.push(UiAction::StfChanged);
                        }
                    }
                });
                ui.horizontal(|ui| {
                    muted(ui, p, t("Higher = brighter background, fainter detail more visible."));
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if Btn::new(t("Reset"), Kind::Secondary).height(26.0).show(ui, p).clicked() {
                            settings.reset_stf_targets();
                            actions.push(UiAction::StfChanged);
                        }
                    });
                });
            });

            section(ui, p, t("Debayer (color cameras)"), |ui| {
                let algos = [DebayerAlgorithm::MalvarHeCutler, DebayerAlgorithm::Bilinear];
                let labels: Vec<String> = vec![t("High quality (MHC 5×5)").into(), t("Fast (bilinear)").into()];
                let sel = algos.iter().position(|a| *a == settings.debayer_algorithm);
                if let Some(i) = segmented(ui, p, &labels, sel, 30.0) {
                    if settings.debayer_algorithm != algos[i] {
                        settings.debayer_algorithm = algos[i];
                        actions.push(UiAction::StfChanged);
                    }
                }
            });

            section(ui, p, t("Memory"), |ui| {
                ui.horizontal(|ui| {
                    muted(ui, p, &tf!("{} frames cached in RAM ({} MB)", cache_info.0, format!("{:.0}", cache_info.1)));
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if Btn::new(t("Clear cache"), Kind::Secondary).height(26.0).show(ui, p).clicked() {
                            actions.push(UiAction::ClearCache);
                        }
                    });
                });
            });

            egui::CollapsingHeader::new(egui::RichText::new(t("Advanced")).font(semibold(12.5)).color(p.text2))
                .default_open(false)
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        muted(ui, p, t("Preload ahead"));
                        ui.add(egui::Slider::new(&mut settings.preload_depth, 1..=8).suffix(t(" frames")));
                    });
                    ui.horizontal(|ui| {
                        muted(ui, p, t("New session after a pause of"));
                        ui.add(egui::Slider::new(&mut settings.time_gap_threshold_mins, 10.0..=720.0).suffix(" min").logarithmic(true));
                    });
                });
        });
    *open = still_open;
}

fn section(ui: &mut Ui, p: &Palette, title: &str, add: impl FnOnce(&mut Ui)) {
    egui::Frame::none()
        .fill(p.surface2)
        .stroke(Stroke::new(1.0_f32, p.line))
        .rounding(egui::Rounding::same(10.0))
        .inner_margin(egui::Margin::same(12.0))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            caption(ui, p, title);
            add(ui);
        });
}

fn muted(ui: &mut Ui, p: &Palette, text: &str) {
    ui.label(egui::RichText::new(text).font(regular(12.5)).color(p.text2));
}
