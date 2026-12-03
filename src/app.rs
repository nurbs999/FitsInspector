//! Main eframe application: owns state, background workers and the two windows (main + Analyze).
//! Panels only read state and emit `UiAction`s; `apply_action` is the single place that changes state.
use crate::{i18n::t, tf};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use chrono::Timelike;
use crossbeam_channel::{unbounded, Receiver, Sender};
use egui::{vec2, Align2, Key, Rect, Rounding, Sense, Stroke};

use crate::cache::ImageCache;
use crate::decisions::{Decision, Rename};
use crate::preload::{decode_stretch_and_cache, Preloader};
use crate::scanner::{build_file_tree, scan_headers_async};
use crate::settings_store;
use crate::state::AppState;
use crate::types::{plausible_geometry, AppMsg, AppSettings, DecodedImage};
use crate::ui::analyze::{filter_selector, AnalyzeView};
use crate::ui::frame_list::FrameList;
use crate::ui::theme::{self, regular, semibold, Palette};
use crate::ui::viewer::{start_screen, Viewer};
use crate::ui::widgets::{icon_button, paint_icon, Btn, Icon, Kind};
use crate::ui::{inspector, settings_dialog, UiAction};

struct Toast {
    text: String,
    undo: bool,
    error: bool,
    until: Instant,
}

pub struct FitsInspectorApp {
    state: AppState,
    cache: Arc<ImageCache>,
    preloader: Preloader,
    msg_tx: Sender<AppMsg>,
    msg_rx: Receiver<AppMsg>,

    viewer: Viewer,
    frame_list: FrameList,
    analyze: AnalyzeView,
    settings_open: bool,
    /// Renames waiting for confirmation in the Apply dialog.
    confirm_apply: Option<Vec<Rename>>,
    toast: Option<Toast>,
    /// Manual light/dark choice for this run (`Some(true)` = light). Overrides Auto.
    theme_override: Option<bool>,
    applied_light: Option<bool>,
    saved_settings: AppSettings,
    current_image: Option<Arc<DecodedImage>>,
    /// Viewport builder of the open Analyze window (see the comment where it is created).
    analyze_builder: Option<egui::ViewportBuilder>,
    last_settings_save: Instant,
    /// `--window-size`: both windows have exactly this content size (screen pixels) and cannot be resized.
    fixed_window_size: Option<[u32; 2]>,
}

impl FitsInspectorApp {
    /// `cli.folder` is opened right away; `cli.window_size` fixes the size of both windows.
    pub fn new(cc: &eframe::CreationContext<'_>, cli: crate::cli::CliArgs) -> Self {
        theme::install_fonts(&cc.egui_ctx);

        let settings = settings_store::load();
        let (msg_tx, msg_rx) = unbounded::<AppMsg>();
        let cache = Arc::new(ImageCache::new(128));
        let state = AppState::with_settings(settings.clone());
        let preloader = Preloader::new(Arc::clone(&cache), msg_tx.clone(), Arc::clone(&state.stf_registry), None);

        let mut app = Self {
            state,
            cache,
            preloader,
            msg_tx,
            msg_rx,
            viewer: Viewer::default(),
            frame_list: FrameList::default(),
            analyze: AnalyzeView::default(),
            settings_open: false,
            confirm_apply: None,
            toast: None,
            theme_override: None,
            applied_light: None,
            saved_settings: settings,
            current_image: None,
            analyze_builder: None,
            last_settings_save: Instant::now(),
            fixed_window_size: cli.window_size,
        };
        if let Some(folder) = cli.folder.clone() {
            if folder.is_dir() {
                app.open_folder(folder);
            } else {
                app.toast(tf!("Folder not found: {}", folder.display()), false, true);
            }
        }
        if let Some(e) = cli.errors.first() {
            app.toast(e.clone(), false, true);
        }
        app
    }

    // ── Folder & selection ───────────────────────────────────────────────────

    fn open_folder(&mut self, folder: PathBuf) {
        let files = build_file_tree(&folder).all_file_paths();
        self.state.reset_for_folder(folder.clone(), files);
        self.state.settings.remember_folder(&folder);
        self.state.scanning = true;

        // Bump the STF generation before clearing the cache so no in-flight decode caches an old stretch.
        self.state.stf_registry.reset();
        self.cache.clear();
        self.current_image = None;
        self.viewer.fit_mode = true;
        self.confirm_apply = None;

        self.state.refresh_derived();
        if let Some(first) = self.state.files.first().cloned() {
            self.select(first);
        }
        let files = self.state.files.clone();
        self.preloader.enqueue_all_background(&files, &self.state.settings);
        scan_headers_async(folder, self.msg_tx.clone());
    }

    fn select(&mut self, path: PathBuf) {
        self.state.select(path.clone());
        if let Some(cached) = self.cache.get(&path) {
            self.current_image = Some(cached);
        } else {
            self.preloader.enqueue_high_priority(path.clone(), &self.state.settings);
        }
        let order = self.state.visible_frames();
        if let Some(idx) = order.iter().position(|p| *p == path) {
            self.preloader.preload_window(&order, idx, &self.state.settings);
        }
    }

    /// Shows the selected frame again after it was renamed on disk.
    fn reload_selection(&mut self) {
        if let Some(sel) = self.state.selected_path.clone() {
            self.select(sel);
        }
    }

    /// Keeps a valid selection after the visible list changed.
    fn ensure_selection_visible(&mut self) {
        let visible = self.state.visible_frames();
        let ok = self.state.selected_path.as_ref().map(|s| visible.contains(s)).unwrap_or(false);
        if !ok {
            if let Some(first) = visible.first().cloned() {
                self.select(first);
            }
        }
    }

    /// Re-stretches everything after a shared STF change (preset, preset values, reference frame, debayer).
    fn on_stf_changed(&mut self) {
        self.state.stf_registry.set_target_bg(self.state.settings.target_background());
        self.cache.clear();
        self.viewer.invalidate_texture();
        if let Some(path) = self.state.selected_path.clone() {
            if let Ok(img) = decode_stretch_and_cache(
                &path,
                self.state.settings.debayer_algorithm,
                &self.state.stf_registry,
                &self.cache,
            ) {
                self.current_image = Some(img);
            }
            let order = self.state.visible_frames();
            if let Some(idx) = order.iter().position(|p| *p == path) {
                self.preloader.preload_window(&order, idx, &self.state.settings);
            }
        }
        let files = self.state.files.clone();
        self.preloader.enqueue_all_background(&files, &self.state.settings);
    }

    fn toast(&mut self, text: impl Into<String>, undo: bool, error: bool) {
        self.toast = Some(Toast {
            text: text.into(),
            undo,
            error,
            until: Instant::now() + Duration::from_secs(if undo { 12 } else { 6 }),
        });
    }

    // ── Actions ──────────────────────────────────────────────────────────────

    fn apply_action(&mut self, action: UiAction) {
        log::debug!("UI action: {:?}", action);
        match action {
            UiAction::Select(p) => self.select(p),
            UiAction::SelectInList(p) => {
                self.select(p);
                self.state.scroll_to_selected = false;
            }
            UiAction::Next => {
                if let Some(p) = self.state.next_frame() {
                    self.select(p);
                }
            }
            UiAction::Prev => {
                if let Some(p) = self.state.prev_frame() {
                    self.select(p);
                }
            }
            UiAction::NextFlagged => match self.state.next_flagged() {
                Some(p) => self.select(p),
                None => self.toast(t("No flagged frames left to check."), false, false),
            },
            UiAction::Decide(d) => {
                if let Some(p) = self.state.selected_path.clone() {
                    self.state.set_decision(&p, d);
                }
            }
            UiAction::DecidePath(p, d) => self.state.set_decision(&p, d),
            UiAction::RejectAllLikelyBad => {
                let frames = self.state.likely_bad_kept();
                for p in &frames {
                    self.state.set_decision(p, Decision::Reject);
                }
                self.toast(tf!("{} marked Reject. Nothing is renamed until you Apply.", plural(frames.len(), t("frame"), t("frames"))), false, false);
            }
            UiAction::RequestApply => {
                let plans = self.state.decisions.pending_renames();
                if !plans.is_empty() {
                    self.confirm_apply = Some(plans);
                }
            }
            UiAction::Undo => {
                let outcome = self.state.undo_last_apply();
                for r in &outcome.done {
                    self.cache.remove(&r.from);
                }
                self.state.mark_dirty();
                self.reload_selection();
                if outcome.failed.is_empty() {
                    self.toast(tf!("Undone: {} back to the old name.", plural(outcome.done.len(), t("file is"), t("files are"))), false, false);
                } else {
                    self.toast(tf!("Undo failed for {} files: {}", outcome.failed.len(), outcome.failed[0].1), false, true);
                }
            }
            UiAction::OpenFolderDialog => {
                if let Some(folder) = rfd::FileDialog::new().pick_folder() {
                    self.open_folder(folder);
                }
            }
            UiAction::OpenFolder(folder) => {
                if folder.is_dir() {
                    self.open_folder(folder);
                } else {
                    self.state.settings.recent_folders.retain(|f| *f != folder);
                    self.toast(tf!("Folder not found: {}", folder.display()), false, true);
                }
            }
            UiAction::SetFilter(f) => {
                self.state.set_filter_selection(f);
                self.ensure_selection_visible();
            }
            UiAction::SetListView(v) => {
                self.state.list_view = v;
                self.ensure_selection_visible();
            }
            UiAction::ToggleAnalyze => self.analyze.open = !self.analyze.open,
            UiAction::OpenSettings => self.settings_open = true,
            UiAction::ToggleTheme => {
                let light = self.applied_light.unwrap_or(false);
                self.theme_override = Some(!light);
            }
            UiAction::UseStretchForFilter => {
                if let Some(img) = self.current_image.clone() {
                    self.state.stf_registry.set_reference(&img.filter_key, &img.path, img.raw_median, img.raw_mad);
                    self.on_stf_changed();
                }
            }
            UiAction::SetStretch(preset) => self.state.settings.stf_preset = preset,
            UiAction::StfChanged => self.on_stf_changed(),
            UiAction::SetLimit(filter, metric, value) => {
                match value {
                    Some(v) => self.state.user_limits.set(&filter, metric, v),
                    None => self.state.user_limits.clear(&filter, metric),
                }
                self.state.mark_dirty();
            }
            UiAction::ClearCache => {
                self.cache.clear();
                self.toast(t("Image cache cleared."), false, false);
            }
            UiAction::Fit => self.viewer.fit_mode = true,
            UiAction::OneToOne => self.viewer.one_to_one(),
        }
    }

    fn confirm_apply_now(&mut self) {
        self.confirm_apply = None;
        let outcome = self.state.apply_decisions();
        for r in &outcome.done {
            self.cache.remove(&r.from);
        }
        self.state.mark_dirty();
        self.reload_selection();
        let done = plural(outcome.done.len(), t("file"), t("files"));
        if outcome.failed.is_empty() {
            self.toast(tf!("Renamed {}.", done), !outcome.done.is_empty(), false);
        } else {
            self.toast(
                tf!("Renamed {}, {} failed: {}", done, outcome.failed.len(), outcome.failed[0].1),
                !outcome.done.is_empty(),
                true,
            );
        }
    }

    // ── Background messages & input ──────────────────────────────────────────

    fn handle_background_messages(&mut self, ctx: &egui::Context) {
        let mut repaint = false;
        while let Ok(msg) = self.msg_rx.try_recv() {
            repaint = true;
            match msg {
                AppMsg::HeaderScanned(meta) => self.state.add_meta(meta),
                AppMsg::ScanProgress { scanned, total, .. } => {
                    self.state.scanned_count = scanned;
                    self.state.total_to_scan = total;
                }
                AppMsg::ScanFinished { .. } => {
                    self.state.scanning = false;
                    self.state.mark_dirty();
                    let files = self.state.files.clone();
                    self.preloader.enqueue_all_background(&files, &self.state.settings);
                }
                AppMsg::ImageDecoded(decoded) => {
                    if self.state.selected_path.as_ref() == Some(&decoded.path) {
                        self.current_image = Some(decoded);
                    }
                }
                AppMsg::ImageReady(path) => {
                    if self.state.selected_path.as_ref() == Some(&path) {
                        if let Some(cached) = self.cache.get(&path) {
                            self.current_image = Some(cached);
                        }
                    }
                }
                AppMsg::DecodeFailed { path, error } => {
                    if self.state.selected_path.as_ref() == Some(&path) {
                        self.toast(tf!("Could not read this frame: {}", error), false, true);
                    }
                }
            }
        }
        if repaint {
            ctx.request_repaint();
        }
    }

    fn handle_dropped_files(&mut self, ctx: &egui::Context) {
        let dropped = ctx.input(|i| i.raw.dropped_files.clone());
        for file in dropped {
            if let Some(path) = file.path {
                if path.is_dir() {
                    self.open_folder(path);
                } else if let Some(parent) = path.parent() {
                    self.open_folder(parent.to_path_buf());
                    self.select(path);
                }
                break;
            }
        }
    }

    fn update_theme(&mut self, ctx: &egui::Context) {
        let hour = chrono::Local::now().hour();
        let light = self.theme_override.unwrap_or_else(|| self.state.settings.is_light_at_hour(hour));
        if self.applied_light != Some(light) {
            theme::apply(ctx, light);
            self.applied_light = Some(light);
        }
        // Re-check the clock regularly so Auto switches without user input.
        ctx.request_repaint_after(Duration::from_secs(30));
    }

    fn persist_settings(&mut self) {
        // At most one write per second (window drags change the geometry every frame);
        // the final state is written in `on_exit`.
        if self.state.settings != self.saved_settings && self.last_settings_save.elapsed() >= Duration::from_secs(1) {
            self.last_settings_save = Instant::now();
            if self.state.settings.time_gap_threshold_mins != self.saved_settings.time_gap_threshold_mins {
                self.state.mark_dirty();
            }
            if self.state.settings.theme_mode != self.saved_settings.theme_mode
                || self.state.settings.light_from_hour != self.saved_settings.light_from_hour
                || self.state.settings.light_until_hour != self.saved_settings.light_until_hour
            {
                // An explicit settings change wins over the temporary toggle.
                self.theme_override = None;
            }
            settings_store::save(&self.state.settings);
            self.saved_settings = self.state.settings.clone();
        }
    }

    // ── Top bar ──────────────────────────────────────────────────────────────

    fn top_bar(&mut self, ctx: &egui::Context, p: &Palette, actions: &mut Vec<UiAction>) {
        egui::TopBottomPanel::top("top_bar")
            .frame(egui::Frame::none().fill(p.surface).stroke(Stroke::new(1.0_f32, p.line)).inner_margin(egui::Margin::symmetric(16.0, 0.0)))
            .exact_height(52.0)
            .show(ctx, |ui| {
                ui.horizontal_centered(|ui| {
                    ui.spacing_mut().item_spacing.x = 8.0;
                    // Logo
                    let (r, _) = ui.allocate_exact_size(vec2(22.0, 22.0), Sense::hover());
                    ui.painter().rect_filled(r, Rounding::same(6.0), p.accent);
                    ui.painter().circle_filled(r.center() + vec2(-2.0, -2.0), 4.0, p.on_accent.gamma_multiply(0.85));
                    ui.label(egui::RichText::new("FitsInspector").font(semibold(14.5)).color(p.text));

                    if let Some(root) = self.state.root_folder.clone() {
                        ui.label(egui::RichText::new("/").font(regular(14.0)).color(p.text3));
                        let name = root.file_name().and_then(|n| n.to_str()).unwrap_or(t("Folder")).to_string();
                        let resp = Btn::new(&name, Kind::Ghost).icon(Icon::Folder).height(32.0).show(ui, p);
                        let resp = resp.on_hover_text(tf!("{}\nClick to open another folder", root.display()));
                        let popup_id = ui.make_persistent_id("folder_menu");
                        if resp.clicked() {
                            ui.memory_mut(|m| m.toggle_popup(popup_id));
                        }
                        egui::popup_below_widget(ui, popup_id, &resp, egui::PopupCloseBehavior::CloseOnClick, |ui| {
                            ui.set_min_width(280.0);
                            if ui.button(t("Open another folder…")).clicked() {
                                actions.push(UiAction::OpenFolderDialog);
                            }
                            if ui.button(t("Reload this folder")).clicked() {
                                actions.push(UiAction::OpenFolder(root.clone()));
                            }
                            let recent: Vec<PathBuf> = self.state.settings.recent_folders.iter().filter(|f| **f != root).cloned().collect();
                            if !recent.is_empty() {
                                ui.separator();
                                ui.label(egui::RichText::new(t("Recent")).font(regular(11.5)).color(p.text3));
                                for f in recent {
                                    let label = f.file_name().and_then(|n| n.to_str()).unwrap_or("?").to_string();
                                    if ui.button(label).on_hover_text(f.display().to_string()).clicked() {
                                        actions.push(UiAction::OpenFolder(f));
                                    }
                                }
                            }
                        });

                        if self.state.scanning {
                            ui.add_space(16.0);
                            let total = self.state.total_to_scan.max(1);
                            let done = self.state.scanned_count.min(total);
                            let (bar, _) = ui.allocate_exact_size(vec2(140.0, 4.0), Sense::hover());
                            ui.painter().rect_filled(bar, Rounding::same(2.0), p.line);
                            let w = bar.width() * done as f32 / total as f32;
                            ui.painter().rect_filled(Rect::from_min_size(bar.min, vec2(w, bar.height())), Rounding::same(2.0), p.accent);
                            ui.label(egui::RichText::new(tf!("Analyzing {} of {}", done, total)).font(regular(12.5)).color(p.text2));
                            ctx.request_repaint_after(Duration::from_millis(100));
                        }
                    }

                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if icon_button(ui, p, Icon::Gear, t("Settings")).clicked() {
                            actions.push(UiAction::OpenSettings);
                        }
                        let light = self.applied_light.unwrap_or(false);
                        let (ic, tip) = if light { (Icon::Sun, t("Light theme — click for dark")) } else { (Icon::Moon, t("Dark theme — click for light")) };
                        if icon_button(ui, p, ic, tip).clicked() {
                            actions.push(UiAction::ToggleTheme);
                        }
                        if self.state.root_folder.is_some() {
                            if Btn::new(t("Analyze"), Kind::Secondary)
                                .icon(Icon::External)
                                .kbd("A")
                                .height(32.0)
                                .active(self.analyze.open)
                                .show(ui, p)
                                .on_hover_text(t("Charts and limits in their own window"))
                                .clicked()
                            {
                                actions.push(UiAction::ToggleAnalyze);
                            }
                            ui.add_space(8.0);
                            filter_selector(ui, p, &self.state, actions);
                        }
                    });
                });
            });
    }

    // ── Dialogs & notices ────────────────────────────────────────────────────

    fn apply_dialog(&mut self, ctx: &egui::Context, p: &Palette) -> Option<bool> {
        let plans = self.confirm_apply.as_ref()?;
        let screen = ctx.screen_rect();
        let mut result = None;
        egui::Area::new(egui::Id::new("apply_dim"))
            .order(egui::Order::Foreground)
            .fixed_pos(screen.min)
            .show(ctx, |ui| {
                let (r, resp) = ui.allocate_exact_size(screen.size(), Sense::click());
                ui.painter().rect_filled(r, 0.0, egui::Color32::from_black_alpha(110));
                if resp.clicked() {
                    result = Some(false);
                }
            });
        egui::Area::new(egui::Id::new("apply_dialog"))
            .order(egui::Order::Tooltip)
            .anchor(Align2::CENTER_CENTER, [0.0, 0.0])
            .show(ctx, |ui| {
                egui::Frame::none()
                    .fill(p.surface)
                    .stroke(Stroke::new(1.0_f32, p.line))
                    .rounding(Rounding::same(14.0))
                    .inner_margin(egui::Margin::same(22.0))
                    .shadow(ctx.style().visuals.window_shadow)
                    .show(ui, |ui| {
                        ui.set_width(520.0);
                        let rejects = plans.iter().filter(|r| crate::decisions::disk_decision(&r.to) == Decision::Reject).count();
                        let restores = plans.len() - rejects;
                        ui.label(egui::RichText::new(tf!("Rename {}?", plural(plans.len(), t("file"), t("files")))).font(semibold(18.0)).color(p.text));
                        let mut what = Vec::new();
                        if rejects > 0 {
                            what.push(tf!("{} the BAD_ prefix", plural(rejects, t("rejected frame gets"), t("rejected frames get"))));
                        }
                        if restores > 0 {
                            what.push(tf!("{} it", plural(restores, t("kept frame loses"), t("kept frames lose"))));
                        }
                        ui.label(egui::RichText::new(tf!("{}. Nothing is deleted, and you can undo this.", what.join(t(" and ")))).font(regular(13.0)).color(p.text2));
                        ui.add_space(10.0);
                        egui::Frame::none().fill(p.surface2).rounding(Rounding::same(8.0)).inner_margin(egui::Margin::same(10.0)).show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            egui::ScrollArea::vertical().max_height(220.0).show(ui, |ui| {
                                for r in plans {
                                    let from = r.from.file_name().and_then(|n| n.to_str()).unwrap_or("?");
                                    let to = r.to.file_name().and_then(|n| n.to_str()).unwrap_or("?");
                                    ui.horizontal(|ui| {
                                        ui.label(egui::RichText::new(from).font(regular(12.5)).color(p.text2));
                                        let (r, _) = ui.allocate_exact_size(vec2(12.0, 12.0), Sense::hover());
                                        paint_icon(ui.painter(), r, Icon::ChevronRight, p.text3);
                                        ui.label(egui::RichText::new(to).font(semibold(12.5)).color(p.text));
                                    });
                                }
                            });
                        });
                        ui.add_space(14.0);
                        ui.horizontal(|ui| {
                            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                if Btn::new(&tf!("Rename {}", plural(plans.len(), t("file"), t("files"))), Kind::Primary).height(36.0).show(ui, p).clicked() {
                                    result = Some(true);
                                }
                                if Btn::new(t("Cancel"), Kind::Secondary).height(36.0).show(ui, p).clicked() {
                                    result = Some(false);
                                }
                            });
                        });
                    });
            });
        if ctx.input(|i| i.key_pressed(Key::Escape)) {
            result = Some(false);
        }
        if ctx.input(|i| i.key_pressed(Key::Enter)) {
            result = Some(true);
        }
        result
    }

    fn toast_area(&mut self, ctx: &egui::Context, p: &Palette, actions: &mut Vec<UiAction>) {
        let Some(t) = &self.toast else { return };
        if Instant::now() > t.until {
            self.toast = None;
            return;
        }
        ctx.request_repaint_after(Duration::from_millis(250));
        let undo_possible = t.undo && self.state.last_apply.is_some();
        egui::Area::new(egui::Id::new("toast"))
            .order(egui::Order::Foreground)
            .anchor(Align2::CENTER_BOTTOM, [0.0, -190.0])
            .show(ctx, |ui| {
                egui::Frame::none()
                    .fill(if p.dark { egui::Color32::from_rgb(44, 46, 52) } else { egui::Color32::from_rgb(33, 35, 40) })
                    .rounding(Rounding::same(10.0))
                    .inner_margin(egui::Margin::symmetric(16.0, 10.0))
                    .shadow(ctx.style().visuals.popup_shadow)
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            let (r, _) = ui.allocate_exact_size(vec2(14.0, 14.0), Sense::hover());
                            let c = if t.error { theme::DARK.bad } else { theme::DARK.good };
                            paint_icon(ui.painter(), r, if t.error { Icon::Cross } else { Icon::Check }, c);
                            ui.label(egui::RichText::new(&t.text).font(regular(13.0)).color(egui::Color32::from_rgb(235, 236, 238)));
                            if undo_possible
                                && Btn::new(crate::i18n::t("Undo"), Kind::Ghost).icon(Icon::Undo).height(28.0).show(ui, &theme::DARK).clicked()
                            {
                                actions.push(UiAction::Undo);
                            }
                        });
                    });
            });
    }
}

/// Current window position and inner size as [x, y, w, h], or `None` while the window is
/// maximized, minimized or not yet known (those states should not be remembered).
fn window_geometry(ctx: &egui::Context) -> Option<[f32; 4]> {
    ctx.input(|i| {
        let vp = i.viewport();
        if vp.maximized == Some(true) || vp.minimized == Some(true) || vp.fullscreen == Some(true) {
            return None;
        }
        let (outer, inner) = (vp.outer_rect?, vp.inner_rect?);
        let g = [outer.min.x, outer.min.y, inner.width(), inner.height()];
        plausible_geometry(g).then_some(g)
    })
}

/// Keeps a viewport's content at exactly `size` screen pixels. egui sizes are in points, so on a
/// scaled display (e.g. 125 %) the window is corrected once the scale is known.
fn enforce_fixed_size(ctx: &egui::Context, size: Option<[u32; 2]>) {
    let Some([w, h]) = size else { return };
    let ppp = ctx.pixels_per_point();
    let Some(inner) = ctx.input(|i| i.viewport().inner_rect) else { return };
    let (cur_w, cur_h) = (inner.width() * ppp, inner.height() * ppp);
    if (cur_w - w as f32).abs() > 1.0 || (cur_h - h as f32).abs() > 1.0 {
        ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(vec2(w as f32 / ppp, h as f32 / ppp)));
    }
}

fn remember_geometry(slot: &mut Option<[f32; 4]>, current: Option<[f32; 4]>) {
    if let Some(g) = current {
        let changed = slot.map(|old| old.iter().zip(g.iter()).any(|(a, b)| (a - b).abs() > 1.0)).unwrap_or(true);
        if changed {
            *slot = Some(g);
        }
    }
}

/// "1 file", "3 files"
pub fn plural(n: usize, one: &str, many: &str) -> String {
    format!("{} {}", n, if n == 1 { one } else { many })
}

/// Global shortcuts; ignored while a text field has focus.
fn keyboard_actions(ctx: &egui::Context, actions: &mut Vec<UiAction>, with_view_keys: bool) {
    if ctx.wants_keyboard_input() {
        return;
    }
    ctx.input(|i| {
        if i.key_pressed(Key::Space) || i.key_pressed(Key::ArrowDown) {
            actions.push(UiAction::Next);
        }
        if i.key_pressed(Key::ArrowUp) {
            actions.push(UiAction::Prev);
        }
        if i.key_pressed(Key::K) {
            actions.push(UiAction::Decide(Decision::Keep));
        }
        if i.key_pressed(Key::X) || i.key_pressed(Key::Delete) {
            actions.push(UiAction::Decide(Decision::Reject));
        }
        if i.key_pressed(Key::N) {
            actions.push(UiAction::NextFlagged);
        }
        if i.key_pressed(Key::A) {
            actions.push(UiAction::ToggleAnalyze);
        }
        if with_view_keys && i.key_pressed(Key::F) {
            actions.push(UiAction::Fit);
        }
        if with_view_keys && i.key_pressed(Key::Num1) {
            actions.push(UiAction::OneToOne);
        }
    });
}

/// Buttons must never keep keyboard focus, or Space would "click" the last pressed button
/// instead of going to the next frame. Text fields keep their focus.
fn drop_button_focus(ctx: &egui::Context) {
    if !ctx.wants_keyboard_input() {
        if let Some(id) = ctx.memory(|m| m.focused()) {
            ctx.memory_mut(|m| m.surrender_focus(id));
        }
    }
}

impl eframe::App for FitsInspectorApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.handle_background_messages(ctx);
        self.handle_dropped_files(ctx);
        self.update_theme(ctx);
        self.state.refresh_derived();
        drop_button_focus(ctx);

        // Stretch preset or its value changed → re-stretch everything consistently.
        if self.state.stf_registry.target_bg() != self.state.settings.target_background() {
            self.on_stf_changed();
        }

        // Pull the selected frame from the cache as soon as it is ready.
        if let Some(sel) = &self.state.selected_path {
            let showing = self.current_image.as_ref().map(|img| &img.path == sel).unwrap_or(false);
            if !showing {
                if let Some(cached) = self.cache.get(sel) {
                    self.current_image = Some(cached);
                } else {
                    ctx.request_repaint_after(Duration::from_millis(16));
                }
            }
        }
        if let Some(img) = &self.current_image {
            self.viewer.update_texture(ctx, img);
        }

        let p = theme::palette(ctx);
        let mut actions: Vec<UiAction> = Vec::new();
        let modal_open = self.confirm_apply.is_some();
        if !modal_open && self.state.root_folder.is_some() {
            keyboard_actions(ctx, &mut actions, true);
        }

        self.top_bar(ctx, &p, &mut actions);

        if self.state.root_folder.is_none() {
            egui::CentralPanel::default().frame(egui::Frame::none().fill(p.bg)).show(ctx, |ui| {
                start_screen(ui, &p, &self.state.settings.recent_folders, &mut actions);
            });
        } else {
            egui::SidePanel::left("frame_list")
                .frame(egui::Frame::none().fill(p.surface).stroke(Stroke::new(1.0_f32, p.line)))
                .default_width(330.0)
                .width_range(260.0..=520.0)
                .show(ctx, |ui| self.frame_list.show(ui, &p, &self.state, &mut actions));
            // The list has scrolled to the selection once; from now on the user scrolls freely.
            self.state.scroll_to_selected = false;

            egui::SidePanel::right("inspector")
                .frame(egui::Frame::none().fill(p.surface).stroke(Stroke::new(1.0_f32, p.line)).inner_margin(egui::Margin::symmetric(16.0, 0.0)))
                .default_width(350.0)
                .width_range(300.0..=460.0)
                .show(ctx, |ui| inspector::show(ui, &p, &self.state));

            egui::CentralPanel::default().frame(egui::Frame::none()).show(ctx, |ui| {
                self.viewer.show(ui, &self.state, self.current_image.as_ref(), &mut actions);
            });
        }

        // ── Analyze window (separate OS viewport) ──
        if self.analyze.open && self.state.root_folder.is_some() {
            // The builder is created once per opening and then reused unchanged: egui turns every
            // change of it into a resize command, which would fight the user resizing the window.
            let builder = self
                .analyze_builder
                .get_or_insert_with(|| {
                    let b = egui::ViewportBuilder::default()
                        .with_title(t("FitsInspector — Analyze"))
                        .with_icon(load_app_icon());
                    let saved = self.state.settings.analyze_window.filter(|g| plausible_geometry(*g));
                    if let Some([w, h]) = self.fixed_window_size {
                        let b = b.with_inner_size([w as f32, h as f32]).with_resizable(false).with_maximize_button(false);
                        return match saved {
                            Some([x, y, _, _]) => b.with_position([x, y]),
                            None => b,
                        };
                    }
                    let b = b.with_min_inner_size([900.0, 600.0]);
                    match saved {
                        Some([x, y, w, h]) => b.with_position([x, y]).with_inner_size([w, h]),
                        None => {
                            // Fit the default size to the monitor (minus room for the taskbar).
                            let monitor = ctx.input(|i| i.viewport().monitor_size).unwrap_or(vec2(1920.0, 1080.0));
                            b.with_inner_size([(monitor.x * 0.8).min(1500.0), (monitor.y * 0.8).min(950.0)])
                        }
                    }
                })
                .clone();
            let mut close = false;
            let mut geometry = None;
            let analyze = &mut self.analyze;
            let state = &self.state;
            let fixed = self.fixed_window_size;
            ctx.show_viewport_immediate(egui::ViewportId::from_hash_of("analyze_window"), builder, |vctx, _class| {
                if vctx.input(|i| i.viewport().close_requested()) {
                    close = true;
                }
                geometry = window_geometry(vctx);
                enforce_fixed_size(vctx, fixed);
                drop_button_focus(vctx);
                if !modal_open {
                    keyboard_actions(vctx, &mut actions, false);
                }
                analyze.show(vctx, &p, state, &mut actions);
            });
            if self.fixed_window_size.is_none() {
                remember_geometry(&mut self.state.settings.analyze_window, geometry);
            }
            if close {
                self.analyze.open = false;
            }
        }
        if !self.analyze.open {
            self.analyze_builder = None;
        }
        if self.fixed_window_size.is_none() {
            // A fixed screencast size must not replace the size you normally use.
            remember_geometry(&mut self.state.settings.main_window, window_geometry(ctx));
        } else {
            enforce_fixed_size(ctx, self.fixed_window_size);
        }

        // ── Dialogs ──
        let cache_info = (self.cache.len(), self.cache.total_memory_bytes() as f64 / (1024.0 * 1024.0));
        settings_dialog::show(ctx, &p, &mut self.settings_open, &mut self.state.settings, cache_info, &mut actions);
        match self.apply_dialog(ctx, &p) {
            Some(true) => self.confirm_apply_now(),
            Some(false) => self.confirm_apply = None,
            None => {}
        }
        self.toast_area(ctx, &p, &mut actions);

        let had_actions = !actions.is_empty();
        for action in actions {
            self.apply_action(action);
        }
        if had_actions {
            self.state.refresh_derived();
            ctx.request_repaint();
        }
        self.persist_settings();
    }

    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        settings_store::save(&self.state.settings);
    }
}

/// Loads the embedded 256×256 application icon (decoded once and shared via `Arc`).
pub fn load_app_icon() -> Arc<egui::IconData> {
    static APP_ICON: std::sync::OnceLock<Arc<egui::IconData>> = std::sync::OnceLock::new();
    APP_ICON
        .get_or_init(|| {
            let icon = eframe::icon_data::from_png_bytes(include_bytes!("../assets/icon.png"))
                .unwrap_or_else(|_| egui::IconData { rgba: vec![20, 30, 60, 255], width: 1, height: 1 });
            Arc::new(icon)
        })
        .clone()
}
