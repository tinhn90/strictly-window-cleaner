//! User interface.

use crate::{
    platform::{self, EmptyOutcome, RecycleBinInfo},
    scan::{self, format_size, DeleteReport, Item, Progress, Risk, ScanRequest, ScanResult},
};
use eframe::egui::{self, Color32, CornerRadius, Margin, RichText, Stroke};
use egui_extras::{Column, TableBuilder};
use std::{
    collections::{BTreeMap, HashSet},
    path::PathBuf,
    sync::{
        atomic::Ordering,
        mpsc::{self, Receiver, Sender},
        Arc,
    },
    thread,
    time::Duration,
};

const MB: u64 = 1024 * 1024;
const LARGE_FILE_THRESHOLDS: [u64; 5] = [100 * MB, 250 * MB, 500 * MB, 1024 * MB, 5 * 1024 * MB];
const TEMP_AGE_CHOICES: [u64; 4] = [1, 3, 7, 30];

// Palette.
const ACCENT: Color32 = Color32::from_rgb(64, 104, 232);
const ACCENT_SOFT: Color32 = Color32::from_rgb(232, 239, 255);
const SIDEBAR: Color32 = Color32::from_rgb(24, 33, 52);
const SIDEBAR_HOVER: Color32 = Color32::from_rgb(42, 56, 84);
const SIDEBAR_TEXT: Color32 = Color32::from_rgb(226, 232, 243);
const SIDEBAR_MUTED: Color32 = Color32::from_rgb(146, 160, 186);
const BACKGROUND: Color32 = Color32::from_rgb(244, 246, 251);
const CARD_STROKE: Color32 = Color32::from_rgb(225, 230, 240);
const TEXT: Color32 = Color32::from_rgb(28, 36, 52);
const MUTED: Color32 = Color32::from_rgb(98, 110, 132);
const DANGER: Color32 = Color32::from_rgb(200, 52, 62);
const SUCCESS: Color32 = Color32::from_rgb(30, 135, 88);

fn tr(english: bool, vi: &'static str, en: &'static str) -> &'static str {
    if english {
        en
    } else {
        vi
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Page {
    Home,
    Options,
    Results,
}

/// The single background task that may run at a time.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Job {
    Scan,
    Delete,
    QueryBin,
    EmptyBin,
    InspectProtected,
}

enum WorkerMsg {
    Scanned(ScanResult),
    Deleted(DeleteReport),
    BinInfo(Option<RecycleBinInfo>),
    BinEmptied(EmptyOutcome),
    ProtectedSizes(Vec<(String, u64, bool)>),
}

/// Last outcome shown in the status bar. Rendered in the current language.
enum Status {
    Welcome,
    ScanDone { found: usize, bytes: u64, cancelled: bool, skipped_cloud: u64 },
    Deleted { deleted: usize, freed: u64, failed: usize, missing: usize },
    BinEmptied,
    BinAlreadyEmpty,
    BinFailed(i32),
    BinUnsupported,
    ProtectedSizesDone,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Tone {
    Info,
    Success,
    Warning,
    Error,
}

enum Dialog {
    ConfirmDelete { acknowledged: bool },
    ConfirmRecycle(Option<RecycleBinInfo>),
    ConfirmProtectedInspection,
}

pub struct CleanerApp {
    ctx: egui::Context,
    english: bool,
    page: Page,
    // Results.
    items: Vec<Item>,
    visible: Vec<usize>,
    filter_dirty: bool,
    search: String,
    show_risk: [bool; 3],
    last_scan: Option<ScanRequest>,
    // Options.
    app_caches: bool,
    dev_caches: bool,
    old_dumps: bool,
    thumbnail_cache: bool,
    shader_cache: bool,
    app_logs: bool,
    inspect_protected: bool,
    protected_sizes: Vec<(String, u64, bool)>,
    temp_min_age_days: u64,
    large_min_size: u64,
    folder: Option<PathBuf>,
    // Background work.
    job: Option<Job>,
    progress: Arc<Progress>,
    tx: Sender<WorkerMsg>,
    rx: Receiver<WorkerMsg>,
    status: Status,
    dialog: Option<Dialog>,
}

fn risk_index(risk: Risk) -> usize {
    match risk {
        Risk::Normal => 0,
        Risk::Warning => 1,
        Risk::Dangerous => 2,
    }
}

fn risk_label(risk: Risk, english: bool) -> &'static str {
    match risk {
        Risk::Normal => tr(english, "An toàn", "Safe"),
        Risk::Warning => tr(english, "Nên xem lại", "Review"),
        Risk::Dangerous => tr(english, "Cẩn thận", "Careful"),
    }
}

fn risk_color(risk: Risk) -> Color32 {
    match risk {
        Risk::Normal => Color32::from_rgb(30, 135, 88),
        Risk::Warning => Color32::from_rgb(170, 110, 10),
        Risk::Dangerous => Color32::from_rgb(196, 50, 60),
    }
}

fn risk_fill(risk: Risk) -> Color32 {
    match risk {
        Risk::Normal => Color32::from_rgb(226, 246, 235),
        Risk::Warning => Color32::from_rgb(255, 243, 214),
        Risk::Dangerous => Color32::from_rgb(253, 230, 232),
    }
}

/// Foreground and background colors for a message tone.
fn tone_colors(tone: Tone) -> (Color32, Color32) {
    match tone {
        Tone::Info => (ACCENT, ACCENT_SOFT),
        Tone::Success => (SUCCESS, Color32::from_rgb(226, 246, 235)),
        Tone::Warning => (Color32::from_rgb(150, 96, 8), Color32::from_rgb(255, 243, 214)),
        Tone::Error => (DANGER, Color32::from_rgb(253, 230, 232)),
    }
}

/// A round colored badge with a check mark, "i" or "!" drawn on it.
/// Drawn by hand so it never depends on emoji fonts being available.
fn icon_badge(ui: &mut egui::Ui, tone: Tone, radius: f32) {
    let (fg, _) = tone_colors(tone);
    let (rect, _) = ui.allocate_exact_size(egui::vec2(radius * 2.0, radius * 2.0), egui::Sense::hover());
    let painter = ui.painter();
    let c = rect.center();
    painter.circle_filled(c, radius, fg);
    match tone {
        Tone::Success => {
            let r = radius;
            let points = vec![c + egui::vec2(-0.45 * r, 0.0), c + egui::vec2(-0.1 * r, 0.35 * r), c + egui::vec2(0.5 * r, -0.35 * r)];
            painter.add(egui::Shape::line(points, Stroke::new((r * 0.22).max(1.6), Color32::WHITE)));
        }
        Tone::Info | Tone::Warning | Tone::Error => {
            let glyph = if tone == Tone::Info { "i" } else { "!" };
            painter.text(c, egui::Align2::CENTER_CENTER, glyph, egui::FontId::proportional(radius * 1.35), Color32::WHITE);
        }
    }
}

fn card<R>(ui: &mut egui::Ui, add_contents: impl FnOnce(&mut egui::Ui) -> R) -> R {
    egui::Frame::new()
        .fill(Color32::WHITE)
        .stroke(Stroke::new(1.0, CARD_STROKE))
        .corner_radius(CornerRadius::same(12))
        .inner_margin(Margin::same(18))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            add_contents(ui)
        })
        .inner
}

fn notice(ui: &mut egui::Ui, tone: Tone, text: impl Into<String>) {
    let (fg, bg) = tone_colors(tone);
    egui::Frame::new().fill(bg).corner_radius(CornerRadius::same(8)).inner_margin(Margin::symmetric(12, 9)).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.horizontal(|ui| {
            icon_badge(ui, tone, 8.0);
            ui.add(egui::Label::new(RichText::new(text.into()).color(fg)).wrap());
        });
    });
}

fn dialog_frame() -> egui::Frame {
    egui::Frame::new()
        .fill(Color32::WHITE)
        .stroke(Stroke::new(1.0, CARD_STROKE))
        .corner_radius(CornerRadius::same(14))
        .inner_margin(Margin::same(22))
        .shadow(egui::Shadow { offset: [0, 8], blur: 28, spread: 0, color: Color32::from_black_alpha(40) })
}

fn primary_button(text: impl Into<String>) -> egui::Button<'static> {
    egui::Button::new(RichText::new(text.into()).color(Color32::WHITE).strong())
        .fill(ACCENT)
        .stroke(Stroke::NONE)
        .corner_radius(CornerRadius::same(8))
        .min_size(egui::vec2(0.0, 34.0))
}

fn danger_button(text: impl Into<String>) -> egui::Button<'static> {
    egui::Button::new(RichText::new(text.into()).color(Color32::WHITE).strong())
        .fill(DANGER)
        .stroke(Stroke::NONE)
        .corner_radius(CornerRadius::same(8))
        .min_size(egui::vec2(0.0, 34.0))
}

fn secondary_button(text: impl Into<String>) -> egui::Button<'static> {
    egui::Button::new(RichText::new(text.into()).color(TEXT))
        .fill(Color32::WHITE)
        .stroke(Stroke::new(1.0, CARD_STROKE))
        .corner_radius(CornerRadius::same(8))
        .min_size(egui::vec2(0.0, 34.0))
}

fn page_header(ui: &mut egui::Ui, title: &str, subtitle: &str) {
    ui.label(RichText::new(title).size(26.0).strong().color(TEXT));
    ui.label(RichText::new(subtitle).color(MUTED));
    ui.add_space(14.0);
}

fn bullet(ui: &mut egui::Ui, text: impl Into<String>) {
    ui.horizontal_wrapped(|ui| {
        ui.label(RichText::new("•").color(ACCENT).strong());
        ui.label(RichText::new(text.into()).color(MUTED));
    });
}

pub fn setup_style(ctx: &egui::Context) {
    let mut fonts = egui::FontDefinitions::default();
    fonts.font_data.insert("noto_sans".to_owned(), egui::FontData::from_static(include_bytes!("../assets/NotoSans.ttf")).into());
    fonts.families.entry(egui::FontFamily::Proportional).or_default().insert(0, "noto_sans".to_owned());
    fonts.families.entry(egui::FontFamily::Monospace).or_default().push("noto_sans".to_owned());
    ctx.set_fonts(fonts);
    ctx.set_theme(egui::ThemePreference::Light);
    ctx.style_mut_of(egui::Theme::Light, |style| {
        let visuals = &mut style.visuals;
        visuals.panel_fill = BACKGROUND;
        visuals.window_fill = Color32::WHITE;
        visuals.window_corner_radius = CornerRadius::same(14);
        visuals.extreme_bg_color = Color32::WHITE;
        visuals.faint_bg_color = Color32::from_rgb(247, 249, 253);
        visuals.override_text_color = None;
        visuals.selection.bg_fill = ACCENT;
        visuals.hyperlink_color = ACCENT;
        for widget in [&mut visuals.widgets.inactive, &mut visuals.widgets.hovered, &mut visuals.widgets.active] {
            widget.corner_radius = CornerRadius::same(8);
        }
        visuals.widgets.inactive.bg_fill = Color32::from_rgb(236, 240, 248);
        visuals.widgets.inactive.weak_bg_fill = Color32::from_rgb(236, 240, 248);
        visuals.widgets.hovered.bg_fill = Color32::from_rgb(222, 231, 250);
        visuals.widgets.hovered.weak_bg_fill = Color32::from_rgb(222, 231, 250);
        visuals.widgets.active.bg_fill = ACCENT;
        // A visible outline makes checkboxes and drop-downs easy to spot on white cards.
        visuals.widgets.inactive.bg_stroke = Stroke::new(1.0, Color32::from_rgb(178, 189, 210));
        visuals.widgets.hovered.bg_stroke = Stroke::new(1.0, ACCENT);
        style.spacing.item_spacing = egui::vec2(10.0, 8.0);
        style.spacing.button_padding = egui::vec2(14.0, 6.0);
        style.spacing.interact_size.y = 28.0;
        style.text_styles.insert(egui::TextStyle::Body, egui::FontId::proportional(14.5));
        style.text_styles.insert(egui::TextStyle::Button, egui::FontId::proportional(14.5));
        style.text_styles.insert(egui::TextStyle::Small, egui::FontId::proportional(12.0));
    });
}

impl CleanerApp {
    pub fn new(ctx: egui::Context) -> Self {
        let (tx, rx) = mpsc::channel();
        Self {
            ctx,
            english: platform::prefers_english(),
            page: Page::Home,
            items: Vec::new(),
            visible: Vec::new(),
            filter_dirty: true,
            search: String::new(),
            show_risk: [true; 3],
            last_scan: None,
            app_caches: false,
            dev_caches: false,
            old_dumps: false,
            thumbnail_cache: false,
            shader_cache: false,
            app_logs: false,
            inspect_protected: false,
            protected_sizes: Vec::new(),
            temp_min_age_days: 1,
            large_min_size: 500 * MB,
            folder: None,
            job: None,
            progress: Arc::new(Progress::default()),
            tx,
            rx,
            status: Status::Welcome,
            dialog: None,
        }
    }

    fn t(&self, vi: &'static str, en: &'static str) -> &'static str {
        tr(self.english, vi, en)
    }

    fn idle(&self) -> bool {
        self.job.is_none()
    }

    /// Runs `work` on a worker thread and wakes the UI when it finishes.
    fn spawn(&mut self, job: Job, work: impl FnOnce() -> WorkerMsg + Send + 'static) {
        self.job = Some(job);
        let tx = self.tx.clone();
        let ctx = self.ctx.clone();
        thread::spawn(move || {
            let _ = tx.send(work());
            ctx.request_repaint();
        });
    }

    fn cleanup_request(&self) -> ScanRequest {
        ScanRequest::Cleanup {
            app_caches: self.app_caches,
            dev_caches: self.dev_caches,
            old_dumps: self.old_dumps,
            thumbnail_cache: self.thumbnail_cache,
            shader_cache: self.shader_cache,
            app_logs: self.app_logs,
            temp_min_age_days: self.temp_min_age_days,
        }
    }

    fn start_scan(&mut self, request: ScanRequest) {
        if !self.idle() {
            return;
        }
        self.progress.reset();
        self.last_scan = Some(request.clone());
        let progress = self.progress.clone();
        self.spawn(Job::Scan, move || WorkerMsg::Scanned(scan::run_scan(&request, &progress)));
    }

    fn start_delete(&mut self) {
        if !self.idle() {
            return;
        }
        let chosen: Vec<_> = self.items.iter().filter(|item| item.selected).map(|item| (item.path.clone(), item.category)).collect();
        if chosen.is_empty() {
            return;
        }
        self.spawn(Job::Delete, move || WorkerMsg::Deleted(scan::delete_files(chosen)));
    }

    fn start_bin_query(&mut self) {
        if self.idle() {
            self.spawn(Job::QueryBin, || WorkerMsg::BinInfo(platform::query_recycle_bin()));
        }
    }

    fn start_bin_empty(&mut self) {
        if self.idle() {
            self.spawn(Job::EmptyBin, || WorkerMsg::BinEmptied(platform::empty_recycle_bin()));
        }
    }

    fn start_protected_inspection(&mut self) {
        if self.idle() {
            self.spawn(Job::InspectProtected, || WorkerMsg::ProtectedSizes(scan::protected_folder_sizes()));
        }
    }

    fn handle_messages(&mut self) {
        while let Ok(msg) = self.rx.try_recv() {
            self.job = None;
            match msg {
                WorkerMsg::Scanned(result) => {
                    self.status = Status::ScanDone {
                        found: result.items.len(),
                        bytes: result.items.iter().map(|item| item.size).sum(),
                        cancelled: result.cancelled,
                        skipped_cloud: result.skipped_cloud,
                    };
                    self.items = result.items;
                    self.search.clear();
                    self.show_risk = [true; 3];
                    self.filter_dirty = true;
                    self.page = Page::Results;
                }
                WorkerMsg::Deleted(report) => {
                    let deleted: HashSet<PathBuf> = report.deleted.iter().cloned().collect();
                    self.items.retain(|item| !deleted.contains(&item.path));
                    for item in &mut self.items {
                        item.selected = false;
                    }
                    self.filter_dirty = true;
                    self.status = Status::Deleted {
                        deleted: report.deleted.len(),
                        freed: report.freed,
                        failed: report.failed,
                        missing: report.missing,
                    };
                }
                WorkerMsg::BinInfo(info) => match info {
                    Some(info) if info.items == 0 => self.status = Status::BinAlreadyEmpty,
                    _ if !cfg!(windows) => self.status = Status::BinUnsupported,
                    _ => self.dialog = Some(Dialog::ConfirmRecycle(info)),
                },
                WorkerMsg::BinEmptied(outcome) => {
                    self.status = match outcome {
                        EmptyOutcome::Emptied => Status::BinEmptied,
                        EmptyOutcome::AlreadyEmpty => Status::BinAlreadyEmpty,
                        EmptyOutcome::Failed(code) => Status::BinFailed(code),
                        EmptyOutcome::Unsupported => Status::BinUnsupported,
                    }
                }
                WorkerMsg::ProtectedSizes(sizes) => {
                    self.protected_sizes = sizes;
                    self.status = Status::ProtectedSizesDone;
                }
            }
        }
    }

    fn status_text(&self) -> (Tone, String) {
        let en = self.english;
        match &self.status {
            Status::Welcome => (
                Tone::Info,
                tr(
                    en,
                    "Chọn nội dung cần quét. Không có tệp nào bị xóa cho đến khi bạn xem lại và xác nhận.",
                    "Choose what to scan. Nothing is deleted until you review and confirm.",
                )
                .into(),
            ),
            Status::ScanDone { found, bytes, cancelled, skipped_cloud } => {
                let mut text = match (cancelled, en) {
                    (true, true) => format!("Scan stopped. Found {found} files ({}) before stopping.", format_size(*bytes)),
                    (true, false) => format!("Đã dừng quét. Tìm thấy {found} tệp ({}) trước khi dừng.", format_size(*bytes)),
                    (false, true) => format!("Scan complete: {found} files, {} in total.", format_size(*bytes)),
                    (false, false) => format!("Quét xong: {found} tệp, tổng {}.", format_size(*bytes)),
                };
                if *skipped_cloud > 0 {
                    text += &if en {
                        format!(" {skipped_cloud} cloud-only or system files were left out.")
                    } else {
                        format!(" Đã bỏ qua {skipped_cloud} tệp chỉ có trên cloud hoặc tệp hệ thống.")
                    };
                }
                (if *cancelled { Tone::Warning } else { Tone::Success }, text)
            }
            Status::Deleted { deleted, freed, failed, missing } => {
                let mut text = if en {
                    format!("Freed {} by deleting {deleted} files.", format_size(*freed))
                } else {
                    format!("Đã giải phóng {} ({deleted} tệp).", format_size(*freed))
                };
                if *failed > 0 {
                    text += &if en {
                        format!(" {failed} files could not be deleted (in use or access denied) — close the apps using them and try again.")
                    } else {
                        format!(
                            " {failed} tệp không xóa được (đang được dùng hoặc không có quyền) — hãy đóng ứng dụng liên quan rồi thử lại."
                        )
                    };
                }
                if *missing > 0 {
                    text += &if en {
                        format!(" {missing} files no longer existed.")
                    } else {
                        format!(" {missing} tệp không còn tồn tại.")
                    };
                }
                (if *failed > 0 { Tone::Warning } else { Tone::Success }, text)
            }
            Status::BinEmptied => (Tone::Success, tr(en, "Đã làm trống Thùng rác.", "Recycle Bin emptied.").into()),
            Status::BinAlreadyEmpty => {
                (Tone::Info, tr(en, "Thùng rác đã trống, không cần dọn.", "The Recycle Bin is already empty.").into())
            }
            Status::BinFailed(code) => (
                Tone::Error,
                if en {
                    format!("Could not empty the Recycle Bin (error 0x{:08X}).", *code as u32)
                } else {
                    format!("Không thể làm trống Thùng rác (mã lỗi 0x{:08X}).", *code as u32)
                },
            ),
            Status::BinUnsupported => {
                (Tone::Warning, tr(en, "Chức năng Thùng rác chỉ có trên Windows.", "The Recycle Bin is only available on Windows.").into())
            }
            Status::ProtectedSizesDone => (
                Tone::Info,
                tr(en, "Đã kiểm tra dung lượng thư mục hệ thống (chỉ đọc).", "Protected folder size check complete (read-only).").into(),
            ),
        }
    }

    fn refresh_filter(&mut self) {
        if !self.filter_dirty {
            return;
        }
        let needle = self.search.trim().to_lowercase();
        let english = self.english;
        self.visible = self
            .items
            .iter()
            .enumerate()
            .filter(|(_, item)| self.show_risk[risk_index(item.risk())])
            .filter(|(_, item)| {
                needle.is_empty() || item.path_lower.contains(&needle) || item.category.label(english).to_lowercase().contains(&needle)
            })
            .map(|(index, _)| index)
            .collect();
        self.filter_dirty = false;
    }

    // ---------------------------------------------------------------- layout

    fn sidebar(&mut self, ui: &mut egui::Ui) {
        let frame = egui::Frame::new().fill(SIDEBAR).inner_margin(Margin::symmetric(14, 18));
        egui::Panel::left("sidebar").resizable(false).exact_size(216.0).frame(frame).show(ui, |ui| {
            ui.horizontal(|ui| {
                egui::Frame::new().fill(ACCENT).corner_radius(CornerRadius::same(10)).inner_margin(Margin::symmetric(9, 6)).show(
                    ui,
                    |ui| {
                        ui.label(RichText::new("SW").size(16.0).strong().color(Color32::WHITE));
                    },
                );
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing.y = 0.0;
                    ui.label(RichText::new("Strictly").size(17.0).strong().color(Color32::WHITE));
                    ui.label(RichText::new("Window Cleaner").size(12.0).color(SIDEBAR_MUTED));
                });
            });
            ui.add_space(28.0);
            let results_label = if self.items.is_empty() {
                self.t("Kết quả", "Results").to_string()
            } else {
                format!("{}  ({})", self.t("Kết quả", "Results"), self.items.len())
            };
            let nav = [
                (Page::Home, self.t("Tổng quan", "Overview").to_string()),
                (Page::Options, self.t("Tùy chọn quét", "Scan options").to_string()),
                (Page::Results, results_label),
            ];
            for (page, label) in nav {
                let active = self.page == page;
                let button = egui::Button::new(RichText::new(label).size(15.0).color(if active { Color32::WHITE } else { SIDEBAR_TEXT }))
                    .fill(if active { ACCENT } else { Color32::TRANSPARENT })
                    .stroke(Stroke::NONE)
                    .corner_radius(CornerRadius::same(8))
                    .min_size(egui::vec2(ui.available_width(), 38.0));
                let response = ui.add(button);
                if response.hovered() && !active {
                    ui.painter().rect_filled(response.rect, CornerRadius::same(8), SIDEBAR_HOVER.gamma_multiply(0.35));
                }
                if response.clicked() {
                    self.page = page;
                }
            }
            ui.with_layout(egui::Layout::bottom_up(egui::Align::LEFT), |ui| {
                ui.label(
                    RichText::new(self.t("Chạy hoàn toàn trên máy • Không telemetry", "Runs locally • No telemetry"))
                        .size(11.0)
                        .color(SIDEBAR_MUTED),
                );
                ui.add_space(4.0);
                ui.horizontal(|ui| {
                    for (english, label) in [(false, "Tiếng Việt"), (true, "English")] {
                        let active = self.english == english;
                        let button =
                            egui::Button::new(RichText::new(label).size(13.0).color(if active { Color32::WHITE } else { SIDEBAR_MUTED }))
                                .fill(if active { SIDEBAR_HOVER } else { Color32::TRANSPARENT })
                                .stroke(Stroke::new(1.0, SIDEBAR_HOVER))
                                .corner_radius(CornerRadius::same(6));
                        if ui.add(button).clicked() && !active {
                            self.english = english;
                            self.filter_dirty = true;
                        }
                    }
                });
                ui.label(RichText::new(self.t("Ngôn ngữ", "Language")).size(11.0).color(SIDEBAR_MUTED));
            });
        });
    }

    fn status_bar(&mut self, ui: &mut egui::Ui) {
        let frame = egui::Frame::new().fill(Color32::WHITE).stroke(Stroke::new(1.0, CARD_STROKE)).inner_margin(Margin::symmetric(18, 8));
        egui::Panel::bottom("status").resizable(false).frame(frame).show(ui, |ui| {
            ui.horizontal(|ui| match self.job {
                Some(job) => {
                    ui.spinner();
                    let text = match job {
                        Job::Scan if self.progress.cancelled() => self.t("Đang dừng quét…", "Stopping scan…"),
                        Job::Scan => self.t("Đang quét…", "Scanning…"),
                        Job::Delete => self.t("Đang xóa các tệp đã chọn…", "Deleting selected files…"),
                        Job::QueryBin => self.t("Đang kiểm tra Thùng rác…", "Checking the Recycle Bin…"),
                        Job::EmptyBin => self.t("Đang làm trống Thùng rác…", "Emptying the Recycle Bin…"),
                        Job::InspectProtected => self.t("Đang tính dung lượng thư mục được bảo vệ…", "Checking protected folder sizes…"),
                    };
                    ui.label(RichText::new(text).color(MUTED));
                }
                None => {
                    let (tone, text) = self.status_text();
                    icon_badge(ui, tone, 8.0);
                    ui.add(egui::Label::new(RichText::new(text).color(TEXT)).wrap());
                }
            });
        });
    }

    fn scan_progress(&mut self, ui: &mut egui::Ui) {
        card(ui, |ui| {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.label(RichText::new(self.t("Đang quét…", "Scanning…")).size(17.0).strong().color(TEXT));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let stopping = self.progress.cancelled();
                    if ui.add_enabled(!stopping, secondary_button(self.t("Dừng quét", "Stop scan"))).clicked() {
                        self.progress.cancel.store(true, Ordering::Relaxed);
                    }
                });
            });
            let files = self.progress.files.load(Ordering::Relaxed);
            let bytes = format_size(self.progress.bytes.load(Ordering::Relaxed));
            ui.label(
                RichText::new(if self.english {
                    format!("Found {files} files • {bytes}")
                } else {
                    format!("Đã tìm thấy {files} tệp • {bytes}")
                })
                .color(TEXT),
            );
            let current = self.progress.current.lock().map(|current| current.clone()).unwrap_or_default();
            if !current.is_empty() {
                ui.add(egui::Label::new(RichText::new(current).small().color(MUTED)).truncate());
            }
        });
        ui.add_space(12.0);
    }

    // ----------------------------------------------------------------- pages

    fn home_page(&mut self, ui: &mut egui::Ui) {
        page_header(
            ui,
            self.t("Dọn dẹp máy tính", "Clean up your PC"),
            self.t("Quét, xem lại rồi mới xóa — bạn luôn là người quyết định.", "Scan, review, then delete — you stay in control."),
        );
        if self.job == Some(Job::Scan) {
            self.scan_progress(ui);
        }
        let idle = self.idle();
        ui.columns(2, |columns| {
            card(&mut columns[0], |ui| {
                ui.label(RichText::new(self.t("Dọn rác nhanh", "Quick cleanup")).size(18.0).strong().color(TEXT));
                ui.add_space(4.0);
                bullet(
                    ui,
                    if self.english {
                        format!("Temporary files older than {} day(s)", self.temp_min_age_days)
                    } else {
                        format!("Tệp tạm cũ hơn {} ngày", self.temp_min_age_days)
                    },
                );
                bullet(ui, self.t("Cache trình duyệt (Chrome, Edge, Firefox, …)", "Browser caches (Chrome, Edge, Firefox, …)"));
                if self.app_caches {
                    bullet(ui, self.t("Cache Discord, Slack, Teams, VS Code", "Discord, Slack, Teams, VS Code caches"));
                }
                if self.dev_caches {
                    bullet(ui, self.t("Cache npm, Yarn, pip, NuGet", "npm, Yarn, pip, NuGet caches"));
                }
                if self.old_dumps {
                    bullet(ui, self.t("Tệp dump ứng dụng cũ hơn 30 ngày", "App crash dumps older than 30 days"));
                }
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    if ui.add_enabled(idle, primary_button(self.t("Quét ngay", "Scan now"))).clicked() {
                        self.start_scan(self.cleanup_request());
                    }
                    if ui.link(self.t("Thêm mục quét…", "More locations…")).clicked() {
                        self.page = Page::Options;
                    }
                });
            });
            card(&mut columns[1], |ui| {
                ui.label(RichText::new(self.t("Tìm tệp lớn", "Find large files")).size(18.0).strong().color(TEXT));
                ui.add_space(4.0);
                ui.label(
                    RichText::new(self.t(
                        "Liệt kê tệp lớn trong thư mục bạn chọn để bạn tự quyết định giữ hay xóa.",
                        "Lists big files in a folder you pick so you can decide what to keep.",
                    ))
                    .color(MUTED),
                );
                ui.horizontal(|ui| {
                    ui.label(self.t("Từ", "At least"));
                    egui::ComboBox::from_id_salt("threshold").selected_text(format_size(self.large_min_size)).show_ui(ui, |ui| {
                        for size in LARGE_FILE_THRESHOLDS {
                            ui.selectable_value(&mut self.large_min_size, size, format_size(size));
                        }
                    });
                });
                if let Some(folder) = &self.folder {
                    ui.add(
                        egui::Label::new(
                            RichText::new(format!("{} {}", self.t("Thư mục:", "Folder:"), folder.display())).small().color(MUTED),
                        )
                        .truncate(),
                    );
                }
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    if ui.add_enabled(idle, primary_button(self.t("Chọn thư mục và quét…", "Choose folder & scan…"))).clicked() {
                        if let Some(folder) = rfd::FileDialog::new().pick_folder() {
                            self.folder = Some(folder.clone());
                            self.start_scan(ScanRequest::LargeFiles { folder, min_size: self.large_min_size });
                        }
                    }
                    if let Some(folder) = self.folder.clone() {
                        if ui.add_enabled(idle, secondary_button(self.t("Quét lại", "Rescan"))).clicked() {
                            self.start_scan(ScanRequest::LargeFiles { folder, min_size: self.large_min_size });
                        }
                    }
                });
            });
        });
        ui.add_space(12.0);
        card(ui, |ui| {
            ui.horizontal(|ui| {
                ui.vertical(|ui| {
                    ui.label(RichText::new(self.t("Thùng rác", "Recycle Bin")).size(18.0).strong().color(TEXT));
                    ui.label(
                        RichText::new(self.t(
                            "Kiểm tra dung lượng và xóa vĩnh viễn mọi thứ trong Thùng rác.",
                            "Check its size and permanently remove everything in it.",
                        ))
                        .color(MUTED),
                    );
                });
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.add_enabled(idle, secondary_button(self.t("Kiểm tra & làm trống…", "Check & empty…"))).clicked() {
                        self.start_bin_query();
                    }
                });
            });
        });
        ui.add_space(12.0);
        notice(
            ui,
            Tone::Info,
            self.t(
                "Mẹo: đóng trình duyệt và ứng dụng chat trước khi dọn để xóa được nhiều tệp hơn. Tệp đang được sử dụng sẽ tự động được bỏ qua.",
                "Tip: close your browsers and chat apps before cleaning to free more space. Files in use are skipped automatically.",
            ),
        );
    }

    fn options_page(&mut self, ui: &mut egui::Ui) {
        page_header(
            ui,
            self.t("Tùy chọn quét", "Scan options"),
            self.t(
                "Chọn thêm vị trí cho “Dọn rác nhanh”. Mọi vị trí đều nằm trong hồ sơ người dùng của bạn.",
                "Add locations to Quick cleanup. Everything is inside your own user profile.",
            ),
        );
        egui::ScrollArea::vertical().auto_shrink([false; 2]).show(ui, |ui| {
            card(ui, |ui| {
                ui.label(RichText::new(self.t("Tệp tạm (TEMP)", "Temporary files (TEMP)")).strong().color(TEXT));
                ui.horizontal(|ui| {
                    ui.label(RichText::new(self.t("Chỉ xóa tệp không thay đổi trong ít nhất", "Only files unchanged for at least")).color(MUTED));
                    let label = |days: u64| if self.english { format!("{days} day(s)") } else { format!("{days} ngày") };
                    egui::ComboBox::from_id_salt("temp-age").selected_text(label(self.temp_min_age_days)).show_ui(ui, |ui| {
                        for days in TEMP_AGE_CHOICES {
                            ui.selectable_value(&mut self.temp_min_age_days, days, label(days));
                        }
                    });
                });
                ui.label(RichText::new(self.t("Tệp tạm mới có thể vẫn đang được trình cài đặt hoặc ứng dụng sử dụng.", "Recent temp files may still be used by an installer or running app.")).small().color(MUTED));
            });
            ui.add_space(10.0);
            card(ui, |ui| {
                let label = RichText::new(self.t("Cache ứng dụng", "App caches")).strong().color(TEXT);
                ui.checkbox(&mut self.app_caches, label);
                ui.label(RichText::new(self.t("Discord, Slack, Microsoft Teams, Visual Studio Code — chỉ các thư mục cache hiển thị có thể tự tạo lại.", "Discord, Slack, Microsoft Teams, Visual Studio Code — only render caches that are rebuilt automatically.")).color(MUTED));
            });
            ui.add_space(10.0);
            card(ui, |ui| {
                let label = RichText::new(self.t("Cache công cụ lập trình", "Developer caches")).strong().color(TEXT);
                ui.checkbox(&mut self.dev_caches, label);
                ui.label(RichText::new(self.t("npm, Yarn, Python pip, cache HTTP NuGet (.NET). Không đụng tới package đã cài hay kho package NuGet toàn cục.", "npm, Yarn, Python pip, .NET NuGet HTTP cache. Installed packages and the global NuGet store are left alone.")).color(MUTED));
            });
            ui.add_space(10.0);
            let english = self.english;
            card(ui, |ui| {
                egui::ComboBox::from_id_salt("additional-cleanup-folders")
                    .selected_text(self.t("Thư mục dọn dẹp bổ sung (tùy chọn)", "Additional cleanup folders (optional)"))
                    .show_ui(ui, |ui| {
                        ui.checkbox(&mut self.thumbnail_cache, tr(english, "Cache ảnh thu nhỏ và biểu tượng Windows", "Windows thumbnail and icon cache"));
                        ui.checkbox(&mut self.shader_cache, tr(english, "Cache shader DirectX / NVIDIA / AMD", "DirectX / NVIDIA / AMD shader caches"));
                        ui.checkbox(&mut self.app_logs, tr(english, "Log ứng dụng đã biết, cũ hơn 30 ngày", "Known app logs older than 30 days"));
                        ui.checkbox(&mut self.old_dumps, tr(english, "Tệp dump ứng dụng cũ hơn 30 ngày", "App crash dumps older than 30 days"));
                    });
                ui.label(RichText::new(self.t("Cache có thể được tạo lại. Log và dump có thể chứa thông tin hữu ích để tìm lỗi.", "Caches can be rebuilt. Logs and crash dumps may contain useful troubleshooting details.")).small().color(MUTED));
            });
            ui.add_space(10.0);
            card(ui, |ui| {
                let mut inspect = self.inspect_protected;
                if ui.checkbox(&mut inspect, self.t("Kiểm tra dung lượng Windows.old, WinSxS và Installer (chỉ đọc)", "Inspect Windows.old, WinSxS and Installer sizes (read-only)")).changed() {
                    if inspect {
                        self.dialog = Some(Dialog::ConfirmProtectedInspection);
                    } else {
                        self.inspect_protected = false;
                        self.protected_sizes.clear();
                    }
                }
                notice(
                    ui,
                    Tone::Warning,
                    self.t(
                        "Cảnh báo: các thư mục này chứa dữ liệu khôi phục và bảo trì Windows. App chỉ tính dung lượng; không quét tệp vào danh sách dọn dẹp và không xóa chúng.",
                        "Warning: these folders contain Windows rollback and servicing data. The app only calculates their sizes; files are never listed for cleanup or deleted.",
                    ),
                );
                if !self.protected_sizes.is_empty() {
                    for (name, bytes, present) in &self.protected_sizes {
                        let value = if *present { format_size(*bytes) } else { self.t("không tồn tại", "not present").to_string() };
                        ui.label(RichText::new(format!("{name}: {value}")).color(MUTED));
                    }
                }
                if self.inspect_protected && ui.add_enabled(self.idle(), secondary_button(self.t("Kiểm tra dung lượng", "Check sizes now"))).clicked() {
                    self.start_protected_inspection();
                }
            });
            ui.add_space(10.0);
            notice(
                ui,
                Tone::Info,
                self.t(
                    "Luôn loại trừ: Windows, Windows.old, Program Files, ProgramData, tệp .sys, tệp hệ thống, tệp OneDrive chỉ có trên cloud, cookie, mật khẩu và lịch sử duyệt web.",
                    "Always excluded: Windows, Windows.old, Program Files, ProgramData, .sys and system files, cloud-only OneDrive files, cookies, passwords and browsing history.",
                ),
            );
            ui.add_space(12.0);
            ui.horizontal(|ui| {
                if ui.add_enabled(self.idle(), primary_button(self.t("Quét với tùy chọn này", "Scan with these options"))).clicked() {
                    self.start_scan(self.cleanup_request());
                    self.page = Page::Home;
                }
            });
        });
    }

    fn results_page(&mut self, ui: &mut egui::Ui) {
        let subtitle = match &self.last_scan {
            Some(ScanRequest::LargeFiles { folder, min_size }) => {
                if self.english {
                    format!("Files of {} or more in {}", format_size(*min_size), folder.display())
                } else {
                    format!("Tệp từ {} trở lên trong {}", format_size(*min_size), folder.display())
                }
            }
            Some(ScanRequest::Cleanup { .. }) => {
                self.t("Tệp tạm và cache có thể xóa an toàn", "Temporary files and caches that can be removed").to_string()
            }
            None => self.t("Chưa có lần quét nào", "No scan yet").to_string(),
        };
        page_header(ui, self.t("Kết quả quét", "Scan results"), &subtitle);
        if self.job == Some(Job::Scan) {
            self.scan_progress(ui);
            return;
        }
        if self.items.is_empty() {
            card(ui, |ui| {
                ui.vertical_centered(|ui| {
                    ui.add_space(24.0);
                    icon_badge(ui, Tone::Success, 26.0);
                    let text = if self.last_scan.is_some() {
                        self.t("Không còn gì để dọn ở đây. Máy bạn đang gọn gàng!", "Nothing left to clean here. Your PC is tidy!")
                    } else {
                        self.t("Hãy bắt đầu bằng một lần quét ở trang Tổng quan.", "Start with a scan on the Overview page.")
                    };
                    ui.label(RichText::new(text).size(16.0).color(TEXT));
                    ui.add_space(8.0);
                    if ui.add(primary_button(self.t("Về Tổng quan", "Go to Overview"))).clicked() {
                        self.page = Page::Home;
                    }
                    ui.add_space(24.0);
                });
            });
            return;
        }

        // Toolbar: search and review-level filters.
        ui.horizontal_wrapped(|ui| {
            let hint = self.t("Tìm theo tên, thư mục hoặc nhóm…", "Search name, folder or group…");
            let search = ui.add(egui::TextEdit::singleline(&mut self.search).hint_text(hint).desired_width(280.0));
            if search.changed() {
                self.filter_dirty = true;
            }
            ui.add_space(8.0);
            for risk in [Risk::Normal, Risk::Warning, Risk::Dangerous] {
                let count = self.items.iter().filter(|item| item.risk() == risk).count();
                if count == 0 {
                    continue;
                }
                let index = risk_index(risk);
                let shown = self.show_risk[index];
                let text = RichText::new(format!("{}  {count}", risk_label(risk, self.english))).color(if shown {
                    risk_color(risk)
                } else {
                    MUTED
                });
                let button = egui::Button::new(text)
                    .fill(if shown { risk_fill(risk) } else { Color32::WHITE })
                    .stroke(Stroke::new(1.0, if shown { risk_color(risk).gamma_multiply(0.4) } else { CARD_STROKE }))
                    .corner_radius(CornerRadius::same(14));
                if ui.add(button).on_hover_text(self.t("Hiện/ẩn nhóm này", "Show/hide this group")).clicked() {
                    self.show_risk[index] = !shown;
                    self.filter_dirty = true;
                }
            }
        });
        ui.label(
            RichText::new(self.t(
                "An toàn = cache đã nhận diện • Nên xem lại = tệp tạm hoặc dump cũ • Cẩn thận = tệp lớn có thể là dữ liệu cá nhân",
                "Safe = recognized cache • Review = temp file or old crash dump • Careful = large file that may be personal data",
            ))
            .small()
            .color(MUTED),
        );
        self.refresh_filter();
        ui.add_space(4.0);

        // Selection bar.
        let (selected_count, selected_bytes) =
            self.items.iter().filter(|item| item.selected).fold((0usize, 0u64), |(count, bytes), item| (count + 1, bytes + item.size));
        let visible_dangerous = self.visible.iter().any(|&index| self.items[index].risk() == Risk::Dangerous);
        let idle = self.idle();
        egui::Frame::new()
            .fill(if selected_count > 0 { ACCENT_SOFT } else { Color32::WHITE })
            .stroke(Stroke::new(1.0, CARD_STROKE))
            .corner_radius(CornerRadius::same(10))
            .inner_margin(Margin::symmetric(12, 8))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal(|ui| {
                    let select_hint = if visible_dangerous {
                        self.t(
                            "Chọn các mục đang hiển thị, trừ tệp lớn (nhóm Cẩn thận). Hãy tích từng tệp lớn sau khi kiểm tra.",
                            "Selects shown items except large files (Careful). Tick large files one by one after checking them.",
                        )
                    } else {
                        self.t("Chọn tất cả các mục đang hiển thị", "Select every shown item")
                    };
                    if ui.add(secondary_button(self.t("Chọn mục đang hiển thị", "Select shown"))).on_hover_text(select_hint).clicked()
                    {
                        for &index in &self.visible {
                            let item = &mut self.items[index];
                            if item.risk() != Risk::Dangerous {
                                item.selected = true;
                            }
                        }
                    }
                    if ui.add_enabled(selected_count > 0, secondary_button(self.t("Bỏ chọn", "Clear"))).clicked() {
                        for item in &mut self.items {
                            item.selected = false;
                        }
                    }
                    if let Some(request) = self.last_scan.clone() {
                        if ui.add_enabled(idle, secondary_button(self.t("Quét lại", "Rescan"))).clicked() {
                            self.start_scan(request);
                        }
                    }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let label = if self.english {
                            format!("Delete {selected_count} files…")
                        } else {
                            format!("Xóa {selected_count} tệp…")
                        };
                        if ui.add_enabled(idle && selected_count > 0, danger_button(label)).clicked() {
                            self.dialog = Some(Dialog::ConfirmDelete { acknowledged: false });
                        }
                        let summary = if self.english {
                            format!("{selected_count} selected • {}", format_size(selected_bytes))
                        } else {
                            format!("Đã chọn {selected_count} • {}", format_size(selected_bytes))
                        };
                        ui.label(RichText::new(summary).strong().color(TEXT));
                    });
                });
            });
        ui.add_space(6.0);

        if self.visible.is_empty() {
            notice(ui, Tone::Info, self.t("Không có mục nào khớp bộ lọc hiện tại.", "No items match the current filters."));
            return;
        }
        self.results_table(ui);
    }

    fn results_table(&mut self, ui: &mut egui::Ui) {
        let english = self.english;
        let items = &mut self.items;
        let visible = &self.visible;
        let header = |ui: &mut egui::Ui, text: &str| {
            ui.label(RichText::new(text).strong().color(MUTED));
        };
        egui::Frame::new()
            .fill(Color32::WHITE)
            .stroke(Stroke::new(1.0, CARD_STROKE))
            .corner_radius(CornerRadius::same(10))
            .inner_margin(Margin::same(6))
            .show(ui, |ui| {
                // Highlight selected rows softly so their text stays readable.
                ui.visuals_mut().selection.bg_fill = Color32::from_rgb(226, 234, 255);
                TableBuilder::new(ui)
                    .striped(true)
                    .resizable(false)
                    .auto_shrink([false; 2])
                    .cell_layout(egui::Layout::left_to_right(egui::Align::Center))
                    .column(Column::exact(30.0))
                    .column(Column::exact(86.0))
                    .column(Column::exact(104.0))
                    .column(Column::initial(150.0).at_least(90.0).clip(true))
                    .column(Column::remainder().at_least(160.0).clip(true))
                    .column(Column::exact(if platform::CAN_REVEAL { 44.0 } else { 0.0 }))
                    .header(26.0, |mut row| {
                        row.col(|_| {});
                        row.col(|ui| header(ui, tr(english, "Dung lượng", "Size")));
                        row.col(|ui| header(ui, tr(english, "Đánh giá", "Review")));
                        row.col(|ui| header(ui, tr(english, "Nhóm", "Group")));
                        row.col(|ui| header(ui, tr(english, "Vị trí", "Location")));
                        row.col(|_| {});
                    })
                    .body(|body| {
                        body.rows(28.0, visible.len(), |mut row| {
                            let item = &mut items[visible[row.index()]];
                            let risk = item.risk();
                            row.set_selected(item.selected);
                            row.col(|ui| {
                                ui.checkbox(&mut item.selected, "");
                            });
                            row.col(|ui| {
                                ui.label(RichText::new(format_size(item.size)).strong().color(TEXT));
                            });
                            row.col(|ui| {
                                egui::Frame::new()
                                    .fill(risk_fill(risk))
                                    .corner_radius(CornerRadius::same(10))
                                    .inner_margin(Margin::symmetric(8, 2))
                                    .show(ui, |ui| {
                                        ui.label(RichText::new(risk_label(risk, english)).small().color(risk_color(risk)));
                                    });
                            });
                            row.col(|ui| {
                                ui.add(egui::Label::new(RichText::new(item.category.label(english)).color(MUTED)).truncate());
                            });
                            row.col(|ui| {
                                // File name first, then its folder: the part people recognize stays visible.
                                let name = item.path.file_name().map(|name| name.to_string_lossy().into_owned()).unwrap_or_default();
                                let folder = item.path.parent().map(|parent| parent.display().to_string()).unwrap_or_default();
                                let full = item.path.display().to_string();
                                ui.add(egui::Label::new(RichText::new(name).color(TEXT))).on_hover_text(&full);
                                ui.add(egui::Label::new(RichText::new(folder).small().color(MUTED)).truncate()).on_hover_text(&full);
                            });
                            row.col(|ui| {
                                if platform::CAN_REVEAL
                                    && ui
                                        .add(egui::Button::new(RichText::new(tr(english, "Mở", "Open")).small().color(ACCENT)).frame(false))
                                        .on_hover_text(tr(english, "Mở vị trí trong File Explorer", "Show in File Explorer"))
                                        .clicked()
                                {
                                    platform::reveal_in_explorer(&item.path);
                                }
                            });
                        });
                    });
            });
    }

    // --------------------------------------------------------------- dialogs

    fn dialogs(&mut self, ctx: &egui::Context) {
        let Some(dialog) = &mut self.dialog else { return };
        let english = self.english;
        let mut close = false;
        let mut confirmed = false;
        match dialog {
            Dialog::ConfirmDelete { acknowledged } => {
                let selected: Vec<&Item> = self.items.iter().filter(|item| item.selected).collect();
                let bytes: u64 = selected.iter().map(|item| item.size).sum();
                let dangerous = selected.iter().filter(|item| item.risk() == Risk::Dangerous).count();
                let mut groups: BTreeMap<&'static str, (usize, u64)> = BTreeMap::new();
                for item in &selected {
                    let entry = groups.entry(item.category.label(english)).or_default();
                    entry.0 += 1;
                    entry.1 += item.size;
                }
                let response = egui::Modal::new(egui::Id::unique("confirm-delete")).frame(dialog_frame()).show(ctx, |ui| {
                    ui.set_width(440.0);
                    let title = if english {
                        format!("Permanently delete {} files?", selected.len())
                    } else {
                        format!("Xóa vĩnh viễn {} tệp?", selected.len())
                    };
                    ui.label(RichText::new(title).size(20.0).strong().color(TEXT));
                    ui.label(
                        RichText::new(if english {
                            format!("This frees about {}.", format_size(bytes))
                        } else {
                            format!("Sẽ giải phóng khoảng {}.", format_size(bytes))
                        })
                        .color(MUTED),
                    );
                    ui.add_space(6.0);
                    for (label, (count, size)) in groups.iter().take(8) {
                        ui.horizontal(|ui| {
                            ui.label(RichText::new(*label).color(TEXT));
                            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                ui.label(RichText::new(format!("{count} • {}", format_size(*size))).color(MUTED));
                            });
                        });
                    }
                    if groups.len() > 8 {
                        ui.label(RichText::new("…").color(MUTED));
                    }
                    ui.add_space(6.0);
                    notice(
                        ui,
                        Tone::Warning,
                        tr(
                            english,
                            "Tệp sẽ bị xóa hẳn, không chuyển vào Thùng rác và không thể khôi phục.",
                            "Files are removed for good. They do not go to the Recycle Bin and cannot be restored.",
                        ),
                    );
                    if dangerous > 0 {
                        ui.add_space(4.0);
                        notice(
                            ui,
                            Tone::Error,
                            if english {
                                format!("{dangerous} of these are large files that may be your personal data.")
                            } else {
                                format!("Có {dangerous} tệp lớn có thể là dữ liệu cá nhân của bạn.")
                            },
                        );
                        ui.checkbox(
                            acknowledged,
                            tr(
                                english,
                                "Tôi đã kiểm tra các tệp lớn và chắc chắn muốn xóa",
                                "I have checked the large files and want to delete them",
                            ),
                        );
                    }
                    ui.add_space(10.0);
                    ui.horizontal(|ui| {
                        if ui.add(secondary_button(tr(english, "Hủy", "Cancel"))).clicked() {
                            close = true;
                        }
                        let allowed = dangerous == 0 || *acknowledged;
                        if ui.add_enabled(allowed, danger_button(tr(english, "Xóa vĩnh viễn", "Delete permanently"))).clicked() {
                            confirmed = true;
                        }
                    });
                });
                if response.should_close() {
                    close = true;
                }
                if confirmed {
                    self.dialog = None;
                    self.start_delete();
                    return;
                }
            }
            Dialog::ConfirmRecycle(info) => {
                let info = *info;
                let response = egui::Modal::new(egui::Id::unique("confirm-recycle")).frame(dialog_frame()).show(ctx, |ui| {
                    ui.set_width(420.0);
                    ui.label(RichText::new(tr(english, "Làm trống Thùng rác?", "Empty the Recycle Bin?")).size(20.0).strong().color(TEXT));
                    let detail = match (info, english) {
                        (Some(info), true) => format!("The Recycle Bin holds {} items ({}).", info.items, format_size(info.bytes)),
                        (Some(info), false) => format!("Thùng rác đang có {} mục ({}).", info.items, format_size(info.bytes)),
                        (None, true) => "The size of the Recycle Bin could not be read.".to_string(),
                        (None, false) => "Không đọc được dung lượng Thùng rác.".to_string(),
                    };
                    ui.label(RichText::new(detail).color(MUTED));
                    ui.add_space(6.0);
                    notice(
                        ui,
                        Tone::Warning,
                        tr(
                            english,
                            "Mọi mục trong Thùng rác trên tất cả ổ đĩa sẽ bị xóa vĩnh viễn.",
                            "Everything in the Recycle Bin on every drive will be permanently deleted.",
                        ),
                    );
                    ui.add_space(10.0);
                    ui.horizontal(|ui| {
                        if ui.add(secondary_button(tr(english, "Hủy", "Cancel"))).clicked() {
                            close = true;
                        }
                        if ui.add(danger_button(tr(english, "Làm trống vĩnh viễn", "Empty permanently"))).clicked() {
                            confirmed = true;
                        }
                    });
                });
                if response.should_close() {
                    close = true;
                }
                if confirmed {
                    self.dialog = None;
                    self.start_bin_empty();
                    return;
                }
            }
            Dialog::ConfirmProtectedInspection => {
                let response = egui::Modal::new(egui::Id::unique("confirm-protected-inspection")).frame(dialog_frame()).show(ctx, |ui| {
                    ui.set_width(440.0);
                    ui.label(RichText::new(tr(english, "Kiểm tra thư mục Windows được bảo vệ?", "Inspect protected Windows folders?")).size(20.0).strong().color(TEXT));
                    notice(
                        ui,
                        Tone::Warning,
                        tr(
                            english,
                            "Windows.old, WinSxS và Installer chứa dữ liệu khôi phục, bảo trì hoặc sửa chữa ứng dụng. Chỉ tổng dung lượng được tính. App không quét tệp vào kết quả dọn dẹp và không xóa dữ liệu.",
                            "Windows.old, WinSxS and Installer contain Windows rollback, servicing or app repair data. Only total sizes are calculated. Files are not added to cleanup results and nothing is deleted.",
                        ),
                    );
                    ui.add_space(10.0);
                    ui.horizontal(|ui| {
                        if ui.add(secondary_button(tr(english, "Hủy", "Cancel"))).clicked() { close = true; }
                        if ui.add(primary_button(tr(english, "Tiếp tục kiểm tra dung lượng", "Continue with size check"))).clicked() { confirmed = true; }
                    });
                });
                if response.should_close() {
                    close = true;
                }
            }
        }
        if confirmed {
            self.dialog = None;
            self.inspect_protected = true;
            self.start_protected_inspection();
            return;
        }
        if close {
            self.dialog = None;
        }
    }
}

impl eframe::App for CleanerApp {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        self.handle_messages();
        let ctx = ui.ctx().clone();
        self.sidebar(ui);
        self.status_bar(ui);
        egui::CentralPanel::default().frame(egui::Frame::new().fill(BACKGROUND).inner_margin(Margin::symmetric(28, 22))).show(ui, |ui| {
            match self.page {
                Page::Home => {
                    egui::ScrollArea::vertical().auto_shrink([false; 2]).show(ui, |ui| self.home_page(ui));
                }
                Page::Options => self.options_page(ui),
                Page::Results => self.results_page(ui),
            }
        });
        self.dialogs(&ctx);
        if self.job.is_some() {
            ctx.request_repaint_after(Duration::from_millis(120));
        }
    }
}
