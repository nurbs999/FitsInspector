//! Center stage: the frame with zoom/pan, floating overlays, session strip and verdict bar.
//! The stage is always dark, whatever the app theme.
use crate::{i18n::t, tf};
use std::path::PathBuf;
use std::sync::Arc;

use egui::{pos2, vec2, Align2, Color32, Rect, Rounding, Sense, Stroke, TextureHandle, TextureOptions, Ui, Vec2};

use crate::decisions::Decision;
use crate::flagging::FlagLevel;
use crate::state::AppState;
use crate::types::{filter_display_name, DecodedImage, StfPreset};
use crate::ui::theme::{filter_tint, regular, semibold, stage, Palette, STAGE};
use crate::ui::widgets::{paint_icon, segmented, Btn, Icon, Kind};
use crate::ui::UiAction;

/// Row 1: zoom/stretch pill. Row 2: frame name or flag banner. The image starts below both.
const PILL_ROW_Y: f32 = 14.0;
const BANNER_ROW_Y: f32 = 62.0;
const TOP_RESERVE: f32 = 112.0;
const BOTTOM_RESERVE: f32 = 150.0;

pub struct Viewer {
    pub zoom: f32,
    pub pan: Vec2,
    pub fit_mode: bool,
    texture: Option<(usize, TextureHandle)>,
    hover_pixel: Option<(u32, u32, [u8; 4])>,
}

impl Default for Viewer {
    fn default() -> Self {
        Self { zoom: 1.0, pan: Vec2::ZERO, fit_mode: true, texture: None, hover_pixel: None }
    }
}

impl Viewer {
    pub fn invalidate_texture(&mut self) {
        self.texture = None;
    }

    pub fn update_texture(&mut self, ctx: &egui::Context, image: &Arc<DecodedImage>) {
        let ptr = Arc::as_ptr(image) as usize;
        if self.texture.as_ref().map(|(p, _)| *p != ptr).unwrap_or(true) {
            let handle = ctx.load_texture("current_frame", image.as_color_image(), TextureOptions::LINEAR);
            self.texture = Some((ptr, handle));
        }
    }

    pub fn one_to_one(&mut self) {
        self.fit_mode = false;
        self.zoom = 1.0;
        self.pan = Vec2::ZERO;
    }

    pub fn show(&mut self, ui: &mut Ui, state: &AppState, image: Option<&Arc<DecodedImage>>, actions: &mut Vec<UiAction>) {
        let rect = ui.available_rect_before_wrap();
        let response = ui.allocate_rect(rect, Sense::click_and_drag());
        ui.painter().rect_filled(rect, 0.0, stage::BG);
        let image_area = Rect::from_min_max(
            pos2(rect.min.x + 24.0, rect.min.y + TOP_RESERVE),
            pos2(rect.max.x - 24.0, rect.max.y - BOTTOM_RESERVE),
        );

        let showing = image.filter(|img| state.selected_path.as_ref() == Some(&img.path));
        match showing {
            Some(img) => {
                self.handle_input(ui, &response, image_area, img);
                self.paint_image(ui, rect, image_area, img);
            }
            None => {
                self.hover_pixel = None;
                let msg = if state.selected_path.is_some() { t("Loading…") } else { t("No frame selected") };
                ui.painter().text(image_area.center(), Align2::CENTER_CENTER, msg, regular(14.0), STAGE.text3);
            }
        }

        self.top_overlays(ui, rect, state, image, actions);
        self.session_strip(ui, rect, state, actions);
        self.verdict_bar(ui, rect, state, actions);
        self.pixel_readout(ui, rect);
    }

    // ── Image ────────────────────────────────────────────────────────────────

    fn fit_zoom(area: Rect, img: &DecodedImage) -> f32 {
        (area.width() / img.width as f32).min(area.height() / img.height as f32).max(0.01)
    }

    fn handle_input(&mut self, ui: &mut Ui, response: &egui::Response, area: Rect, img: &DecodedImage) {
        let fit = Self::fit_zoom(area, img);
        if response.dragged() {
            self.fit_mode = false;
            self.pan += response.drag_delta();
        }
        let scroll = ui.input(|i| i.raw_scroll_delta.y);
        if scroll != 0.0 && response.hovered() {
            self.fit_mode = false;
            let factor = if scroll > 0.0 { 1.15 } else { 1.0 / 1.15 };
            let new_zoom = (self.zoom * factor).clamp(fit, 30.0);
            if let Some(mouse) = ui.input(|i| i.pointer.hover_pos()) {
                let center = area.center() + self.pan;
                let ratio = new_zoom / self.zoom;
                self.pan -= (mouse - center) * (ratio - 1.0);
            }
            self.zoom = new_zoom;
        }
        if self.fit_mode {
            self.zoom = fit;
            self.pan = Vec2::ZERO;
        } else {
            self.zoom = self.zoom.clamp(fit, 30.0);
            let (dw, dh) = (img.width as f32 * self.zoom, img.height as f32 * self.zoom);
            let lim_x = ((dw - area.width()) / 2.0).max(0.0);
            let lim_y = ((dh - area.height()) / 2.0).max(0.0);
            self.pan.x = self.pan.x.clamp(-lim_x, lim_x);
            self.pan.y = self.pan.y.clamp(-lim_y, lim_y);
        }
    }

    fn paint_image(&mut self, ui: &mut Ui, clip: Rect, area: Rect, img: &DecodedImage) {
        let painter = ui.painter_at(clip);
        let size = vec2(img.width as f32 * self.zoom, img.height as f32 * self.zoom);
        let dest = Rect::from_center_size(area.center() + self.pan, size);
        if let Some((_, handle)) = &self.texture {
            painter.image(handle.id(), dest, Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), Color32::WHITE);
        }
        self.hover_pixel = None;
        if let Some(mouse) = ui.input(|i| i.pointer.hover_pos()) {
            if dest.contains(mouse) && clip.contains(mouse) {
                let px = (((mouse.x - dest.min.x) / dest.width()) * img.width as f32).clamp(0.0, img.width as f32 - 1.0) as u32;
                let py = (((mouse.y - dest.min.y) / dest.height()) * img.height as f32).clamp(0.0, img.height as f32 - 1.0) as u32;
                let idx = ((py * img.width + px) * 4) as usize;
                if idx + 3 < img.pixels.len() {
                    self.hover_pixel = Some((px, py, [img.pixels[idx], img.pixels[idx + 1], img.pixels[idx + 2], img.pixels[idx + 3]]));
                }
            }
        }
    }

    // ── Overlays ─────────────────────────────────────────────────────────────

    fn overlay_frame() -> egui::Frame {
        egui::Frame::none()
            .fill(stage::OVERLAY)
            .stroke(Stroke::new(1.0_f32, stage::OVERLAY_LINE))
            .rounding(Rounding::same(10.0))
            .inner_margin(egui::Margin::symmetric(10.0, 6.0))
    }

    fn top_overlays(&mut self, ui: &mut Ui, rect: Rect, state: &AppState, image: Option<&Arc<DecodedImage>>, actions: &mut Vec<UiAction>) {
        let p = STAGE;
        // Left: flag banner, or the frame name when nothing is wrong.
        if let Some(path) = &state.selected_path {
            let flag = state.flags.flag(path);
            let decision = state.decisions.get(path);
            let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("?").to_string();
            let frames = state.visible_frames();
            let pos = frames.iter().position(|f| f == path).map(|i| format!("{} of {}", i + 1, frames.len()));

            // Own row below the pill row, so long reasons never run under the controls.
            let mut ui_l = ui.new_child(egui::UiBuilder::new().max_rect(Rect::from_min_size(
                rect.min + vec2(16.0, BANNER_ROW_Y),
                vec2(rect.width() - 32.0, 40.0),
            )));
            let (fill, stroke) = match (decision, flag.level) {
                (Decision::Reject, _) => (Color32::from_rgba_premultiplied(64, 18, 20, 235), p.bad.gamma_multiply(0.6)),
                (_, FlagLevel::LikelyBad) => (Color32::from_rgba_premultiplied(64, 18, 20, 235), p.bad.gamma_multiply(0.6)),
                (_, FlagLevel::Check) => (Color32::from_rgba_premultiplied(56, 40, 10, 235), p.warn.gamma_multiply(0.6)),
                _ => (stage::OVERLAY, stage::OVERLAY_LINE),
            };
            Self::overlay_frame().fill(fill).stroke(Stroke::new(1.0_f32, stroke)).show(&mut ui_l, |ui| {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 6.0;
                    if decision == Decision::Reject {
                        paint_dot(ui, p.bad);
                        ui.label(egui::RichText::new(t("Rejected")).font(semibold(13.0)).color(p.text));
                        let why = if state.decisions.is_pending(path) { t("will be renamed to BAD_… on Apply") } else { t("already renamed BAD_ on disk") };
                        ui.label(egui::RichText::new(format!("— {}", why)).font(regular(13.0)).color(p.text2));
                    } else if flag.level != FlagLevel::None {
                        paint_dot(ui, if flag.level == FlagLevel::LikelyBad { p.bad } else { p.warn });
                        ui.label(egui::RichText::new(flag.level.label()).font(semibold(13.0)).color(p.text));
                        ui.add(egui::Label::new(egui::RichText::new(format!("— {}", flag.reason_sentence())).font(regular(13.0)).color(p.text2)).truncate());
                    } else {
                        ui.label(egui::RichText::new(&name).font(semibold(13.0)).color(p.text));
                        if let Some(pos) = &pos {
                            ui.label(egui::RichText::new(format!("· {}", pos)).font(regular(13.0)).color(p.text3));
                        }
                    }
                });
            });
        }

        // Right: zoom + stretch pill.
        let pill_w = 560.0;
        let mut ui_r = ui.new_child(egui::UiBuilder::new().max_rect(Rect::from_min_size(pos2(rect.max.x - pill_w - 16.0, rect.min.y + PILL_ROW_Y), vec2(pill_w, 40.0))));
        ui_r.with_layout(egui::Layout::right_to_left(egui::Align::Min), |ui| {
            Self::overlay_frame().inner_margin(egui::Margin::same(4.0)).show(ui, |ui| {
                ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                    ui.spacing_mut().item_spacing.x = 2.0;
                    if Btn::new("−", Kind::Ghost).height(28.0).show(ui, &p).on_hover_text(t("Zoom out")).clicked() {
                        self.fit_mode = false;
                        self.zoom /= 1.25;
                    }
                    ui.add_sized([46.0, 28.0], egui::Label::new(egui::RichText::new(format!("{:.0}%", self.zoom * 100.0)).font(regular(12.5)).color(p.text)));
                    if Btn::new("+", Kind::Ghost).height(28.0).show(ui, &p).on_hover_text(t("Zoom in")).clicked() {
                        self.fit_mode = false;
                        self.zoom = (self.zoom * 1.25).min(30.0);
                    }
                    sep(ui);
                    if Btn::new(t("Fit"), Kind::Ghost).height(28.0).active(self.fit_mode).show(ui, &p).on_hover_text(t("Fit to window (F)")).clicked() {
                        self.fit_mode = true;
                    }
                    let is_one = !self.fit_mode && (self.zoom - 1.0).abs() < 0.01;
                    if Btn::new("1:1", Kind::Ghost).height(28.0).active(is_one).show(ui, &p).on_hover_text("100% (1)").clicked() {
                        self.one_to_one();
                    }
                    sep(ui);
                    ui.label(egui::RichText::new("Stretch").font(regular(12.0)).color(p.text3));
                    let options: Vec<String> = StfPreset::ALL.iter().map(|s| s.label().to_string()).collect();
                    let sel = StfPreset::ALL.iter().position(|s| *s == state.settings.stf_preset);
                    if let Some(i) = segmented(ui, &p, &options, sel, 28.0) {
                        actions.push(UiAction::SetStretch(StfPreset::ALL[i]));
                    }
                    // Set Ref: this frame defines the shared stretch of its filter.
                    if let Some(img) = image.filter(|img| state.selected_path.as_ref() == Some(&img.path)) {
                        let filter = filter_display_name(&img.filter_key);
                        let is_ref = state.stf_registry.reference_path(&img.filter_key).as_ref() == Some(&img.path);
                        sep(ui);
                        if is_ref {
                            Btn::new("Ref", Kind::Ghost)
                                .icon(Icon::Check)
                                .height(28.0)
                                .active(true)
                                .show(ui, &p)
                                .on_hover_text(tf!("This frame sets the stretch for all {} frames.", filter));
                        } else if Btn::new(t("Set Ref"), Kind::Ghost)
                            .height(28.0)
                            .show(ui, &p)
                            .on_hover_text(tf!(
                                "Use this frame's stretch for all {} frames, so they are compared with the same stretch.",
                                filter
                            ))
                            .clicked()
                        {
                            actions.push(UiAction::UseStretchForFilter);
                        }
                    }
                });
            });
        });
    }

    fn session_strip(&self, ui: &mut Ui, rect: Rect, state: &AppState, actions: &mut Vec<UiAction>) {
        let p = STAGE;
        // Grouped like the frame list: filter → session → time.
        let segments = state.frame_segments();
        let total: usize = segments.iter().map(|s| s.2.len()).sum();
        if total == 0 {
            return;
        }
        let strip = Rect::from_min_max(pos2(rect.min.x + 24.0, rect.max.y - 136.0), pos2(rect.max.x - 24.0, rect.max.y - 84.0));
        let painter = ui.painter();
        painter.rect(strip, Rounding::same(10.0), stage::OVERLAY, Stroke::new(1.0_f32, stage::OVERLAY_LINE));

        let inner = strip.shrink2(vec2(12.0, 8.0));
        let session_gap = 8.0;
        let filter_gap = 22.0;
        let total_gap: f32 = segments
            .windows(2)
            .map(|w| if w[0].0 == w[1].0 { session_gap } else { filter_gap })
            .sum();
        let bar_w = ((inner.width() - total_gap) / total as f32).max(0.5);
        let bar_gap = if bar_w > 5.0 { 2.0 } else if bar_w > 2.5 { 1.0 } else { 0.0 };
        let bar_top = inner.min.y + 13.0;
        let bar_bottom = inner.max.y;
        let bar_h = bar_bottom - bar_top;

        let hover = ui.input(|i| i.pointer.hover_pos());
        let clicked = ui.input(|i| i.pointer.primary_clicked());
        let mut x = inner.min.x;
        let mut hovered: Option<&PathBuf> = None;
        let show_filter = state.filter_selection.is_none();
        // Faint background in the filter's own color behind each filter group. The shape slot is
        // reserved before the bars and filled once the group's width is known.
        let mut group: Option<(egui::layers::ShapeIdx, f32, &str)> = None;
        let close_group = |group: &mut Option<(egui::layers::ShapeIdx, f32, &str)>, end_x: f32| {
            if let Some((idx, start, f)) = group.take() {
                if let Some(tint) = filter_tint(f, true) {
                    let r = Rect::from_min_max(pos2(start - 6.0, strip.min.y + 3.0), pos2(end_x + 6.0, strip.max.y - 3.0));
                    painter.set(idx, egui::Shape::rect_filled(r, Rounding::same(7.0), tint));
                }
            }
        };
        for (si, (filter, session, list)) in segments.iter().enumerate() {
            let first_of_filter = si == 0 || segments[si - 1].0 != *filter;
            if si > 0 {
                if first_of_filter {
                    close_group(&mut group, x);
                }
                x += if segments[si - 1].0 == *filter { session_gap } else { filter_gap };
            }
            if first_of_filter {
                group = Some((painter.add(egui::Shape::Noop), x, filter.as_str()));
            }
            let date = if *session == crate::state::UNKNOWN_SESSION { "—" } else { state.session_short_label(*session) };
            let label = if show_filter && first_of_filter {
                format!("{} · {}", filter_display_name(filter), date)
            } else {
                date.to_string()
            };
            let seg_w = bar_w * list.len() as f32;
            // Narrow segments fall back to the filter name alone, so every filter stays labelled.
            let short = (show_filter && first_of_filter).then(|| filter_display_name(filter));
            for text in std::iter::once(label).chain(short) {
                let g = painter.layout_no_wrap(text, regular(10.5), p.text3);
                if g.size().x <= seg_w + 4.0 || si == 0 {
                    painter.galley(pos2(x, inner.min.y + 3.0 - g.size().y / 2.0), g, p.text3);
                    break;
                }
            }
            for f in list {
                let flag = state.flags.flag(f);
                let decision = state.decisions.get(f);
                let q = flag.quality();
                let h = (bar_h * q).max(3.0);
                let r = Rect::from_min_max(pos2(x, bar_bottom - h), pos2(x + (bar_w - bar_gap).max(0.5), bar_bottom));
                let color = if decision == Decision::Reject {
                    p.bad.gamma_multiply(0.35)
                } else {
                    match flag.level {
                        FlagLevel::LikelyBad => p.bad,
                        FlagLevel::Check => p.warn,
                        FlagLevel::None => Color32::from_rgb(70, 74, 82),
                    }
                };
                painter.rect_filled(r, Rounding::same(1.5), color);
                if state.selected_path.as_ref() == Some(f) {
                    let sel = Rect::from_min_max(pos2(r.min.x - 1.5, bar_top - 2.0), pos2(r.max.x + 1.5, bar_bottom + 2.0));
                    painter.rect_stroke(sel, Rounding::same(2.0), Stroke::new(1.5_f32, Color32::WHITE));
                }
                let hit = Rect::from_min_max(pos2(x, bar_top), pos2(x + bar_w, bar_bottom));
                if hover.map(|h| hit.contains(h)).unwrap_or(false) {
                    hovered = Some(f);
                }
                x += bar_w;
            }
        }
        close_group(&mut group, x);
        if let Some(f) = hovered {
            let name = f.file_name().and_then(|n| n.to_str()).unwrap_or("?");
            let flag = state.flags.flag(f);
            let tip = if flag.level == FlagLevel::None { name.to_string() } else { format!("{}\n{}", name, flag.reason_short()) };
            let resp = ui.interact(strip, ui.id().with("strip"), Sense::click());
            resp.on_hover_text_at_pointer(tip);
            if clicked {
                actions.push(UiAction::Select(f.clone()));
            }
        }
    }

    fn verdict_bar(&self, ui: &mut Ui, rect: Rect, state: &AppState, actions: &mut Vec<UiAction>) {
        let p = STAGE;
        let Some(path) = state.selected_path.as_ref() else { return };
        let decision = state.decisions.get(path);
        let flag = state.flags.level(path);
        let w = 620.0;
        let bar = Rect::from_center_size(pos2(rect.center().x, rect.max.y - 44.0), vec2(w, 60.0));
        let mut child = ui.new_child(egui::UiBuilder::new().max_rect(bar));
        child.vertical_centered(|ui| {
            Self::overlay_frame().inner_margin(egui::Margin::same(8.0)).show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 8.0;
                    if Btn::new("", Kind::Secondary).icon(Icon::ChevronLeft).height(44.0).show(ui, &p).on_hover_text(t("Previous frame (↑)")).clicked() {
                        actions.push(UiAction::Prev);
                    }
                    let keep_kind = Kind::Good;
                    if Btn::new(t("Keep"), keep_kind).icon(Icon::Check).kbd("K").height(44.0).min_width(130.0).font_size(15.0).show(ui, &p).clicked() {
                        actions.push(UiAction::Decide(Decision::Keep));
                    }
                    let (reject_kind, reject_text) = match decision {
                        Decision::Reject => (Kind::BadSolid, t("Rejected")),
                        Decision::Keep if flag == FlagLevel::LikelyBad => (Kind::BadSolid, t("Reject")),
                        _ => (Kind::Bad, t("Reject")),
                    };
                    let tip = if decision == Decision::Keep && flag == FlagLevel::LikelyBad { t("Suggested: this frame looks bad") } else { t("Reject this frame (X)") };
                    if Btn::new(reject_text, reject_kind).icon(Icon::Cross).kbd("X").height(44.0).min_width(140.0).font_size(15.0).show(ui, &p).on_hover_text(tip).clicked() {
                        actions.push(UiAction::Decide(Decision::Reject));
                    }
                    if Btn::new("", Kind::Secondary).icon(Icon::ChevronRight).height(44.0).show(ui, &p).on_hover_text(t("Next frame (Space / ↓)")).clicked() {
                        actions.push(UiAction::Next);
                    }
                    sep_h(ui, 28.0);
                    let any_flagged = state.next_flagged().is_some();
                    let nf = Btn::new(t("Next flagged"), Kind::Ghost).kbd("N").height(44.0).enabled(any_flagged).show(ui, &p);
                    if nf.clicked() {
                        actions.push(UiAction::NextFlagged);
                    }
                });
            });
        });
    }

    fn pixel_readout(&self, ui: &mut Ui, rect: Rect) {
        let Some((x, y, rgba)) = self.hover_pixel else { return };
        let p = STAGE;
        let text = format!("x {}  y {}   R {}  G {}  B {}", x, y, rgba[0], rgba[1], rgba[2]);
        let painter = ui.painter();
        let g = painter.layout_no_wrap(text, regular(11.5), p.text2);
        let r = Rect::from_min_size(pos2(rect.min.x + 24.0, rect.max.y - 136.0 - 34.0), g.size() + vec2(36.0, 12.0));
        painter.rect(r, Rounding::same(7.0), stage::OVERLAY, Stroke::new(1.0_f32, stage::OVERLAY_LINE));
        painter.circle_filled(pos2(r.min.x + 13.0, r.center().y), 5.0, Color32::from_rgb(rgba[0], rgba[1], rgba[2]));
        painter.circle_stroke(pos2(r.min.x + 13.0, r.center().y), 5.0, Stroke::new(1.0_f32, p.text3));
        painter.galley(pos2(r.min.x + 26.0, r.center().y - g.size().y / 2.0), g, p.text2);
    }
}

fn paint_dot(ui: &mut Ui, color: Color32) {
    let (r, _) = ui.allocate_exact_size(vec2(10.0, 16.0), Sense::hover());
    ui.painter().circle_filled(r.center(), 4.0, color);
}

fn sep(ui: &mut Ui) {
    sep_h(ui, 18.0);
}

fn sep_h(ui: &mut Ui, h: f32) {
    ui.add_space(4.0);
    let (r, _) = ui.allocate_exact_size(vec2(1.0, h), Sense::hover());
    ui.painter().rect_filled(r, 0.0, stage::OVERLAY_LINE);
    ui.add_space(4.0);
}

/// Start screen shown before a folder is open: one drop zone and the recent folders.
pub fn start_screen(ui: &mut Ui, p: &Palette, recent: &[PathBuf], actions: &mut Vec<UiAction>) {
    let rect = ui.available_rect_before_wrap();
    ui.painter().rect_filled(rect, 0.0, p.bg);
    ui.painter().text(rect.left_bottom() + vec2(14.0, -12.0), Align2::LEFT_BOTTOM, concat!("v", env!("CARGO_PKG_VERSION")), regular(11.0), p.text3);
    let zone = Rect::from_center_size(rect.center() - vec2(0.0, 40.0), vec2(560.0_f32.min(rect.width() - 48.0), 240.0));
    let resp = ui.interact(zone, ui.id().with("drop_zone"), Sense::click());
    let dragging_files = ui.ctx().input(|i| !i.raw.hovered_files.is_empty());
    let hot = resp.hovered() || dragging_files;
    let painter = ui.painter();
    painter.rect(zone, Rounding::same(16.0), if hot { p.accent_weak } else { p.surface }, Stroke::new(1.5_f32, if hot { p.accent } else { p.line2 }));
    // Dashed inner outline
    let inner = zone.shrink(10.0);
    let dash = |a: egui::Pos2, b: egui::Pos2| painter.add(egui::Shape::dashed_line(&[a, b], Stroke::new(1.0_f32, p.line2), 6.0, 5.0));
    dash(inner.left_top(), inner.right_top());
    dash(inner.right_top(), inner.right_bottom());
    dash(inner.right_bottom(), inner.left_bottom());
    dash(inner.left_bottom(), inner.left_top());

    let ic = Rect::from_center_size(zone.center() - vec2(0.0, 46.0), vec2(40.0, 40.0));
    paint_icon(painter, ic, Icon::Folder, if hot { p.accent } else { p.text2 });
    painter.text(zone.center() + vec2(0.0, 6.0), Align2::CENTER_CENTER, t("Drop a folder here or click to open"), semibold(17.0), p.text);
    painter.text(
        zone.center() + vec2(0.0, 34.0),
        Align2::CENTER_CENTER,
        t("FITS and XISF light frames · subfolders included"),
        regular(13.0),
        p.text3,
    );
    if resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
        actions.push(UiAction::OpenFolderDialog);
    }

    if !recent.is_empty() {
        let list = Rect::from_min_size(pos2(zone.min.x, zone.max.y + 28.0), vec2(zone.width(), 30.0 * recent.len() as f32 + 30.0));
        let mut child = ui.new_child(egui::UiBuilder::new().max_rect(list));
        crate::ui::widgets::caption(&mut child, p, t("Recent folders"));
        child.add_space(4.0);
        for folder in recent {
            let name = folder.file_name().and_then(|n| n.to_str()).unwrap_or("?").to_string();
            let (r, resp) = child.allocate_exact_size(vec2(list.width(), 28.0), Sense::click());
            if resp.hovered() {
                child.painter().rect_filled(r, Rounding::same(6.0), p.hover);
            }
            let ir = Rect::from_center_size(pos2(r.min.x + 14.0, r.center().y), vec2(14.0, 14.0));
            paint_icon(child.painter(), ir, Icon::Folder, p.text3);
            let nr = child.painter().text(pos2(r.min.x + 30.0, r.center().y), Align2::LEFT_CENTER, &name, semibold(13.0), p.text);
            child.painter().text(pos2(nr.max.x + 10.0, r.center().y), Align2::LEFT_CENTER, folder.display().to_string(), regular(12.0), p.text3);
            if resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                actions.push(UiAction::OpenFolder(folder.clone()));
            }
        }
    }
}
