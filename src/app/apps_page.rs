//! "Installed apps" page: desktop programs sorted by size, removed with their own uninstaller.

use super::*;
use crate::apps;

impl CleanerApp {
    fn load_apps(&mut self) {
        if self.idle() {
            self.spawn(Job::LoadApps, || WorkerMsg::AppsLoaded(apps::installed_apps()));
        }
    }

    pub(super) fn apps_page(&mut self, ui: &mut egui::Ui) {
        let english = self.english;
        page_header(
            ui,
            tr(english, "Ứng dụng đã cài", "Installed apps"),
            tr(
                english,
                "Chương trình máy tính, xếp theo dung lượng. Gỡ cài đặt luôn chạy trình gỡ của chính chương trình đó.",
                "Desktop programs, biggest first. Uninstalling always runs the program's own uninstaller.",
            ),
        );
        if self.installed_apps.is_none() && self.idle() {
            self.load_apps();
        }
        let idle = self.idle();
        ui.horizontal(|ui| {
            let hint = tr(english, "Tìm theo tên hoặc nhà phát hành…", "Search name or publisher…");
            ui.add(egui::TextEdit::singleline(&mut self.apps_search).hint_text(hint).desired_width(280.0));
            if ui.add_enabled(idle, secondary_button(tr(english, "Làm mới", "Refresh"))).clicked() {
                self.installed_apps = None;
            }
            if ui
                .add(secondary_button(tr(english, "Ứng dụng Store và tất cả ứng dụng…", "Store apps and all apps…")))
                .on_hover_text(tr(english, "Mở Cài đặt › Ứng dụng › Ứng dụng đã cài", "Opens Settings › Apps › Installed apps"))
                .clicked()
            {
                platform::open_in_explorer("ms-settings:appsfeatures");
            }
        });
        ui.label(
            RichText::new(tr(
                english,
                "Dung lượng do trình cài đặt báo cáo; dấu * là đo trực tiếp thư mục cài đặt. Ứng dụng Microsoft Store không có ở đây — hãy dùng nút bên trên.",
                "Sizes are reported by each installer; * means the install folder was measured. Microsoft Store apps are not listed here — use the button above.",
            ))
            .small()
            .color(MUTED),
        );
        ui.add_space(6.0);
        let Some(list) = &self.installed_apps else {
            card(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.label(RichText::new(tr(english, "Đang đọc danh sách ứng dụng…", "Reading installed apps…")).color(MUTED));
                });
            });
            return;
        };
        if list.is_empty() {
            notice(
                ui,
                Tone::Info,
                tr(
                    english,
                    "Không đọc được danh sách ứng dụng (chỉ có trên Windows).",
                    "No installed apps found (only available on Windows).",
                ),
            );
            return;
        }
        let needle = self.apps_search.trim().to_lowercase();
        let shown: Vec<&InstalledApp> = list
            .iter()
            .filter(|app| needle.is_empty() || app.name.to_lowercase().contains(&needle) || app.publisher.to_lowercase().contains(&needle))
            .collect();
        let total: u64 = shown.iter().map(|app| app.size).sum();
        ui.label(
            RichText::new(if english {
                format!("{} apps • {} in total", shown.len(), format_size(total))
            } else {
                format!("{} ứng dụng • tổng {}", shown.len(), format_size(total))
            })
            .strong()
            .color(TEXT),
        );
        let mut uninstall: Option<InstalledApp> = None;
        egui::Frame::new()
            .fill(Color32::WHITE)
            .stroke(Stroke::new(1.0, CARD_STROKE))
            .corner_radius(CornerRadius::same(10))
            .inner_margin(Margin::same(6))
            .show(ui, |ui| {
                TableBuilder::new(ui)
                    .striped(true)
                    .resizable(false)
                    .auto_shrink([false; 2])
                    .cell_layout(egui::Layout::left_to_right(egui::Align::Center))
                    .column(Column::exact(92.0))
                    .column(Column::remainder().at_least(220.0).clip(true))
                    .column(Column::initial(170.0).at_least(100.0).clip(true))
                    .column(Column::exact(if platform::CAN_REVEAL { 56.0 } else { 0.0 }))
                    .column(Column::exact(96.0))
                    .header(26.0, |mut row| {
                        for text in [
                            tr(english, "Dung lượng", "Size"),
                            tr(english, "Ứng dụng", "App"),
                            tr(english, "Nhà phát hành", "Publisher"),
                            "",
                            "",
                        ] {
                            row.col(|ui| {
                                ui.label(RichText::new(text).strong().color(MUTED));
                            });
                        }
                    })
                    .body(|body| {
                        body.rows(30.0, shown.len(), |mut row| {
                            let app = shown[row.index()];
                            row.col(|ui| {
                                let size = if app.size == 0 { "—".to_string() } else { format_size(app.size) };
                                let size = if app.measured { format!("{size} *") } else { size };
                                ui.label(RichText::new(size).strong().color(TEXT));
                            });
                            row.col(|ui| {
                                let mut text = app.name.clone();
                                if !app.version.is_empty() {
                                    text += &format!("  {}", app.version);
                                }
                                let label = ui.add(egui::Label::new(RichText::new(text).color(TEXT)).truncate());
                                if let Some(location) = &app.location {
                                    label.on_hover_text(location.display().to_string());
                                }
                            });
                            row.col(|ui| {
                                ui.add(egui::Label::new(RichText::new(&app.publisher).color(MUTED)).truncate());
                            });
                            row.col(|ui| {
                                if let Some(location) = &app.location {
                                    if platform::CAN_REVEAL
                                        && ui
                                            .add(
                                                egui::Button::new(RichText::new(tr(english, "Mở", "Open")).small().color(ACCENT))
                                                    .frame(false),
                                            )
                                            .on_hover_text(tr(english, "Mở thư mục cài đặt", "Open the install folder"))
                                            .clicked()
                                    {
                                        platform::open_in_explorer(&location.display().to_string());
                                    }
                                }
                            });
                            row.col(|ui| {
                                if ui
                                    .add_enabled(
                                        app.uninstall.is_some(),
                                        egui::Button::new(RichText::new(tr(english, "Gỡ cài đặt…", "Uninstall…")).small().color(DANGER)),
                                    )
                                    .clicked()
                                {
                                    uninstall = Some(app.clone());
                                }
                            });
                        });
                    });
            });
        if let Some(app) = uninstall {
            self.dialog = Some(Dialog::Uninstall(app));
        }
    }

    pub(super) fn apps_dialog(&mut self, ctx: &egui::Context) {
        let english = self.english;
        let Some(Dialog::Uninstall(app)) = &self.dialog else { return };
        let app = app.clone();
        let mut close = false;
        let mut confirmed = false;
        let response = egui::Modal::new(egui::Id::unique("confirm-uninstall")).frame(dialog_frame()).show(ctx, |ui| {
            ui.set_width(460.0);
            ui.label(
                RichText::new(if english { format!("Uninstall {}?", app.name) } else { format!("Gỡ cài đặt {}?", app.name) })
                    .size(20.0)
                    .strong()
                    .color(TEXT),
            );
            if app.size > 0 {
                ui.label(
                    RichText::new(if english { format!("About {}.", format_size(app.size)) } else { format!("Khoảng {}.", format_size(app.size)) })
                        .color(MUTED),
                );
            }
            ui.add_space(6.0);
            notice(
                ui,
                Tone::Warning,
                tr(
                    english,
                    "Trình gỡ cài đặt của chương trình sẽ mở ra; hãy làm theo các bước trong đó. Một số trình gỡ hỏi có xóa cả dữ liệu và cài đặt của bạn không — hãy đọc kỹ.",
                    "The program's own uninstaller opens; follow its steps. Some uninstallers ask whether to remove your data and settings too — read carefully.",
                ),
            );
            ui.add_space(10.0);
            ui.horizontal(|ui| {
                if ui.add(secondary_button(tr(english, "Hủy", "Cancel"))).clicked() {
                    close = true;
                }
                if ui.add(danger_button(tr(english, "Mở trình gỡ cài đặt", "Open uninstaller"))).clicked() {
                    confirmed = true;
                }
            });
        });
        if response.should_close() || close {
            self.dialog = None;
        }
        if confirmed {
            self.dialog = None;
            match apps::uninstall(&app) {
                Ok(()) => {
                    let entry =
                        history::Entry::now(history::Action::Uninstalled, app.size, &app.name, app.uninstall.clone().unwrap_or_default());
                    let _ = history::append(&[entry]);
                    self.history_loaded = false;
                    let text = if english {
                        format!("Started the uninstaller of {}. Press Refresh when it is done.", app.name)
                    } else {
                        format!("Đã mở trình gỡ cài đặt của {}. Bấm Làm mới khi gỡ xong.", app.name)
                    };
                    self.say(Tone::Info, text);
                }
                Err(code) => {
                    let text = if english {
                        format!("Could not start the uninstaller (error {code}). Try Windows Settings › Apps.")
                    } else {
                        format!("Không mở được trình gỡ cài đặt (lỗi {code}). Hãy thử trong Cài đặt Windows › Ứng dụng.")
                    };
                    self.say(Tone::Error, text);
                }
            }
        }
    }
}
