//! OneDrive "Free up space" card on the "Move to another drive" page.

use super::*;

impl CleanerApp {
    fn measure_onedrive(&mut self) {
        if self.idle() {
            self.spawn(Job::OneDrive, || {
                let sizes = onedrive::roots()
                    .into_iter()
                    .map(|root| {
                        let (bytes, files) = onedrive::local_size(&root);
                        (root, bytes, files)
                    })
                    .collect();
                WorkerMsg::OneDriveSizes(sizes)
            });
        }
    }

    pub(super) fn onedrive_freed(&mut self, folder: PathBuf, before: u64, result: Result<(), String>) {
        let english = self.english;
        match result {
            Ok(()) => {
                let entry = history::Entry::now(history::Action::Setting, before, "OneDrive: online-only", folder.display().to_string());
                let _ = history::append(&[entry]);
                self.history_loaded = false;
                let text = if english {
                    format!(
                        "Marked {} as online-only. OneDrive removes up to {} of local copies in the background over the next minutes.",
                        folder.display(),
                        format_size(before)
                    )
                } else {
                    format!(
                        "Đã đặt {} thành \"chỉ trên mạng\". OneDrive sẽ xóa tối đa {} bản sao trên máy trong vài phút tới.",
                        folder.display(),
                        format_size(before)
                    )
                };
                self.say(Tone::Success, text);
            }
            Err(error) => {
                let text = if english {
                    format!("Could not free up OneDrive space ({error}).")
                } else {
                    format!("Không giải phóng được OneDrive ({error}).")
                };
                self.say(Tone::Error, text);
            }
        }
        self.onedrive_sizes = None;
    }

    pub(super) fn onedrive_card(&mut self, ui: &mut egui::Ui) {
        let english = self.english;
        let idle = self.idle();
        let roots = onedrive::roots();
        ui.label(
            RichText::new(tr(english, "OneDrive: chỉ giữ trên đám mây", "OneDrive: keep online only")).size(18.0).strong().color(TEXT),
        );
        ui.label(
            RichText::new(tr(
                english,
                "Biến tệp OneDrive đã tải về thành tệp \"chỉ trên mạng\" (giống lệnh \"Giải phóng dung lượng\" của OneDrive). Tệp vẫn hiện trong Explorer và tự tải lại khi bạn mở.",
                "Turns downloaded OneDrive files into online-only files (like OneDrive's own \"Free up space\"). They still show in Explorer and download again when you open them.",
            ))
            .color(MUTED),
        );
        ui.add_space(6.0);
        let mut chosen: Option<PathBuf> = None;
        card(ui, |ui| {
            if roots.is_empty() {
                ui.label(
                    RichText::new(tr(english, "Không tìm thấy thư mục OneDrive trên máy này.", "No OneDrive folder found on this PC."))
                        .color(MUTED),
                );
                return;
            }
            for (row, root) in roots.iter().enumerate() {
                if row > 0 {
                    ui.separator();
                }
                let measured = self.onedrive_sizes.as_ref().and_then(|sizes| sizes.iter().find(|(path, _, _)| path == root)).cloned();
                ui.horizontal(|ui| {
                    ui.vertical(|ui| {
                        let name =
                            root.file_name().map(|name| name.to_string_lossy().into_owned()).unwrap_or_else(|| root.display().to_string());
                        ui.label(RichText::new(name).strong().color(TEXT));
                        let detail = match (measured, english) {
                            (Some((_, bytes, files)), true) => format!("{} in {files} files stored on this PC", format_size(bytes)),
                            (Some((_, bytes, files)), false) => format!("{} trong {files} tệp đang lưu trên máy", format_size(bytes)),
                            (None, _) => root.display().to_string(),
                        };
                        ui.label(RichText::new(detail).small().color(MUTED));
                    });
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui.add_enabled(idle && cfg!(windows), secondary_button(tr(english, "Cả thư mục…", "Whole folder…"))).clicked()
                        {
                            chosen = Some(root.clone());
                        }
                        if ui
                            .add_enabled(idle && cfg!(windows), secondary_button(tr(english, "Chọn thư mục con…", "Choose subfolder…")))
                            .clicked()
                        {
                            if let Some(picked) = rfd::FileDialog::new().set_directory(root).pick_folder() {
                                if onedrive::is_inside_onedrive(&picked, &roots) {
                                    chosen = Some(picked);
                                } else {
                                    self.say(
                                        Tone::Warning,
                                        tr(english, "Thư mục đó không nằm trong OneDrive.", "That folder is not inside OneDrive."),
                                    );
                                }
                            }
                        }
                    });
                });
            }
            ui.add_space(6.0);
            if ui.add_enabled(idle, secondary_button(tr(english, "Đo dung lượng trên máy", "Measure local size"))).clicked() {
                self.measure_onedrive();
            }
        });
        if let Some(folder) = chosen {
            self.dialog = Some(Dialog::OneDrive(folder));
        }
    }

    pub(super) fn onedrive_dialog(&mut self, ctx: &egui::Context) {
        let english = self.english;
        let Some(Dialog::OneDrive(folder)) = &self.dialog else { return };
        let folder = folder.clone();
        let mut close = false;
        let mut confirmed = false;
        let response = egui::Modal::new(egui::Id::unique("confirm-onedrive")).frame(dialog_frame()).show(ctx, |ui| {
            ui.set_width(460.0);
            ui.label(RichText::new(tr(english, "Chỉ giữ trên OneDrive?", "Keep these files online only?")).size(20.0).strong().color(TEXT));
            ui.label(RichText::new(folder.display().to_string()).color(MUTED));
            ui.add_space(6.0);
            bullet(
                ui,
                tr(
                    english,
                    "Không tệp nào bị xóa khỏi OneDrive. Bản sao trên máy được gỡ để lấy lại dung lượng.",
                    "Nothing is deleted from OneDrive. Only the copies on this PC are removed.",
                ),
            );
            bullet(
                ui,
                tr(
                    english,
                    "Cần mạng để mở lại tệp. Tệp đang đánh dấu \"Luôn giữ trên thiết bị này\" cũng sẽ bị bỏ đánh dấu.",
                    "Opening a file needs the internet again. Files marked \"Always keep on this device\" lose that mark too.",
                ),
            );
            bullet(
                ui,
                tr(
                    english,
                    "Tệp chưa đồng bộ xong hoặc đang mở sẽ được OneDrive giữ lại cho tới khi xong.",
                    "Files that are not synced yet or are open stay on this PC until OneDrive is done.",
                ),
            );
            ui.add_space(10.0);
            ui.horizontal(|ui| {
                if ui.add(secondary_button(tr(english, "Hủy", "Cancel"))).clicked() {
                    close = true;
                }
                if ui.add(primary_button(tr(english, "Giải phóng dung lượng", "Free up space"))).clicked() {
                    confirmed = true;
                }
            });
        });
        if response.should_close() || close {
            self.dialog = None;
        }
        if confirmed {
            self.dialog = None;
            self.spawn(Job::OneDrive, move || {
                let (before, _) = onedrive::local_size(&folder);
                let result = onedrive::free_up(&folder);
                WorkerMsg::OneDriveFreed(folder, before, result)
            });
        }
    }
}
