//! Left panel: frames grouped filter → session, flag stripes and reasons, and the Apply footer.
use crate::{i18n::t, tf};
use std::collections::HashSet;
use std::path::{Path, PathBuf};

use egui::{pos2, vec2, Align2, Rect, Rounding, Sense, Stroke, Ui};

use crate::decisions::Decision;
use crate::flagging::{FlagLevel, Metric};
use crate::state::{AppState, ListView};
use crate::types::filter_display_name;
use crate::ui::theme::{filter_colors, regular, semibold, Palette};
use crate::ui::widgets::{caption, paint_icon, segmented, Btn, Icon, Kind};
use crate::ui::UiAction;

#[derive(Default)]
pub struct FrameList {
    collapsed: HashSet<String>,
}

const ROW_H: f32 = 44.0;

impl FrameList {
    pub fn show(&mut self, ui: &mut Ui, p: &Palette, state: &AppState, actions: &mut Vec<UiAction>) {
        // ── Header: count + view switch ───────────────────────────────────────
        let frames = state.frames_in_selection();
        let flagged = frames
            .iter()
            .filter(|f| state.flags.level(f) >= FlagLevel::Check && state.decisions.get(f) == Decision::Keep)
            .count();
        let rejected = frames.iter().filter(|f| state.decisions.get(f) == Decision::Reject).count();

        ui.add_space(12.0);
        ui.horizontal(|ui| {
            ui.add_space(14.0);
            caption(ui, p, "Frames");
            ui.label(egui::RichText::new(frames.len().to_string()).font(regular(11.5)).color(p.text3));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.add_space(12.0);
                let options = vec![t("All").to_string(), tf!("Flagged {}", flagged), tf!("Rejected {}", rejected)];
                let sel = match state.list_view {
                    ListView::All => 0,
                    ListView::Flagged => 1,
                    ListView::Rejected => 2,
                };
                if let Some(i) = segmented(ui, p, &options, Some(sel), 28.0) {
                    let view = [ListView::All, ListView::Flagged, ListView::Rejected][i];
                    actions.push(UiAction::SetListView(view));
                }
            });
        });
        ui.add_space(8.0);

        // ── Footer (drawn first so the list gets the remaining height) ───────
        egui::TopBottomPanel::bottom("frame_list_footer")
            .frame(egui::Frame::none().fill(p.surface).stroke(Stroke::new(1.0_f32, p.line)).inner_margin(egui::Margin::same(14.0)))
            .show_inside(ui, |ui| self.footer(ui, p, state, actions));

        // ── Grouped list ──────────────────────────────────────────────────────
        egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            ui.spacing_mut().item_spacing = vec2(0.0, 2.0);
            let mut shown = 0;
            for group in &state.groups {
                let rows: Vec<(&str, &str, Vec<&PathBuf>)> = group
                    .sessions
                    .iter()
                    .map(|s| (s.label.as_str(), s.summary.as_str(), s.frames.iter().filter(|f| state.passes_view(f)).collect()))
                    .collect();
                if rows.iter().all(|r| r.2.is_empty()) {
                    continue;
                }
                let collapsed = self.collapsed.contains(&group.filter);
                if self.filter_header(ui, p, &group.filter, group.count, collapsed) {
                    if collapsed {
                        self.collapsed.remove(&group.filter);
                    } else {
                        self.collapsed.insert(group.filter.clone());
                    }
                }
                if collapsed {
                    continue;
                }
                for (label, summary, frames) in rows {
                    if frames.is_empty() {
                        continue;
                    }
                    session_header(ui, p, label, summary);
                    for f in frames {
                        frame_row(ui, p, state, f, actions);
                        shown += 1;
                    }
                }
            }

            if state.filter_selection.is_none() && state.list_view == ListView::All && !state.unanalyzed.is_empty() {
                session_header(ui, p, t("Analyzing…"), &tf!("{} frames", state.unanalyzed.len()));
                for f in &state.unanalyzed {
                    frame_row(ui, p, state, f, actions);
                    shown += 1;
                }
            }

            if shown == 0 {
                ui.add_space(30.0);
                ui.vertical_centered(|ui| {
                    let msg = match state.list_view {
                        ListView::Flagged => t("Nothing flagged. Nice night!"),
                        ListView::Rejected => t("No rejected frames."),
                        ListView::All => t("No frames."),
                    };
                    ui.label(egui::RichText::new(msg).font(regular(12.5)).color(p.text3));
                });
            }
            ui.add_space(8.0);
        });
    }

    /// Returns true when the header was clicked (toggle collapse).
    fn filter_header(&self, ui: &mut Ui, p: &Palette, filter: &str, count: usize, collapsed: bool) -> bool {
        let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 32.0), Sense::click());
        let painter = ui.painter();
        if resp.hovered() {
            painter.rect_filled(rect.shrink2(vec2(6.0, 1.0)), Rounding::same(6.0), p.hover);
        }
        let ir = Rect::from_center_size(pos2(rect.min.x + 22.0, rect.center().y), vec2(11.0, 11.0));
        paint_icon(painter, ir, if collapsed { Icon::ChevronRight } else { Icon::ChevronDown }, p.text3);
        let (bg, fg) = filter_colors(p, filter);
        let name = filter_display_name(filter);
        let g = painter.layout_no_wrap(name.clone(), semibold(11.0), fg);
        let chip_r = Rect::from_min_size(pos2(rect.min.x + 34.0, rect.center().y - 9.0), vec2(g.size().x + 14.0, 18.0));
        painter.rect_filled(chip_r, Rounding::same(9.0), bg);
        painter.galley(chip_r.center() - g.size() / 2.0, g, fg);
        painter.text(
            pos2(chip_r.max.x + 8.0, rect.center().y),
            Align2::LEFT_CENTER,
            crate::app::plural(count, t("frame"), t("frames")),
            regular(12.0),
            p.text2,
        );
        resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked()
    }
}

fn session_header(ui: &mut Ui, p: &Palette, label: &str, summary: &str) {
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 24.0), Sense::hover());
    let painter = ui.painter();
    let r = painter.text(pos2(rect.min.x + 18.0, rect.center().y + 2.0), Align2::LEFT_CENTER, label, semibold(11.5), p.text2);
    painter.text(pos2(r.max.x + 8.0, rect.center().y + 2.0), Align2::LEFT_CENTER, summary, regular(11.5), p.text3);
}

fn frame_row(ui: &mut Ui, p: &Palette, state: &AppState, path: &Path, actions: &mut Vec<UiAction>) {
    let width = ui.available_width();
    let (rect, resp) = ui.allocate_exact_size(vec2(width, ROW_H), Sense::click());
    let selected = state.selected_path.as_deref() == Some(path);
    if selected && state.scroll_to_selected {
        ui.scroll_to_rect(rect, None);
    }
    if resp.clicked() {
        actions.push(UiAction::SelectInList(path.to_path_buf()));
    }
    if !ui.is_rect_visible(rect) {
        return;
    }

    let painter = ui.painter();
    let row = rect.shrink2(vec2(6.0, 0.0));
    if selected {
        painter.rect(row, Rounding::same(8.0), p.accent_weak, Stroke::new(1.0_f32, p.accent.gamma_multiply(0.45)));
    } else if resp.hovered() {
        painter.rect_filled(row, Rounding::same(8.0), p.hover);
    }

    let flag = state.flags.flag(path);
    let decision = state.decisions.get(path);
    let rejected = decision == Decision::Reject;
    let flag_color = match (rejected, flag.level) {
        (true, _) => Some(p.bad),
        (false, FlagLevel::LikelyBad) => Some(p.bad),
        (false, FlagLevel::Check) => Some(p.warn),
        _ => None,
    };
    if let Some(c) = flag_color {
        painter.rect_filled(
            Rect::from_min_size(pos2(row.min.x, row.min.y + 8.0), vec2(3.0, ROW_H - 16.0)),
            Rounding::same(1.5),
            c,
        );
    }

    let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("?");
    let x = row.min.x + 14.0;
    let name_color = if rejected { p.text3 } else { p.text };
    let name_r = painter.text(pos2(x, row.min.y + 14.0), Align2::LEFT_CENTER, name, regular(12.5), name_color);
    if rejected {
        painter.line_segment([pos2(name_r.min.x, name_r.center().y + 1.0), pos2(name_r.max.x, name_r.center().y + 1.0)], Stroke::new(1.0_f32, p.text3));
    }

    // Detail line: reason when flagged, else time + FWHM.
    let meta = state.meta_map.get(path);
    let (detail, detail_color) = if meta.is_none() {
        (t("Analyzing…").to_string(), p.text3)
    } else if rejected && flag.level == FlagLevel::None {
        (t("Rejected").to_string(), p.bad)
    } else if flag.level != FlagLevel::None {
        let reason = flag.reason_short();
        let c = if flag.level == FlagLevel::LikelyBad || rejected { p.bad } else { p.warn };
        (if rejected { tf!("Rejected · {}", reason) } else { reason }, c)
    } else {
        let m = meta.unwrap();
        let mut parts = Vec::new();
        if let Some(t) = m.date_obs {
            parts.push(t.with_timezone(&chrono::Local).format("%H:%M").to_string());
        }
        if let Some(f) = m.fwhm {
            parts.push(format!("FWHM {}", Metric::Fwhm.format(f)));
        }
        (parts.join(" · "), p.text3)
    };
    painter.text(pos2(x, row.min.y + 31.0), Align2::LEFT_CENTER, detail, regular(11.5), detail_color);

    // Right side: flag badge and pending marker.
    let mut right = row.max.x - 10.0;
    if state.decisions.is_pending(path) {
        let c = pos2(right - 3.0, row.center().y);
        painter.circle_filled(c, 3.5, p.accent);
        right -= 14.0;
    }
    if !rejected && flag.level != FlagLevel::None {
        let (fg, bg) = if flag.level == FlagLevel::LikelyBad { (p.bad, p.bad_weak) } else { (p.warn, p.warn_weak) };
        let g = painter.layout_no_wrap(flag.level.label().to_string(), semibold(10.5), fg);
        let br = Rect::from_min_size(pos2(right - g.size().x - 14.0, row.center().y - 9.0), vec2(g.size().x + 14.0, 18.0));
        painter.rect_filled(br, Rounding::same(9.0), bg);
        painter.galley(br.center() - g.size() / 2.0, g, fg);
    }

    resp.on_hover_text(if state.decisions.is_pending(path) {
        tf!("{}\nChanged — will be renamed when you Apply", name)
    } else {
        name.to_string()
    });
}

impl FrameList {
    fn footer(&self, ui: &mut Ui, p: &Palette, state: &AppState, actions: &mut Vec<UiAction>) {
        let (keep, reject, flagged) = state.decision_counts();
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = 0.0;
            ui.label(egui::RichText::new(tf!("{} keep · ", keep)).font(regular(12.5)).color(p.text2));
            ui.label(egui::RichText::new(tf!("{} reject", reject)).font(regular(12.5)).color(if reject > 0 { p.bad } else { p.text2 }));
            if flagged > 0 {
                ui.label(egui::RichText::new(tf!(" · {} still flagged", flagged)).font(regular(12.5)).color(p.warn));
            }
        });
        ui.add_space(8.0);

        let likely = state.likely_bad_kept().len();
        if likely > 0 {
            let text = if likely == 1 { t("Reject the likely bad frame").to_string() } else { tf!("Reject all {} likely bad frames", likely) };
            if Btn::new(&text, Kind::Bad)
                .min_width(ui.available_width())
                .height(32.0)
                .show(ui, p)
                .on_hover_text(t("Marks every 'Likely bad' frame as Reject. Nothing is renamed until you Apply."))
                .clicked()
            {
                actions.push(UiAction::RejectAllLikelyBad);
            }
            ui.add_space(6.0);
        }

        let pending = state.decisions.pending_count();
        let text = match pending {
            0 => t("Nothing to apply").to_string(),
            1 => t("Apply 1 change…").to_string(),
            n => tf!("Apply {} changes…", n),
        };
        if Btn::new(&text, if pending > 0 { Kind::Primary } else { Kind::Secondary })
            .enabled(pending > 0)
            .min_width(ui.available_width())
            .height(36.0)
            .show(ui, p)
            .clicked()
        {
            actions.push(UiAction::RequestApply);
        }
        ui.add_space(6.0);
        ui.vertical_centered(|ui| {
            ui.label(egui::RichText::new(t("Adds BAD_ to filenames · nothing is deleted · undoable")).font(regular(11.0)).color(p.text3));
        });
        ui.label(egui::RichText::new(concat!("v", env!("CARGO_PKG_VERSION"))).font(regular(11.0)).color(p.text3));
    }
}
