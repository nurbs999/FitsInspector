//! The Analyze window (always its own OS window): metric cards, one large chart with session
//! bands and a draggable limit line, a sortable frame table, and the active limits.
use crate::{i18n::t, tf};
use std::path::PathBuf;

use egui::{pos2, vec2, Align2, Color32, Rect, Rounding, Sense, Shape, Stroke, Ui};

use crate::decisions::Decision;
use crate::flagging::{FlagLevel, Metric, LIKELY_BAD_SIGMA};
use crate::state::{format_exposure, AppState};
use crate::types::{filter_display_name, normalize_filter_name};
use crate::ui::theme::{filter_tint, regular, semibold, Palette};
use crate::ui::widgets::{caption, card, segmented, Btn, Kind};
use crate::ui::UiAction;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Column {
    Frame,
    Session,
    Time,
    Metric(Metric),
    Flag,
    Decision,
}

pub struct AnalyzeView {
    pub open: bool,
    metric: Metric,
    sort: Column,
    sort_desc: bool,
}

impl Default for AnalyzeView {
    fn default() -> Self {
        Self { open: false, metric: Metric::Fwhm, sort: Column::Time, sort_desc: false }
    }
}

impl AnalyzeView {
    pub fn show(&mut self, ctx: &egui::Context, p: &Palette, state: &AppState, actions: &mut Vec<UiAction>) {
        egui::TopBottomPanel::top("analyze_top")
            .frame(egui::Frame::none().fill(p.surface).stroke(Stroke::new(1.0_f32, p.line)).inner_margin(egui::Margin::symmetric(16.0, 0.0)))
            .exact_height(48.0)
            .show(ctx, |ui| {
                ui.horizontal_centered(|ui| {
                    ui.label(egui::RichText::new(t("Analyze")).font(semibold(15.0)).color(p.text));
                    let folder = state.root_folder.as_ref().and_then(|f| f.file_name()).and_then(|n| n.to_str()).unwrap_or("");
                    ui.label(egui::RichText::new(tf!("· {} · synced with the main window", folder)).font(regular(12.5)).color(p.text3));
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        filter_selector(ui, p, state, actions);
                    });
                });
            });

        egui::SidePanel::right("analyze_side")
            .frame(egui::Frame::none().fill(p.surface).stroke(Stroke::new(1.0_f32, p.line)).inner_margin(egui::Margin::same(16.0)))
            .exact_width(340.0)
            .resizable(false)
            .show(ctx, |ui| self.side(ui, p, state, actions));

        egui::CentralPanel::default()
            .frame(egui::Frame::none().fill(p.bg).inner_margin(egui::Margin::same(16.0)))
            .show(ctx, |ui| {
                self.metric_cards(ui, p, state);
                ui.add_space(12.0);
                let chart_h = (ui.available_height() * 0.5).clamp(260.0, 420.0);
                egui::Frame::none()
                    .fill(p.surface)
                    .stroke(Stroke::new(1.0_f32, p.line))
                    .rounding(Rounding::same(12.0))
                    .inner_margin(egui::Margin::same(14.0))
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        self.chart(ui, p, state, chart_h, actions);
                    });
                ui.add_space(12.0);
                egui::Frame::none()
                    .fill(p.surface)
                    .stroke(Stroke::new(1.0_f32, p.line))
                    .rounding(Rounding::same(12.0))
                    .inner_margin(egui::Margin::symmetric(8.0, 6.0))
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.set_height(ui.available_height());
                        self.table(ui, p, state, actions);
                    });
            });
    }

    fn metric_cards(&mut self, ui: &mut Ui, p: &Palette, state: &AppState) {
        let frames = state.frames_in_selection();
        let gap = 12.0;
        let n = Metric::SHOWN.len() as f32;
        let w = (ui.available_width() - gap * (n - 1.0)) / n;
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = gap;
            for metric in Metric::SHOWN {
                let mut values: Vec<f64> = frames.iter().filter_map(|f| state.meta_map.get(f)).filter_map(|m| metric.value(m)).collect();
                values.sort_by(|a, b| a.total_cmp(b));
                let median = values.get(values.len() / 2).copied();
                let (mut bad, mut check) = (0, 0);
                for f in &frames {
                    if let Some(d) = state.flags.flag(f).deviations.iter().find(|d| d.metric == metric) {
                        if d.level == FlagLevel::LikelyBad {
                            bad += 1;
                        } else {
                            check += 1;
                        }
                    }
                }
                let on = self.metric == metric;
                let (rect, resp) = ui.allocate_exact_size(vec2(w, 78.0), Sense::click());
                let painter = ui.painter();
                painter.rect(
                    rect,
                    Rounding::same(12.0),
                    if on { p.accent_weak } else if resp.hovered() { p.hover } else { p.surface },
                    Stroke::new(1.0_f32, if on { p.accent } else { p.line }),
                );
                painter.text(rect.min + vec2(14.0, 18.0), Align2::LEFT_CENTER, metric.label(), regular(12.5), p.text2);
                let v = median.map(|m| {
                    if metric.unit().is_empty() {
                        metric.format(m)
                    } else {
                        format!("{} {}", metric.format(m), metric.unit())
                    }
                });
                painter.text(rect.min + vec2(14.0, 42.0), Align2::LEFT_CENTER, v.unwrap_or_else(|| "—".into()), semibold(20.0), p.text);
                let r = painter.text(rect.min + vec2(14.0, 63.0), Align2::LEFT_CENTER, t("median · "), regular(11.5), p.text3);
                let (txt, col) = if bad > 0 {
                    (tf!("{} outside", bad), p.bad)
                } else if check > 0 {
                    (tf!("{} check", check), p.warn)
                } else {
                    (t("all inside").to_string(), p.text3)
                };
                painter.text(pos2(r.max.x, r.center().y), Align2::LEFT_CENTER, txt, regular(11.5), col);
                if resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                    self.metric = metric;
                }
            }
        });
    }

    fn effective_limit(&self, state: &AppState, filter: &str) -> Option<(f64, bool)> {
        if let Some(v) = state.user_limits.get(filter, self.metric) {
            return Some((v, true));
        }
        state
            .flags
            .dominant_baseline(filter, self.metric)
            .filter(|b| b.count >= crate::flagging::MIN_GROUP_SIZE)
            .map(|b| (b.threshold(self.metric, LIKELY_BAD_SIGMA), false))
    }

    fn chart(&mut self, ui: &mut Ui, p: &Palette, state: &AppState, height: f32, actions: &mut Vec<UiAction>) {
        let metric = self.metric;
        let filter = state.filter_selection.clone();
        // Same grouping as the frame list and the session strip: filter → session → time.
        let segments = state.frame_segments();
        let frames: Vec<PathBuf> = segments.iter().flat_map(|s| s.2.iter().cloned()).collect();

        ui.horizontal(|ui| {
            let title = match &filter {
                Some(f) => tf!("{} · {} · {} frames", metric.label(), filter_display_name(f), frames.len()),
                None => tf!("{} · all filters · {} frames", metric.label(), frames.len()),
            };
            ui.label(egui::RichText::new(title).font(semibold(15.0)).color(p.text));
            let hint = if filter.is_some() { t("· drag the red line to set your own limit") } else { t("· pick a filter above to set limits") };
            ui.label(egui::RichText::new(hint).font(regular(12.5)).color(p.text3));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if let Some(f) = &filter {
                    if state.user_limits.get(f, metric).is_some()
                        && Btn::new(t("Reset to auto"), Kind::Secondary).show(ui, p).clicked()
                    {
                        actions.push(UiAction::SetLimit(f.clone(), metric, None));
                    }
                }
            });
        });
        ui.add_space(6.0);

        let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), height), Sense::hover());
        let plot = Rect::from_min_max(rect.min + vec2(48.0, 24.0), rect.max - vec2(8.0, 24.0));
        let painter = ui.painter_at(rect);

        let points: Vec<(usize, &PathBuf, Option<f64>)> = frames
            .iter()
            .enumerate()
            .map(|(i, f)| (i, f, state.meta_map.get(f).and_then(|m| metric.value(m))))
            .collect();
        let values: Vec<f64> = points.iter().filter_map(|p| p.2).collect();
        if values.is_empty() {
            painter.text(plot.center(), Align2::CENTER_CENTER, t("No data yet"), regular(13.0), p.text3);
            return;
        }

        let limit = filter.as_ref().and_then(|f| self.effective_limit(state, f));
        let mut lo = values.iter().cloned().fold(f64::INFINITY, f64::min);
        let mut hi = values.iter().cloned().fold(f64::NEG_INFINITY, f64::max);
        if let Some((l, _)) = limit {
            lo = lo.min(l);
            hi = hi.max(l);
        }
        if (hi - lo).abs() < 1e-9 {
            hi += 1.0;
            lo -= 1.0;
        }
        let pad = (hi - lo) * 0.12;
        let (lo, hi) = (lo - pad, hi + pad);
        let to_y = |v: f64| plot.max.y - ((v - lo) / (hi - lo)) as f32 * plot.height();
        let from_y = |y: f32| lo + ((plot.max.y - y) / plot.height()) as f64 * (hi - lo);

        // x positions with gaps between sessions (larger gaps between filters)
        let mut sessions: Vec<(&str, usize, usize, usize)> = Vec::new(); // (filter, session, first idx, last idx)
        let mut idx = 0;
        for (f, sess, list) in &segments {
            sessions.push((f.as_str(), *sess, idx, idx + list.len() - 1));
            idx += list.len();
        }
        let gap_of = |i: usize| if sessions[i - 1].0 == sessions[i].0 { 1.5 } else { 3.0 };
        let total_units = frames.len() as f32 + (1..sessions.len()).map(gap_of).sum::<f32>();
        let unit = plot.width() / total_units.max(1.0);
        let mut x_of = vec![0.0f32; frames.len()];
        let mut offset = 0.0;
        for si in 0..sessions.len() {
            if si > 0 {
                offset += gap_of(si);
            }
            let (_, _, first, last) = sessions[si];
            for i in first..=last {
                x_of[i] = plot.min.x + (i as f32 + offset + 0.5) * unit;
            }
        }

        // Session bands + labels
        let show_filter = filter.is_none();
        for (f, s, first, last) in &sessions {
            let band = Rect::from_min_max(pos2(x_of[*first] - unit * 0.5, plot.min.y - 18.0), pos2(x_of[*last] + unit * 0.5, plot.max.y));
            // Each session band carries a faint wash of its filter's color, so filter groups
            // are easy to tell apart.
            painter.rect_filled(band, Rounding::same(6.0), p.surface2);
            if let Some(tint) = filter_tint(f, p.dark) {
                // Large areas read stronger than the thin strip, so the dark chart uses less.
                let tint = if p.dark { tint.gamma_multiply(0.6) } else { tint };
                painter.rect_filled(band, Rounding::same(6.0), tint);
            }
            if sessions.len() > 1 || *s != crate::state::UNKNOWN_SESSION {
                let label = if show_filter {
                    format!("{} · {}", filter_display_name(f), state.session_short_label(*s))
                } else {
                    state.session_label(*s).to_string()
                };
                let g = painter.layout_no_wrap(label, semibold(11.0), p.text3);
                if g.size().x + 12.0 <= band.width() {
                    painter.galley(band.min + vec2(8.0, 9.0 - g.size().y / 2.0), g, p.text3);
                }
            }
        }

        // Grid
        for k in 0..=4 {
            let v = lo + (hi - lo) * k as f64 / 4.0;
            let y = to_y(v);
            painter.line_segment([pos2(plot.min.x, y), pos2(plot.max.x, y)], Stroke::new(1.0_f32, p.line));
            painter.text(pos2(plot.min.x - 8.0, y), Align2::RIGHT_CENTER, metric.format(v), regular(11.0), p.text3);
        }

        // Limit line (bad side shaded) — draggable when a filter is selected.
        if let (Some(f), Some((limit_v, is_user))) = (&filter, limit) {
            let y = to_y(limit_v);
            let shade = if metric.bad_when_high() {
                Rect::from_min_max(pos2(plot.min.x, plot.min.y - 18.0), pos2(plot.max.x, y))
            } else {
                Rect::from_min_max(pos2(plot.min.x, y), pos2(plot.max.x, plot.max.y))
            };
            painter.rect_filled(shade, Rounding::ZERO, p.bad_weak.gamma_multiply(0.6));
            painter.add(Shape::dashed_line(&[pos2(plot.min.x, y), pos2(plot.max.x, y)], Stroke::new(2.0_f32, p.bad), 7.0, 4.0));
            let op = if metric.bad_when_high() { "≤" } else { "≥" };
            let tag = format!("{} {}{}", op, metric.format(limit_v), if is_user { "" } else { " auto" });
            let g = painter.layout_no_wrap(tag, semibold(12.0), Color32::WHITE);
            let tr = Rect::from_min_size(pos2(plot.max.x - g.size().x - 18.0, y - 11.0), vec2(g.size().x + 14.0, 22.0));
            painter.rect_filled(tr, Rounding::same(6.0), p.bad);
            painter.galley(tr.center() - g.size() / 2.0, g, Color32::WHITE);

            let handle = Rect::from_min_max(pos2(plot.min.x, y - 7.0), pos2(plot.max.x, y + 7.0));
            let resp = ui.interact(handle, ui.id().with("limit_drag"), Sense::drag()).on_hover_cursor(egui::CursorIcon::ResizeVertical);
            if resp.dragged() {
                if let Some(pos) = resp.interact_pointer_pos() {
                    let v = from_y(pos.y.clamp(plot.min.y, plot.max.y));
                    actions.push(UiAction::SetLimit(f.clone(), metric, Some(round_for(metric, v))));
                }
            }
        }

        // Line + points
        let line: Vec<_> = points.iter().filter_map(|(i, _, v)| v.map(|v| pos2(x_of[*i], to_y(v)))).collect();
        if line.len() > 1 && line.len() < 2000 {
            for (_, _, first, last) in sessions.iter() {
                let seg: Vec<_> = points[*first..=*last].iter().filter_map(|(i, _, v)| v.map(|v| pos2(x_of[*i], to_y(v)))).collect();
                if seg.len() > 1 {
                    painter.add(Shape::line(seg, Stroke::new(1.5_f32, p.accent.gamma_multiply(0.45))));
                }
            }
        }
        let hover = ui.input(|i| i.pointer.hover_pos());
        let mut hovered: Option<(&PathBuf, f64)> = None;
        let radius = if frames.len() > 300 { 3.0 } else { 4.5 };
        for (i, f, v) in &points {
            let Some(v) = v else { continue };
            let c = pos2(x_of[*i], to_y(*v));
            let decision = state.decisions.get(f);
            let level = state.flags.level(f);
            let color = match level {
                FlagLevel::LikelyBad => p.bad,
                FlagLevel::Check => p.warn,
                FlagLevel::None => p.accent,
            };
            if decision == Decision::Reject {
                painter.circle_stroke(c, radius, Stroke::new(1.5_f32, p.bad));
            } else {
                painter.circle_filled(c, radius + if level == FlagLevel::LikelyBad { 1.0 } else { 0.0 }, color);
            }
            if state.selected_path.as_ref() == Some(*f) {
                painter.circle_stroke(c, radius + 5.0, Stroke::new(2.0_f32, p.text));
            }
            if hover.map(|h| h.distance(c) < radius + 4.0).unwrap_or(false) {
                hovered = Some((f, *v));
            }
        }
        if let Some((f, v)) = hovered {
            let name = f.file_name().and_then(|n| n.to_str()).unwrap_or("?");
            let resp = ui.interact(plot, ui.id().with("chart_points"), Sense::click());
            resp.on_hover_text_at_pointer(format!("{}\n{} {}", name, metric.label(), metric.format(v)));
            if ui.input(|i| i.pointer.primary_clicked()) {
                actions.push(UiAction::Select((*f).clone()));
            }
        }
    }

    fn table(&mut self, ui: &mut Ui, p: &Palette, state: &AppState, actions: &mut Vec<UiAction>) {
        let columns: Vec<(Column, &str, f32)> = vec![
            (Column::Frame, "Frame", 2.2),
            (Column::Session, t("Session"), 1.0),
            (Column::Time, t("Time"), 0.8),
            (Column::Metric(Metric::Fwhm), "FWHM", 0.8),
            (Column::Metric(Metric::Stars), t("Stars"), 0.8),
            (Column::Metric(Metric::Eccentricity), t("Elong."), 0.8),
            (Column::Metric(Metric::Sky), t("Sky"), 0.8),
            (Column::Flag, t("Flag"), 1.0),
            (Column::Decision, t("Decision"), 0.9),
        ];
        let total: f32 = columns.iter().map(|c| c.2).sum();
        let width = ui.available_width();
        let widths: Vec<f32> = columns.iter().map(|c| c.2 / total * width).collect();

        // Header
        let (hr, _) = ui.allocate_exact_size(vec2(width, 30.0), Sense::hover());
        let mut x = hr.min.x;
        for ((col, name, _), w) in columns.iter().zip(&widths) {
            let cell = Rect::from_min_size(pos2(x, hr.min.y), vec2(*w, hr.height()));
            let resp = ui.interact(cell, ui.id().with(("col", *name)), Sense::click());
            let active = self.sort == *col;
            let label = if active { format!("{} {}", name.to_uppercase(), if self.sort_desc { "↓" } else { "↑" }) } else { name.to_uppercase() };
            let align = if matches!(col, Column::Frame) { Align2::LEFT_CENTER } else { Align2::RIGHT_CENTER };
            let pos = if matches!(col, Column::Frame) { pos2(cell.min.x + 8.0, cell.center().y) } else { pos2(cell.max.x - 8.0, cell.center().y) };
            ui.painter().text(pos, align, label, semibold(10.5), if active || resp.hovered() { p.text } else { p.text3 });
            if resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                if self.sort == *col {
                    self.sort_desc = !self.sort_desc;
                } else {
                    self.sort = *col;
                    self.sort_desc = matches!(col, Column::Metric(m) if m.bad_when_high()) || matches!(col, Column::Flag);
                }
            }
            x += w;
        }
        ui.painter().line_segment([pos2(hr.min.x, hr.max.y), pos2(hr.max.x, hr.max.y)], Stroke::new(1.0_f32, p.line));

        let mut rows = state.frames_by_time();
        let key = |f: &PathBuf| -> (f64, String) {
            let m = state.meta_map.get(f);
            let name = f.file_name().and_then(|n| n.to_str()).unwrap_or("").to_string();
            let num = match self.sort {
                Column::Frame => 0.0,
                Column::Session => state.session_of(f) as f64,
                Column::Time => m.and_then(|m| m.date_obs).map(|t| t.timestamp() as f64).unwrap_or(f64::MAX),
                Column::Metric(metric) => m.and_then(|m| metric.value(m)).unwrap_or(f64::NAN),
                Column::Flag => state.flags.flag(f).worst_sigmas + state.flags.level(f) as u8 as f64 * 100.0,
                Column::Decision => (state.decisions.get(f) == Decision::Reject) as u8 as f64,
            };
            (num, name)
        };
        if self.sort != Column::Time {
            rows.sort_by(|a, b| {
                let (ka, kb) = (key(a), key(b));
                ka.0.total_cmp(&kb.0).then(ka.1.cmp(&kb.1))
            });
        }
        if self.sort_desc {
            rows.reverse();
        }

        let row_h = 28.0;
        egui::ScrollArea::vertical().auto_shrink([false, false]).show_rows(ui, row_h, rows.len(), |ui, range| {
            for f in &rows[range] {
                let (rr, resp) = ui.allocate_exact_size(vec2(width, row_h), Sense::click());
                let selected = state.selected_path.as_ref() == Some(f);
                if selected {
                    ui.painter().rect_filled(rr, Rounding::same(4.0), p.accent_weak);
                } else if resp.hovered() {
                    ui.painter().rect_filled(rr, Rounding::same(4.0), p.hover);
                }
                if resp.clicked() {
                    actions.push(UiAction::Select(f.clone()));
                }
                let m = state.meta_map.get(f);
                let flag = state.flags.flag(f);
                let decision = state.decisions.get(f);
                let row_color = match flag.level {
                    FlagLevel::LikelyBad => p.bad,
                    FlagLevel::Check => p.warn,
                    FlagLevel::None => p.text,
                };
                let mut x = rr.min.x;
                for ((col, _, _), w) in columns.iter().zip(&widths) {
                    let cell = Rect::from_min_size(pos2(x, rr.min.y), vec2(*w, row_h));
                    let (text, color) = match col {
                        Column::Frame => (f.file_name().and_then(|n| n.to_str()).unwrap_or("?").to_string(), row_color),
                        Column::Session => (state.session_short_label(state.session_of(f)).to_string(), p.text2),
                        Column::Time => (
                            m.and_then(|m| m.date_obs).map(|t| t.with_timezone(&chrono::Local).format("%H:%M").to_string()).unwrap_or_else(|| "—".into()),
                            p.text2,
                        ),
                        Column::Metric(metric) => {
                            let flagged = flag.deviations.iter().find(|d| d.metric == *metric).map(|d| d.level);
                            let c = match flagged {
                                Some(FlagLevel::LikelyBad) => p.bad,
                                Some(FlagLevel::Check) => p.warn,
                                _ => p.text,
                            };
                            (m.and_then(|m| metric.value(m)).map(|v| metric.format(v)).unwrap_or_else(|| "—".into()), c)
                        }
                        Column::Flag => match flag.level {
                            FlagLevel::None => ("—".to_string(), p.text3),
                            l => (l.label().to_string(), row_color),
                        },
                        Column::Decision => match decision {
                            Decision::Keep => (t("Keep").to_string(), p.text2),
                            Decision::Reject => (t("Reject").to_string(), p.bad),
                        },
                    };
                    let (pos, align) = if matches!(col, Column::Frame) {
                        (pos2(cell.min.x + 8.0, cell.center().y), Align2::LEFT_CENTER)
                    } else {
                        (pos2(cell.max.x - 8.0, cell.center().y), Align2::RIGHT_CENTER)
                    };
                    ui.painter_at(cell).text(pos, align, text, regular(12.5), color);
                    x += w;
                }
            }
        });
    }

    fn side(&mut self, ui: &mut Ui, p: &Palette, state: &AppState, actions: &mut Vec<UiAction>) {
        caption(ui, p, t("Selected frame"));
        ui.add_space(4.0);
        if let Some(path) = &state.selected_path {
            let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("?");
            ui.label(egui::RichText::new(name).font(semibold(15.0)).color(p.text));
            if let Some(m) = state.meta_map.get(path) {
                let mut parts = vec![filter_display_name(&normalize_filter_name(m.filter.as_deref()))];
                if let Some(e) = m.exposure {
                    parts.push(format_exposure(e));
                }
                if let Some(t) = m.date_obs {
                    parts.push(format!("{} {}", state.session_short_label(state.session_of(path)), t.with_timezone(&chrono::Local).format("%H:%M")));
                }
                ui.label(egui::RichText::new(parts.join(" · ")).font(regular(12.5)).color(p.text3));
            }
            ui.label(egui::RichText::new(t("Shown in the main window.")).font(regular(12.5)).color(p.text2));
            ui.add_space(8.0);
            let decision = state.decisions.get(path);
            ui.horizontal(|ui| {
                let w = (ui.available_width() - 8.0) / 2.0;
                if Btn::new(t("Keep"), Kind::Good).kbd("K").height(38.0).min_width(w).show(ui, p).clicked() {
                    actions.push(UiAction::Decide(Decision::Keep));
                }
                let kind = if decision == Decision::Reject { Kind::BadSolid } else { Kind::Bad };
                let text = if decision == Decision::Reject { t("Rejected") } else { t("Reject") };
                if Btn::new(text, kind).kbd("X").height(38.0).min_width(w).show(ui, p).clicked() {
                    actions.push(UiAction::Decide(Decision::Reject));
                }
            });
        } else {
            ui.label(egui::RichText::new(t("Click a point or a row.")).color(p.text3));
        }

        ui.add_space(20.0);
        match &state.filter_selection {
            Some(f) => {
                caption(ui, p, &tf!("Limits for {}", filter_display_name(f)));
                ui.add_space(2.0);
                for metric in Metric::SHOWN {
                    let user = state.user_limits.get(f, metric);
                    let auto = state
                        .flags
                        .dominant_baseline(f, metric)
                        .filter(|b| b.count >= crate::flagging::MIN_GROUP_SIZE)
                        .map(|b| b.threshold(metric, LIKELY_BAD_SIGMA));
                    let Some(v) = user.or(auto) else { continue };
                    egui::Frame::none()
                        .fill(if self.metric == metric { p.accent_weak } else { p.surface2 })
                        .stroke(Stroke::new(1.0_f32, p.line))
                        .rounding(Rounding::same(8.0))
                        .inner_margin(egui::Margin::symmetric(10.0, 6.0))
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            ui.horizontal(|ui| {
                                let op = if metric.bad_when_high() { "≤" } else { "≥" };
                                let unit = if metric.unit().is_empty() { String::new() } else { format!(" {}", metric.unit()) };
                                let r = ui.add(
                                    egui::Label::new(egui::RichText::new(format!("{} {} {}{}", metric.label(), op, metric.format(v), unit)).font(regular(12.5)).color(p.text))
                                        .sense(Sense::click()),
                                );
                                if r.clicked() {
                                    self.metric = metric;
                                }
                                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                    if user.is_some() {
                                        if Btn::new("", Kind::Ghost)
                                            .icon(crate::ui::widgets::Icon::Cross)
                                            .height(22.0)
                                            .show(ui, p)
                                            .on_hover_text(t("Back to the automatic limit"))
                                            .clicked()
                                        {
                                            actions.push(UiAction::SetLimit(f.clone(), metric, None));
                                        }
                                        crate::ui::widgets::chip(ui, t("yours"), p.accent, p.accent_weak);
                                    } else {
                                        crate::ui::widgets::chip(ui, "auto", p.text3, p.surface);
                                    }
                                });
                            });
                        });
                    ui.add_space(4.0);
                }
            }
            None => {
                caption(ui, p, t("Limits"));
                ui.label(egui::RichText::new(t("Pick a filter at the top to see and change its limits.")).font(regular(12.5)).color(p.text3));
            }
        }

        ui.add_space(16.0);
        {
            let likely = state.likely_bad_kept().len();
            let check = state
                .frames_in_selection()
                .iter()
                .filter(|f| state.flags.level(f) == FlagLevel::Check && state.decisions.get(f) == Decision::Keep)
                .count();
            card(ui, p, |ui| {
                ui.label(egui::RichText::new(tf!("{} likely bad · {} to check", likely, check)).font(semibold(13.5)).color(p.text));
                ui.label(
                    egui::RichText::new(t("Decisions are applied from the main window.")).font(regular(12.0)).color(p.text3),
                );
                ui.add_space(6.0);
                let text = match likely {
                    0 => t("No likely bad frames left").to_string(),
                    1 => t("Reject the likely bad frame").to_string(),
                    n => tf!("Reject all {} likely bad frames", n),
                };
                if Btn::new(&text, Kind::Bad)
                    .enabled(likely > 0)
                    .min_width(ui.available_width())
                    .height(36.0)
                    .show(ui, p)
                    .clicked()
                {
                    actions.push(UiAction::RejectAllLikelyBad);
                }
            });
        }
    }
}

/// Shared filter selector (top bar of both windows).
pub fn filter_selector(ui: &mut Ui, p: &Palette, state: &AppState, actions: &mut Vec<UiAction>) {
    let filters = state.detected_filters();
    if filters.is_empty() {
        return;
    }
    let mut options = vec![t("All filters").to_string()];
    options.extend(filters.iter().map(|(f, _)| filter_display_name(f)));
    let sel = match &state.filter_selection {
        None => Some(0),
        Some(f) => filters.iter().position(|(k, _)| k == f).map(|i| i + 1),
    };
    if let Some(i) = segmented(ui, p, &options, sel, 30.0) {
        let new = if i == 0 { None } else { Some(filters[i - 1].0.clone()) };
        actions.push(UiAction::SetFilter(new));
    }
}

fn round_for(metric: Metric, v: f64) -> f64 {
    match metric {
        Metric::Stars | Metric::Sky => v.round(),
        Metric::Snr => (v * 1000.0).round() / 1000.0,
        _ => (v * 100.0).round() / 100.0,
    }
}
