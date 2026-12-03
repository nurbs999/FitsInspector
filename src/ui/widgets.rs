//! Small reusable controls: buttons, segmented controls, chips, keycaps and vector icons.
//! Icons are drawn with the painter so they never depend on font glyph coverage.
use egui::{pos2, vec2, Align2, Color32, Pos2, Rect, Response, Rounding, Sense, Shape, Stroke, Ui, Vec2};

use crate::ui::theme::{regular, semibold, Palette};

// ─── Icons ────────────────────────────────────────────────────────────────────

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Icon {
    Check,
    Cross,
    ChevronLeft,
    ChevronRight,
    ChevronDown,
    Gear,
    Sun,
    Moon,
    Folder,
    External,
    Undo,
    Dot,
    More,
}

pub fn paint_icon(painter: &egui::Painter, rect: Rect, icon: Icon, color: Color32) {
    let c = rect.center();
    let s = rect.width().min(rect.height()) / 2.0;
    let st = Stroke::new((s * 0.2).clamp(1.3, 2.0), color);
    let p = |x: f32, y: f32| pos2(c.x + x * s, c.y + y * s);
    match icon {
        Icon::Check => {
            painter.add(Shape::line(vec![p(-0.7, 0.0), p(-0.2, 0.5), p(0.75, -0.55)], st));
        }
        Icon::Cross => {
            painter.line_segment([p(-0.6, -0.6), p(0.6, 0.6)], st);
            painter.line_segment([p(0.6, -0.6), p(-0.6, 0.6)], st);
        }
        Icon::ChevronLeft => {
            painter.add(Shape::line(vec![p(0.3, -0.65), p(-0.35, 0.0), p(0.3, 0.65)], st));
        }
        Icon::ChevronRight => {
            painter.add(Shape::line(vec![p(-0.3, -0.65), p(0.35, 0.0), p(-0.3, 0.65)], st));
        }
        Icon::ChevronDown => {
            painter.add(Shape::line(vec![p(-0.55, -0.25), p(0.0, 0.3), p(0.55, -0.25)], st));
        }
        Icon::Gear => {
            painter.circle_stroke(c, s * 0.38, st);
            for k in 0..8 {
                let a = k as f32 * std::f32::consts::TAU / 8.0;
                let (sn, cs) = a.sin_cos();
                painter.line_segment([p(cs * 0.55, sn * 0.55), p(cs * 0.85, sn * 0.85)], st);
            }
        }
        Icon::Sun => {
            painter.circle_stroke(c, s * 0.38, st);
            for k in 0..8 {
                let a = k as f32 * std::f32::consts::TAU / 8.0;
                let (sn, cs) = a.sin_cos();
                painter.line_segment([p(cs * 0.62, sn * 0.62), p(cs * 0.92, sn * 0.92)], st);
            }
        }
        Icon::Moon => {
            // Crescent: a filled disc with a second disc in the background color cut out of it.
            let bg = painter.ctx().style().visuals.panel_fill;
            painter.circle_filled(c, s * 0.72, color);
            painter.circle_filled(p(0.38, -0.3), s * 0.6, bg);
        }
        Icon::Folder => {
            painter.add(Shape::closed_line(
                vec![p(-0.8, -0.55), p(-0.25, -0.55), p(-0.1, -0.35), p(0.8, -0.35), p(0.8, 0.6), p(-0.8, 0.6)],
                st,
            ));
        }
        Icon::External => {
            painter.add(Shape::line(vec![p(0.1, -0.7), p(0.7, -0.7), p(0.7, -0.1)], st));
            painter.line_segment([p(0.7, -0.7), p(-0.05, 0.05)], st);
            painter.add(Shape::line(vec![p(-0.05, -0.55), p(-0.7, -0.55), p(-0.7, 0.7), p(0.55, 0.7), p(0.55, 0.1)], st));
        }
        Icon::Undo => {
            let pts: Vec<Pos2> = (0..=16)
                .map(|i| {
                    let a = std::f32::consts::PI * (1.0 + i as f32 / 16.0 * 1.1);
                    p(0.1 + a.cos() * -0.6, 0.15 + a.sin() * 0.5)
                })
                .collect();
            painter.add(Shape::line(pts, st));
            painter.add(Shape::line(vec![p(-0.75, -0.45), p(-0.5, 0.15), p(0.05, -0.1)], st));
        }
        Icon::Dot => {
            painter.circle_filled(c, s * 0.45, color);
        }
        Icon::More => {
            for x in [-0.55, 0.0, 0.55] {
                painter.circle_filled(p(x, 0.0), s * 0.13, color);
            }
        }
    }
}

pub fn icon(ui: &mut Ui, icon: Icon, size: f32, color: Color32) -> Response {
    let (rect, resp) = ui.allocate_exact_size(Vec2::splat(size), Sense::hover());
    paint_icon(ui.painter(), rect, icon, color);
    resp
}

// ─── Buttons ──────────────────────────────────────────────────────────────────

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Primary,
    Secondary,
    Ghost,
    /// Tinted good/bad buttons for Keep / Reject.
    Good,
    Bad,
    /// Solid red: the suggested Reject.
    BadSolid,
}

pub struct Btn<'a> {
    pub text: &'a str,
    pub icon: Option<Icon>,
    pub kind: Kind,
    pub height: f32,
    pub min_width: f32,
    pub kbd: Option<&'a str>,
    pub enabled: bool,
    pub font_size: f32,
    pub active: bool,
}

impl<'a> Btn<'a> {
    pub fn new(text: &'a str, kind: Kind) -> Self {
        Self { text, icon: None, kind, height: 30.0, min_width: 0.0, kbd: None, enabled: true, font_size: 13.0, active: false }
    }
    pub fn icon(mut self, icon: Icon) -> Self {
        self.icon = Some(icon);
        self
    }
    pub fn height(mut self, h: f32) -> Self {
        self.height = h;
        self
    }
    pub fn min_width(mut self, w: f32) -> Self {
        self.min_width = w;
        self
    }
    pub fn kbd(mut self, k: &'a str) -> Self {
        self.kbd = Some(k);
        self
    }
    pub fn enabled(mut self, e: bool) -> Self {
        self.enabled = e;
        self
    }
    pub fn font_size(mut self, s: f32) -> Self {
        self.font_size = s;
        self
    }
    pub fn active(mut self, a: bool) -> Self {
        self.active = a;
        self
    }

    pub fn show(self, ui: &mut Ui, p: &Palette) -> Response {
        let font = if matches!(self.kind, Kind::Primary | Kind::Good | Kind::Bad | Kind::BadSolid) {
            semibold(self.font_size)
        } else {
            regular(self.font_size)
        };
        let (fill, fg, stroke) = match self.kind {
            Kind::Primary => (p.accent, p.on_accent, p.accent),
            Kind::Secondary => (p.surface2, p.text, p.line2),
            Kind::Ghost => (Color32::TRANSPARENT, p.text2, Color32::TRANSPARENT),
            Kind::Good => (p.good_weak, p.good, p.good.gamma_multiply(0.5)),
            Kind::Bad => (p.bad_weak, p.bad, p.bad.gamma_multiply(0.45)),
            Kind::BadSolid => (p.bad, Color32::WHITE, p.bad),
        };
        let fg = if self.active && self.kind == Kind::Ghost { p.text } else { fg };

        let galley = ui.painter().layout_no_wrap(self.text.to_string(), font, fg);
        let icon_w = if self.icon.is_some() { 14.0 + if self.text.is_empty() { 0.0 } else { 7.0 } } else { 0.0 };
        let kbd_galley = self.kbd.map(|k| ui.painter().layout_no_wrap(k.to_string(), regular(10.5), fg));
        let kbd_w = kbd_galley.as_ref().map(|g| g.size().x + 10.0 + 8.0).unwrap_or(0.0);
        let pad = if self.text.is_empty() { (self.height - 14.0) / 2.0 } else { 12.0 };
        let w = (pad * 2.0 + icon_w + galley.size().x + kbd_w).max(self.min_width);
        let sense = if self.enabled { Sense::click() } else { Sense::hover() };
        let (rect, resp) = ui.allocate_exact_size(vec2(w, self.height), sense);

        if ui.is_rect_visible(rect) {
            let hovered = resp.hovered() && self.enabled;
            let fill = if self.active && self.kind == Kind::Ghost {
                p.surface2
            } else if hovered {
                match self.kind {
                    Kind::Ghost => p.hover,
                    Kind::Secondary => p.hover,
                    _ => fill.gamma_multiply(1.15),
                }
            } else {
                fill
            };
            let alpha = if self.enabled { 1.0 } else { 0.45 };
            let painter = ui.painter();
            painter.rect(rect, Rounding::same(7.0), fill.gamma_multiply(alpha), Stroke::new(1.0_f32, stroke.gamma_multiply(alpha)));
            let content_w = icon_w + galley.size().x + kbd_w;
            let mut x = rect.center().x - content_w / 2.0;
            if let Some(ic) = self.icon {
                let ir = Rect::from_center_size(pos2(x + 7.0, rect.center().y), Vec2::splat(14.0));
                paint_icon(painter, ir, ic, fg.gamma_multiply(alpha));
                x += icon_w;
            }
            let gs = galley.size();
            painter.galley(pos2(x, rect.center().y - gs.y / 2.0), galley, fg.gamma_multiply(alpha));
            x += gs.x;
            if let Some(kg) = kbd_galley {
                let kr = Rect::from_min_size(pos2(x + 8.0, rect.center().y - 9.0), vec2(kg.size().x + 10.0, 18.0));
                painter.rect_stroke(kr, Rounding::same(4.0), Stroke::new(1.0_f32, fg.gamma_multiply(0.45 * alpha)));
                painter.galley(kr.center() - kg.size() / 2.0, kg, fg.gamma_multiply(0.85 * alpha));
            }
        }
        if self.enabled {
            resp.on_hover_cursor(egui::CursorIcon::PointingHand)
        } else {
            resp
        }
    }
}

pub fn icon_button(ui: &mut Ui, p: &Palette, icon: Icon, tooltip: &str) -> Response {
    Btn::new("", Kind::Ghost).icon(icon).height(30.0).show(ui, p).on_hover_text(tooltip)
}

// ─── Segmented control ────────────────────────────────────────────────────────

/// Pill group; returns the index that was clicked (if any).
pub fn segmented(ui: &mut Ui, p: &Palette, options: &[String], selected: Option<usize>, height: f32) -> Option<usize> {
    let font = regular(12.5);
    let galleys: Vec<_> = options
        .iter()
        .enumerate()
        .map(|(i, o)| {
            let on = Some(i) == selected;
            ui.painter().layout_no_wrap(o.clone(), if on { semibold(12.5) } else { font.clone() }, if on { p.text } else { p.text2 })
        })
        .collect();
    let pad_x = 11.0;
    let inner: f32 = galleys.iter().map(|g| g.size().x + pad_x * 2.0).sum();
    let (rect, _) = ui.allocate_exact_size(vec2(inner + 4.0, height), Sense::hover());
    let painter = ui.painter().clone();
    painter.rect(rect, Rounding::same(8.0), p.surface2, Stroke::new(1.0_f32, p.line));
    let mut x = rect.min.x + 2.0;
    let mut clicked = None;
    for (i, g) in galleys.into_iter().enumerate() {
        let w = g.size().x + pad_x * 2.0;
        let r = Rect::from_min_size(pos2(x, rect.min.y + 2.0), vec2(w, height - 4.0));
        let resp = ui.interact(r, ui.id().with(("seg", i, rect.min.x as i32, rect.min.y as i32)), Sense::click());
        if Some(i) == selected {
            painter.rect(r, Rounding::same(6.0), if p.dark { Color32::from_rgb(56, 59, 66) } else { Color32::WHITE }, Stroke::NONE);
            if !p.dark {
                painter.rect_stroke(r, Rounding::same(6.0), Stroke::new(1.0_f32, p.line));
            }
        } else if resp.hovered() {
            painter.rect_filled(r, Rounding::same(6.0), p.hover);
        }
        painter.galley(r.center() - g.size() / 2.0, g, p.text);
        if resp.clicked() {
            clicked = Some(i);
        }
        resp.on_hover_cursor(egui::CursorIcon::PointingHand);
        x += w;
    }
    clicked
}

// ─── Text bits ────────────────────────────────────────────────────────────────

pub fn chip(ui: &mut Ui, text: &str, fg: Color32, bg: Color32) -> Response {
    let g = ui.painter().layout_no_wrap(text.to_string(), semibold(11.0), fg);
    let size = g.size() + vec2(14.0, 4.0);
    let (rect, resp) = ui.allocate_exact_size(size, Sense::hover());
    ui.painter().rect_filled(rect, Rounding::same(size.y / 2.0), bg);
    ui.painter().galley(rect.center() - g.size() / 2.0, g, fg);
    resp
}

pub fn label(ui: &mut Ui, text: impl Into<String>, size: f32, color: Color32) -> Response {
    ui.label(egui::RichText::new(text.into()).font(regular(size)).color(color))
}

pub fn strong(ui: &mut Ui, text: impl Into<String>, size: f32, color: Color32) -> Response {
    ui.label(egui::RichText::new(text.into()).font(semibold(size)).color(color))
}

/// Small uppercase section caption.
pub fn caption(ui: &mut Ui, p: &Palette, text: &str) {
    ui.label(egui::RichText::new(text.to_uppercase()).font(semibold(10.5)).color(p.text3).extra_letter_spacing(0.8));
}

pub fn card<R>(ui: &mut Ui, p: &Palette, add: impl FnOnce(&mut Ui) -> R) -> R {
    egui::Frame::none()
        .fill(p.surface2)
        .stroke(Stroke::new(1.0_f32, p.line))
        .rounding(Rounding::same(10.0))
        .inner_margin(egui::Margin::same(12.0))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            add(ui)
        })
        .inner
}

pub fn paint_text(painter: &egui::Painter, pos: Pos2, anchor: Align2, text: &str, font: egui::FontId, color: Color32) -> Rect {
    painter.text(pos, anchor, text, font, color)
}

pub fn vertical_divider(ui: &mut Ui, p: &Palette, height: f32) {
    let (r, _) = ui.allocate_exact_size(vec2(1.0, height), Sense::hover());
    ui.painter().rect_filled(r, 0.0, p.line2);
}
