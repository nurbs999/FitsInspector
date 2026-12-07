//! Right panel: plain-language verdict, metrics against the filter's normal range, frame info.
use crate::{i18n::t, tf};
use egui::{pos2, vec2, Align2, Rect, Rounding, Sense, Stroke, Ui};

use crate::decisions::Decision;
use crate::flagging::{FlagLevel, Metric, ELONGATION_BAD, ELONGATION_CHECK, MIN_GROUP_SIZE};
use crate::state::{format_exposure, AppState};
use crate::types::{filter_display_name, normalize_filter_name};
use crate::ui::theme::{regular, semibold, Palette};
use crate::ui::widgets::{caption, card, paint_icon, Icon};

pub fn show(ui: &mut Ui, p: &Palette, state: &AppState) {
    ui.add_space(14.0);
    let Some(path) = state.selected_path.clone() else {
        ui.label(egui::RichText::new(t("Select a frame to see its quality.")).color(p.text3));
        return;
    };
    let Some(meta) = state.meta_map.get(&path) else {
        verdict_box(ui, p, p.text3, p.surface2, t("Analyzing…"), t("Star statistics for this frame are still being computed."));
        return;
    };
    let flag = state.flags.flag(&path);
    let decision = state.decisions.get(&path);
    let filter_key = normalize_filter_name(meta.filter.as_deref());
    let filter = filter_display_name(&filter_key);
    let group_size = Metric::ALL
        .iter()
        .filter_map(|m| state.flags.baseline(meta, *m))
        .map(|b| b.count)
        .max()
        .unwrap_or(0);

    // ── Verdict ──────────────────────────────────────────────────────────────
    match (decision, flag.level) {
        (Decision::Reject, _) => {
            let detail = if state.decisions.is_pending(&path) {
                t("You rejected this frame. It gets the BAD_ prefix when you Apply.")
            } else {
                t("This file is already named BAD_ on disk. Press K to keep it again.")
            };
            verdict_box(ui, p, p.bad, p.bad_weak, t("Rejected"), detail);
        }
        (_, FlagLevel::LikelyBad) => {
            let mut detail = flag.reason_sentence();
            if flag.deviations.len() > 1 {
                detail.push_str(&tf!(". Also: {}.", flag.deviations[1..].iter().map(|d| d.short_text()).collect::<Vec<_>>().join(", ")));
            }
            verdict_box(ui, p, p.bad, p.bad_weak, t("Likely bad"), &capitalize(&detail));
        }
        (_, FlagLevel::Check) => {
            verdict_box(ui, p, p.warn, p.warn_weak, t("Check"), &tf!("{}. Worth a closer look.", capitalize(&flag.reason_sentence())));
        }
        _ if group_size < MIN_GROUP_SIZE => {
            let detail = tf!(
                "Apart from the elongation, flags need at least {} {} frames with the same exposure; this folder has {}. Judge this one by eye.",
                MIN_GROUP_SIZE, filter, group_size
            );
            verdict_box(ui, p, p.text3, p.surface2, t("Not enough frames to compare"), &detail);
        }
        _ => {
            let detail = tf!("All metrics are inside the normal range for {} frames.", filter);
            verdict_box(ui, p, p.good, p.good_weak, t("Looks good"), &detail);
        }
    }

    ui.add_space(10.0);

    // ── Metrics ──────────────────────────────────────────────────────────────
    card(ui, p, |ui| {
        let exposure = meta.exposure.map(format_exposure).map(|e| format!(" ({})", e)).unwrap_or_default();
        ui.label(
            egui::RichText::new(tf!("Compared to {} {} frames{}", group_size, filter, exposure))
                .font(semibold(11.5))
                .color(p.text3),
        );
        ui.add_space(2.0);
        for (i, metric) in Metric::SHOWN.into_iter().enumerate() {
            if i > 0 {
                let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 1.0), Sense::hover());
                ui.painter().rect_filled(r, 0.0, p.line);
            }
            metric_row(ui, p, state, &path, metric);
        }
    });
    ui.add_space(10.0);

    // ── Frame info ───────────────────────────────────────────────────────────
    card(ui, p, |ui| {
        caption(ui, p, "Frame");
        ui.add_space(4.0);
        let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("?").to_string();
        info_row(ui, p, t("File"), &name);
        if let Some(obj) = &meta.object {
            info_row(ui, p, t("Target"), obj);
        }
        info_row(
            ui,
            p,
            t("Filter · Exposure"),
            &format!("{} · {}", filter, meta.exposure.map(format_exposure).unwrap_or_else(|| "—".into())),
        );
        if let Some(t) = meta.date_obs {
            let local = t.with_timezone(&chrono::Local);
            info_row(ui, p, crate::i18n::t("Session · Time"), &format!("{} · {}", state.session_short_label(state.session_of(&path)), local.format("%H:%M")));
        }
        info_row(ui, p, t("Size"), &format!("{} × {}", meta.width, meta.height));
        if let Some(cam) = &meta.instrument {
            info_row(ui, p, t("Camera"), cam);
        }
    });

    ui.with_layout(egui::Layout::bottom_up(egui::Align::Min), |ui| {
        ui.add_space(12.0);
        ui.label(egui::RichText::new(t("Green band = normal range · tick = this frame")).font(regular(11.0)).color(p.text3));
    });
}

fn capitalize(s: &str) -> String {
    let mut c = s.chars();
    match c.next() {
        Some(f) => f.to_uppercase().collect::<String>() + c.as_str(),
        None => String::new(),
    }
}

fn verdict_box(ui: &mut Ui, p: &Palette, color: egui::Color32, fill: egui::Color32, title: &str, detail: &str) {
    egui::Frame::none()
        .fill(fill)
        .stroke(Stroke::new(1.0_f32, color.gamma_multiply(0.45)))
        .rounding(Rounding::same(10.0))
        .inner_margin(egui::Margin::same(12.0))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal_top(|ui| {
                let (r, _) = ui.allocate_exact_size(vec2(16.0, 18.0), Sense::hover());
                let icon = if color == p.good { Icon::Check } else { Icon::Dot };
                paint_icon(ui.painter(), Rect::from_center_size(r.center(), vec2(14.0, 14.0)), icon, color);
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing.y = 2.0;
                    ui.label(egui::RichText::new(title).font(semibold(14.0)).color(p.text));
                    ui.label(egui::RichText::new(detail).font(regular(12.5)).color(p.text2));
                });
            });
        });
}

fn metric_row(ui: &mut Ui, p: &Palette, state: &AppState, path: &std::path::Path, metric: Metric) {
    let meta = &state.meta_map[path];
    let value = metric.value(meta);
    let baseline = state.flags.baseline(meta, metric);
    let deviation = state.flags.flag(path).deviations.iter().find(|d| d.metric == metric).cloned();

    let width = ui.available_width();
    let has_note = deviation.is_some();
    let h = if has_note { 64.0 } else { 50.0 };
    let (rect, _) = ui.allocate_exact_size(vec2(width, h), Sense::hover());
    let painter = ui.painter();

    let value_color = match deviation.as_ref().map(|d| d.level) {
        Some(FlagLevel::LikelyBad) => p.bad,
        Some(FlagLevel::Check) => p.warn,
        _ => p.text,
    };
    painter.text(pos2(rect.min.x, rect.min.y + 14.0), Align2::LEFT_CENTER, metric.label(), regular(12.5), p.text2);
    let value_text = match value {
        Some(v) if metric.unit().is_empty() => metric.format(v),
        Some(v) => format!("{} {}", metric.format(v), metric.unit()),
        None => "—".to_string(),
    };
    painter.text(pos2(rect.max.x, rect.min.y + 14.0), Align2::RIGHT_CENTER, value_text, semibold(17.0), value_color);

    // Bar: normal range (green band) and this frame (tick).
    let bar = Rect::from_min_size(pos2(rect.min.x, rect.min.y + 32.0), vec2(width, 6.0));
    painter.rect_filled(bar, Rounding::same(3.0), p.line);
    let draw_tick = |tx: f32| {
        let tick = Rect::from_center_size(pos2(tx, bar.center().y), vec2(3.0, 14.0));
        if value_color != p.text {
            painter.rect_filled(tick.expand(2.0), Rounding::same(3.0), value_color.gamma_multiply(0.3));
        }
        painter.rect_filled(tick, Rounding::same(1.5), value_color);
    };
    if metric == Metric::Eccentricity {
        // Fixed scale 0.1 (round) … 1 (line) with good / check / bad zones; a user limit replaces both limits.
        let filter_key = normalize_filter_name(meta.filter.as_deref());
        let (check, bad) = state.user_limits.get(&filter_key, metric).map_or((ELONGATION_CHECK, ELONGATION_BAD), |l| (l, l));
        let to_x = |x: f64| bar.min.x + ((x - 0.1) / 0.9).clamp(0.0, 1.0) as f32 * bar.width();
        for (lo, hi, color) in [(0.1, check, p.good), (check, bad, p.warn), (bad, 1.0, p.bad)] {
            let zone = Rect::from_min_max(pos2(to_x(lo), bar.min.y), pos2(to_x(hi), bar.max.y));
            painter.rect_filled(zone, Rounding::ZERO, color.gamma_multiply(if p.dark { 0.35 } else { 0.3 }));
        }
        if let Some(v) = value {
            draw_tick(to_x(v));
        }
    } else if let (Some(v), Some(b)) = (value, baseline.filter(|b| b.count >= MIN_GROUP_SIZE)) {
        let (lo, hi) = b.normal_range();
        let span_lo = lo.min(v) - (hi - lo) * 0.25;
        let span_hi = hi.max(v) + (hi - lo) * 0.25;
        let to_x = |x: f64| bar.min.x + ((x - span_lo) / (span_hi - span_lo)).clamp(0.0, 1.0) as f32 * bar.width();
        let zone = Rect::from_min_max(pos2(to_x(lo), bar.min.y), pos2(to_x(hi), bar.max.y));
        painter.rect_filled(zone, Rounding::same(3.0), p.good.gamma_multiply(if p.dark { 0.35 } else { 0.3 }));
        draw_tick(to_x(v));
    }
    if let Some(d) = deviation {
        let text = if d.value.is_none() {
            t("too few stars").to_string()
        } else if metric == Metric::Eccentricity && !d.by_user_limit {
            tf!("limit {}", metric.format(d.fixed_limit()))
        } else if d.by_user_limit {
            tf!("beyond your limit · median {}", metric.format(d.median))
        } else {
            let pct = d.percent();
            tf!("{}{}% vs median {}", if pct >= 0.0 { "+" } else { "−" }, format!("{:.0}", pct.abs()), metric.format(d.median))
        };
        painter.text(pos2(rect.min.x, rect.min.y + 52.0), Align2::LEFT_CENTER, text, regular(11.5), value_color);
    }
}

fn info_row(ui: &mut Ui, p: &Palette, label: &str, value: &str) {
    ui.horizontal(|ui| {
        ui.label(egui::RichText::new(label).font(regular(12.5)).color(p.text2));
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.add(egui::Label::new(egui::RichText::new(value).font(regular(12.5)).color(p.text)).truncate());
        });
    });
}
