//! "Move to another drive" page: user folders and developer caches.

use super::*;
use std::path::Path;

fn folder_label(folder: KnownFolder, english: bool) -> &'static str {
    let (vi, en) = match folder {
        KnownFolder::Desktop => ("Màn hình nền", "Desktop"),
        KnownFolder::Documents => ("Tài liệu", "Documents"),
        KnownFolder::Downloads => ("Tải xuống", "Downloads"),
        KnownFolder::Music => ("Nhạc", "Music"),
        KnownFolder::Pictures => ("Ảnh", "Pictures"),
        KnownFolder::Videos => ("Video", "Videos"),
    };
    tr(english, vi, en)
}

fn same_path(a: &Path, b: &Path) -> bool {
    a.to_string_lossy().trim_end_matches(['\\', '/']).eq_ignore_ascii_case(b.to_string_lossy().trim_end_matches(['\\', '/']))
}

/// Where a folder goes when the user picks `picked`: `picked\Documents`, unless they
/// already picked an empty folder with that name.
fn target_for(picked: &Path, name: &str) -> PathBuf {
    let already_named = picked.file_name().is_some_and(|last| last.to_string_lossy().eq_ignore_ascii_case(name));
    let empty = std::fs::read_dir(picked).map(|mut entries| entries.next().is_none()).unwrap_or(false);
    if already_named && empty {
        picked.to_path_buf()
    } else {
        picked.join(name)
    }
}

/// Folder or cache name with its size underneath, in a fixed-width column.
fn name_block(ui: &mut egui::Ui, name: &str, size: u64) {
    ui.allocate_ui_with_layout(egui::vec2(170.0, 40.0), egui::Layout::top_down(egui::Align::LEFT), |ui| {
        ui.set_width(170.0);
        ui.spacing_mut().item_spacing.y = 2.0;
        ui.label(RichText::new(name).strong().color(TEXT));
        ui.label(RichText::new(format_size(size)).small().color(MUTED));
    });
}

/// The current location, filling the space left in a right-to-left row.
fn path_label(ui: &mut egui::Ui, path: Option<&Path>) {
    let text = path.map(|path| path.display().to_string()).unwrap_or_default();
    ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
        ui.add(egui::Label::new(RichText::new(&text).color(MUTED)).truncate()).on_hover_text(&text);
    });
}

fn badge(ui: &mut egui::Ui, text: &str, fg: Color32, bg: Color32) {
    egui::Frame::new().fill(bg).corner_radius(CornerRadius::same(10)).inner_margin(Margin::symmetric(8, 2)).show(ui, |ui| {
        ui.label(RichText::new(text).small().color(fg));
    });
}

impl CleanerApp {
    fn load_relocate_info(&mut self) {
        if !self.idle() {
            return;
        }
        self.spawn(Job::Measure, || {
            let folders = KnownFolder::ALL
                .into_iter()
                .map(|folder| {
                    let path = platform::known_folder_path(folder);
                    let size = path.as_deref().map(|path| relocate::folder_size(path).0).unwrap_or(0);
                    let onedrive = path.as_deref().is_some_and(relocate::is_onedrive_path);
                    FolderInfo { folder, path, default: relocate::default_folder_path(folder), size, onedrive }
                })
                .collect();
            let caches = DevCache::ALL
                .into_iter()
                .map(|cache| {
                    let path = cache.current_path();
                    let size = path.as_deref().map(|path| relocate::folder_size(path).0).unwrap_or(0);
                    CacheInfo { cache, path, custom: cache.custom_path().is_some(), size }
                })
                .collect();
            WorkerMsg::RelocateInfo(folders, caches)
        });
    }

    pub(super) fn moved(&mut self, folder: KnownFolder, result: Result<MoveReport, MoveError>) {
        let name = folder_label(folder, self.english);
        match result {
            Ok(report) => {
                let path = platform::known_folder_path(folder).map(|path| path.display().to_string()).unwrap_or_default();
                let _ = history::append(&[history::Entry::now(history::Action::Moved, report.bytes, folder.folder_name(), path.clone())]);
                let mut text = if self.english {
                    format!("{name} moved to {path} ({} files, {}).", report.files, format_size(report.bytes))
                } else {
                    format!("Đã chuyển {name} sang {path} ({} tệp, {}).", report.files, format_size(report.bytes))
                };
                if report.left_behind > 0 {
                    text += &if self.english {
                        format!(" {} files were in use and stayed in the old folder; you can delete them later.", report.left_behind)
                    } else {
                        format!(" {} tệp đang được dùng nên vẫn còn ở thư mục cũ; bạn có thể xóa sau.", report.left_behind)
                    };
                }
                self.say(if report.left_behind > 0 { Tone::Warning } else { Tone::Success }, text);
                self.history_loaded = false;
            }
            Err(error) => {
                let text = format!("{name}: {}", error.describe(self.english));
                self.say(if error == MoveError::Cancelled { Tone::Warning } else { Tone::Error }, text);
            }
        }
        self.drives = platform::drives();
        self.relocate_loaded = false;
    }

    pub(super) fn cache_set(&mut self, cache: DevCache, result: Result<u64, i32>) {
        match result {
            Ok(freed) => {
                let path = cache.current_path().map(|path| path.display().to_string()).unwrap_or_default();
                let _ = history::append(&[history::Entry::now(history::Action::Setting, freed, cache.name(), path.clone())]);
                let text = if self.english {
                    format!(
                        "{} now uses {path}. Freed {} at the old location. Reopen terminals and IDEs to apply.",
                        cache.name(),
                        format_size(freed)
                    )
                } else {
                    format!(
                        "{} giờ dùng {path}. Đã giải phóng {} ở vị trí cũ. Hãy mở lại terminal và IDE để áp dụng.",
                        cache.name(),
                        format_size(freed)
                    )
                };
                self.say(Tone::Success, text);
                self.history_loaded = false;
            }
            Err(code) => {
                let text = if self.english {
                    format!("Could not change {} (error 0x{:08X}).", cache.name(), code as u32)
                } else {
                    format!("Không đổi được {} (mã lỗi 0x{:08X}).", cache.name(), code as u32)
                };
                self.say(Tone::Error, text);
            }
        }
        self.drives = platform::drives();
        self.relocate_loaded = false;
    }

    pub(super) fn caches_set(&mut self, results: Vec<(DevCache, Result<u64, i32>)>) {
        let english = self.english;
        let entries: Vec<_> = results
            .iter()
            .filter_map(|(cache, result)| {
                let freed = *result.as_ref().ok()?;
                let path = cache.current_path().map(|path| path.display().to_string()).unwrap_or_default();
                Some(history::Entry::now(history::Action::Setting, freed, cache.name(), path))
            })
            .collect();
        let _ = history::append(&entries);
        self.history_loaded = false;
        let freed: u64 = results.iter().filter_map(|(_, result)| result.as_ref().ok()).sum();
        let failed: Vec<&str> = results.iter().filter(|(_, result)| result.is_err()).map(|(cache, _)| cache.name()).collect();
        let moved = results.len() - failed.len();
        let mut text = if english {
            format!("Moved {moved} caches. Freed {} at the old locations. Reopen terminals and IDEs to apply.", format_size(freed))
        } else {
            format!("Đã chuyển {moved} cache. Đã giải phóng {} ở vị trí cũ. Hãy mở lại terminal và IDE để áp dụng.", format_size(freed))
        };
        if !failed.is_empty() {
            text.push_str(if english { " Could not change: " } else { " Không đổi được: " });
            text.push_str(&failed.join(", "));
        }
        self.say(if failed.is_empty() { Tone::Success } else { Tone::Warning }, text);
        self.drives = platform::drives();
        self.relocate_loaded = false;
    }

    pub(super) fn relocate_page(&mut self, ui: &mut egui::Ui) {
        page_header(
            ui,
            self.t("Chuyển dữ liệu sang ổ khác", "Move data to another drive"),
            self.t(
                "Giải phóng ổ C: bằng cách chuyển thư mục cá nhân và cache sang ổ khác — theo cách Windows hỗ trợ chính thức.",
                "Free up drive C: by moving personal folders and caches to another drive — the way Windows officially supports.",
            ),
        );
        if !self.relocate_loaded && self.idle() {
            self.load_relocate_info();
        }
        if self.job == Some(Job::Move) {
            let title = self.t("Đang chuyển thư mục…", "Moving folder…");
            self.progress_card(ui, title);
        }
        if self.job == Some(Job::Measure) && !self.relocate_loaded {
            notice(ui, Tone::Info, self.t("Đang đo dung lượng các thư mục…", "Measuring folder sizes…"));
            return;
        }
        let english = self.english;
        let idle = self.idle();

        ui.label(RichText::new(tr(english, "Thư mục cá nhân", "Personal folders")).size(18.0).strong().color(TEXT));
        ui.label(
            RichText::new(tr(
                english,
                "Ứng dụng sao chép toàn bộ sang vị trí mới, đổi vị trí trong Windows, rồi mới xóa bản cũ. Nếu có lỗi giữa chừng, không có gì bị thay đổi.",
                "The app copies everything to the new place, switches the folder in Windows, and only then removes the old copy. If anything fails, nothing changes.",
            ))
            .color(MUTED),
        );
        ui.add_space(6.0);
        let mut action: Option<(KnownFolder, Option<PathBuf>)> = None;
        card(ui, |ui| {
            for (row, info) in self.folder_infos.iter().enumerate() {
                if row > 0 {
                    ui.separator();
                }
                let moved = match (&info.path, &info.default) {
                    (Some(path), Some(default)) => !same_path(path, default),
                    _ => false,
                };
                ui.horizontal(|ui| {
                    name_block(ui, folder_label(info.folder, english), info.size);
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if moved && ui.add_enabled(idle, secondary_button(tr(english, "Về mặc định", "Restore default"))).clicked() {
                            action = Some((info.folder, info.default.clone()));
                        }
                        let can_move = idle && !info.onedrive && info.path.is_some();
                        let tip = if info.onedrive {
                            tr(
                                english,
                                "Thư mục đang được OneDrive sao lưu. Hãy tắt sao lưu thư mục trong OneDrive trước.",
                                "This folder is backed up by OneDrive. Turn off folder backup in OneDrive first.",
                            )
                        } else {
                            tr(english, "Chọn ổ hoặc thư mục đích", "Pick the destination drive or folder")
                        };
                        if ui
                            .add_enabled(can_move, secondary_button(tr(english, "Chuyển…", "Move…")))
                            .on_hover_text(tip)
                            .on_disabled_hover_text(tip)
                            .clicked()
                        {
                            if let Some(picked) = rfd::FileDialog::new()
                                .set_title(tr(english, "Chọn nơi đặt thư mục", "Choose where to put the folder"))
                                .pick_folder()
                            {
                                action = Some((info.folder, Some(target_for(&picked, info.folder.folder_name()))));
                            }
                        }
                        if info.onedrive {
                            badge(ui, "OneDrive", ACCENT, ACCENT_SOFT);
                        } else if moved {
                            badge(ui, tr(english, "Đã chuyển", "Moved"), SUCCESS, Color32::from_rgb(226, 246, 235));
                        }
                        path_label(ui, info.path.as_deref());
                    });
                });
            }
        });
        if let Some((folder, Some(target))) = action {
            self.dialog = Some(Dialog::Move { folder, target });
        }
        ui.add_space(14.0);

        ui.label(RichText::new(tr(english, "Cache công cụ lập trình", "Developer caches")).size(18.0).strong().color(TEXT));
        ui.label(
            RichText::new(tr(
                english,
                "Đổi vị trí lưu cache bằng biến môi trường mà chính công cụ đó hỗ trợ. Cache không cần chép sang — công cụ sẽ tự tải lại khi cần.",
                "Change where each tool keeps its cache using the environment variable the tool itself supports. Nothing needs copying — the tool downloads again as needed.",
            ))
            .color(MUTED),
        );
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            let total: u64 = self.cache_infos.iter().map(|info| info.size).sum();
            let label = if english {
                format!("Move all caches… ({})", format_size(total))
            } else {
                format!("Chuyển tất cả cache… ({})", format_size(total))
            };
            if ui.add_enabled(idle && !self.cache_infos.is_empty(), primary_button(label)).clicked() {
                if let Some(parent) = rfd::FileDialog::new().pick_folder() {
                    self.dialog = Some(Dialog::CacheAll { parent, delete_old: true });
                }
            }
            ui.label(
                RichText::new(tr(
                    english,
                    "Mỗi cache vào một thư mục con riêng, ví dụ D:\\DevCache\\npm-cache.",
                    "Each cache goes to its own subfolder, for example D:\\DevCache\\npm-cache.",
                ))
                .small()
                .color(MUTED),
            );
        });
        ui.add_space(6.0);
        let mut cache_action: Option<(DevCache, Option<PathBuf>)> = None;
        card(ui, |ui| {
            for (row, info) in self.cache_infos.iter().enumerate() {
                if row > 0 {
                    ui.separator();
                }
                ui.horizontal(|ui| {
                    name_block(ui, info.cache.name(), info.size);
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if info.custom && ui.add_enabled(idle, secondary_button(tr(english, "Về mặc định", "Restore default"))).clicked()
                        {
                            cache_action = Some((info.cache, None));
                        }
                        if ui.add_enabled(idle, secondary_button(tr(english, "Đổi vị trí…", "Change…"))).clicked() {
                            if let Some(picked) = rfd::FileDialog::new().pick_folder() {
                                cache_action = Some((info.cache, Some(picked.join(info.cache.folder_name()))));
                            }
                        }
                        if info.custom {
                            badge(ui, tr(english, "Đã đổi", "Custom"), SUCCESS, Color32::from_rgb(226, 246, 235));
                        }
                        path_label(ui, info.path.as_deref());
                    });
                });
            }
        });
        if let Some((cache, target)) = cache_action {
            self.dialog = Some(Dialog::Cache { cache, target, delete_old: true });
        }
        ui.add_space(10.0);
        ui.horizontal(|ui| {
            if ui.add_enabled(idle, secondary_button(tr(english, "Đo lại", "Refresh"))).clicked() {
                self.relocate_loaded = false;
            }
        });
        ui.add_space(14.0);
        self.onedrive_card(ui);
        ui.add_space(10.0);
        notice(
            ui,
            Tone::Info,
            tr(
                english,
                "Không chuyển cả thư mục AppData: Windows không hỗ trợ việc này và nó dễ làm hỏng ứng dụng, bản cập nhật Windows và ứng dụng Store.",
                "The whole AppData folder is not moved: Windows does not support it, and it easily breaks apps, Windows updates and Store apps.",
            ),
        );
    }

    pub(super) fn relocate_dialog(&mut self, ctx: &egui::Context) {
        let english = self.english;
        let mut close = false;
        let mut confirmed = false;
        match self.dialog.take() {
            Some(Dialog::Move { folder, target }) => {
                let info = self.folder_infos.iter().find(|info| info.folder == folder);
                let source = info.and_then(|info| info.path.clone());
                let size = info.map(|info| info.size).unwrap_or(0);
                let free = target.ancestors().find(|path| path.exists()).and_then(platform::free_space);
                let check = source.as_deref().map(|source| relocate::validate_move(source, &target));
                let response = egui::Modal::new(egui::Id::unique("confirm-move")).frame(dialog_frame()).show(ctx, |ui| {
                    ui.set_width(480.0);
                    let title = if english { format!("Move {}?", folder_label(folder, true)) } else { format!("Chuyển {}?", folder_label(folder, false)) };
                    ui.label(RichText::new(title).size(20.0).strong().color(TEXT));
                    ui.add_space(4.0);
                    egui::Grid::new("move-detail").num_columns(2).spacing([12.0, 6.0]).show(ui, |ui| {
                        ui.label(RichText::new(tr(english, "Từ", "From")).color(MUTED));
                        ui.label(source.as_ref().map(|p| p.display().to_string()).unwrap_or_default());
                        ui.end_row();
                        ui.label(RichText::new(tr(english, "Đến", "To")).color(MUTED));
                        ui.label(RichText::new(target.display().to_string()).strong());
                        ui.end_row();
                        ui.label(RichText::new(tr(english, "Dung lượng", "Size")).color(MUTED));
                        ui.label(format_size(size));
                        ui.end_row();
                        if let Some(free) = free {
                            ui.label(RichText::new(tr(english, "Còn trống ở đích", "Free at destination")).color(MUTED));
                            ui.label(format_size(free));
                            ui.end_row();
                        }
                    });
                    ui.add_space(6.0);
                    let blocked = match &check {
                        Some(Err(error)) => {
                            notice(ui, Tone::Error, error.describe(english));
                            true
                        }
                        None => true,
                        Some(Ok(())) => {
                            notice(
                                ui,
                                Tone::Info,
                                tr(
                                    english,
                                    "Hãy đóng các ứng dụng đang mở tệp trong thư mục này. Một số ứng dụng có thể cần đăng xuất rồi đăng nhập lại để thấy vị trí mới.",
                                    "Close apps that have files in this folder open. Some apps may need you to sign out and back in to see the new location.",
                                ),
                            );
                            false
                        }
                    };
                    ui.add_space(10.0);
                    ui.horizontal(|ui| {
                        if ui.add(secondary_button(tr(english, "Hủy", "Cancel"))).clicked() {
                            close = true;
                        }
                        if ui.add_enabled(!blocked, primary_button(tr(english, "Chuyển", "Move"))).clicked() {
                            confirmed = true;
                        }
                    });
                });
                if response.should_close() {
                    close = true;
                }
                if !confirmed && !close {
                    self.dialog = Some(Dialog::Move { folder, target });
                } else if confirmed {
                    if let Some(source) = source {
                        self.progress.reset();
                        let progress = self.progress.clone();
                        self.spawn(Job::Move, move || {
                            let result =
                                relocate::move_folder(&source, &target, &progress, |new| platform::set_known_folder_path(folder, new));
                            WorkerMsg::Moved(folder, result)
                        });
                    }
                }
            }
            Some(Dialog::Cache { cache, target, mut delete_old }) => {
                let old = self.cache_infos.iter().find(|info| info.cache == cache);
                let old_path = old.and_then(|info| info.path.clone());
                let old_size = old.map(|info| info.size).unwrap_or(0);
                let response = egui::Modal::new(egui::Id::unique("confirm-cache")).frame(dialog_frame()).show(ctx, |ui| {
                    ui.set_width(460.0);
                    let title = if english {
                        format!("Change the {} location?", cache.name())
                    } else {
                        format!("Đổi vị trí {}?", cache.name())
                    };
                    ui.label(RichText::new(title).size(20.0).strong().color(TEXT));
                    let new_text = match &target {
                        Some(path) => path.display().to_string(),
                        None => {
                            cache.default_path().map(|p| p.display().to_string()).unwrap_or_default()
                                + tr(english, " (mặc định)", " (default)")
                        }
                    };
                    egui::Grid::new("cache-detail").num_columns(2).spacing([12.0, 6.0]).show(ui, |ui| {
                        ui.label(RichText::new(tr(english, "Hiện tại", "Current")).color(MUTED));
                        ui.label(old_path.as_ref().map(|p| p.display().to_string()).unwrap_or_default());
                        ui.end_row();
                        ui.label(RichText::new(tr(english, "Mới", "New")).color(MUTED));
                        ui.label(RichText::new(new_text).strong());
                        ui.end_row();
                        ui.label(RichText::new(tr(english, "Biến môi trường", "Environment variable")).color(MUTED));
                        ui.label(RichText::new(cache.env_var()).monospace());
                        ui.end_row();
                    });
                    ui.add_space(4.0);
                    let label = if english {
                        format!("Delete the cache at the old location ({})", format_size(old_size))
                    } else {
                        format!("Xóa cache ở vị trí cũ ({})", format_size(old_size))
                    };
                    ui.checkbox(&mut delete_old, label);
                    notice(
                        ui,
                        Tone::Info,
                        tr(
                            english,
                            "Mở lại terminal, IDE và công cụ build để áp dụng vị trí mới.",
                            "Reopen terminals, IDEs and build tools for the new location to apply.",
                        ),
                    );
                    ui.add_space(10.0);
                    ui.horizontal(|ui| {
                        if ui.add(secondary_button(tr(english, "Hủy", "Cancel"))).clicked() {
                            close = true;
                        }
                        if ui.add(primary_button(tr(english, "Đổi vị trí", "Change location"))).clicked() {
                            confirmed = true;
                        }
                    });
                });
                if response.should_close() {
                    close = true;
                }
                if confirmed {
                    self.spawn(Job::SetCache, move || {
                        WorkerMsg::CacheSet(cache, relocate::set_cache_location(cache, target.as_deref(), delete_old))
                    });
                } else if !close {
                    self.dialog = Some(Dialog::Cache { cache, target, delete_old });
                }
            }
            Some(Dialog::CacheAll { parent, mut delete_old }) => {
                let old_size: u64 = self.cache_infos.iter().map(|info| info.size).sum();
                let response = egui::Modal::new(egui::Id::unique("confirm-cache-all")).frame(dialog_frame()).show(ctx, |ui| {
                    ui.set_width(520.0);
                    ui.label(RichText::new(tr(english, "Chuyển tất cả cache?", "Move all caches?")).size(20.0).strong().color(TEXT));
                    ui.add_space(4.0);
                    egui::Grid::new("cache-all-detail").num_columns(3).spacing([12.0, 6.0]).show(ui, |ui| {
                        for cache in DevCache::ALL {
                            ui.label(RichText::new(cache.name()).strong().color(TEXT));
                            ui.label(RichText::new(cache.env_var()).monospace().small().color(MUTED));
                            ui.label(parent.join(cache.folder_name()).display().to_string());
                            ui.end_row();
                        }
                    });
                    ui.add_space(4.0);
                    let label = if english {
                        format!("Delete the caches at the old locations ({})", format_size(old_size))
                    } else {
                        format!("Xóa cache ở vị trí cũ ({})", format_size(old_size))
                    };
                    ui.checkbox(&mut delete_old, label);
                    notice(
                        ui,
                        Tone::Info,
                        tr(
                            english,
                            "Mở lại terminal, IDE và công cụ build để áp dụng vị trí mới.",
                            "Reopen terminals, IDEs and build tools for the new location to apply.",
                        ),
                    );
                    ui.add_space(10.0);
                    ui.horizontal(|ui| {
                        if ui.add(secondary_button(tr(english, "Hủy", "Cancel"))).clicked() {
                            close = true;
                        }
                        if ui.add(primary_button(tr(english, "Chuyển tất cả", "Move all"))).clicked() {
                            confirmed = true;
                        }
                    });
                });
                if response.should_close() {
                    close = true;
                }
                if confirmed {
                    self.spawn(Job::SetCache, move || {
                        let results = DevCache::ALL
                            .into_iter()
                            .map(|cache| {
                                let target = parent.join(cache.folder_name());
                                (cache, relocate::set_cache_location(cache, Some(&target), delete_old))
                            })
                            .collect();
                        WorkerMsg::CachesSet(results)
                    });
                } else if !close {
                    self.dialog = Some(Dialog::CacheAll { parent, delete_old });
                }
            }
            other => self.dialog = other,
        }
    }
}
