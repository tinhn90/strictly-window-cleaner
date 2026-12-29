//! "Compress folders" page: Windows' own LZX compression for programs and games.

use super::*;
use compress::{Blocked, Mode};

impl CleanerApp {
    fn choose_compress_folder(&mut self, folder: PathBuf) {
        self.compress_folder = Some(folder);
        self.compress_stats = None;
        self.compress_result = None;
        self.measure_compress_folder();
    }

    fn measure_compress_folder(&mut self) {
        let Some(folder) = self.compress_folder.clone() else { return };
        if !self.idle() {
            return;
        }
        self.progress.reset();
        let progress = self.progress.clone();
        self.spawn(Job::Measure, move || {
            let stats = compress::measure(&folder, &progress);
            WorkerMsg::FolderMeasured(folder, stats)
        });
    }

    /// Folders where LZX compression usually pays off, if they exist on this PC.
    fn compress_suggestions() -> Vec<PathBuf> {
        let env = |name: &str| std::env::var_os(name).filter(|value| !value.is_empty()).map(PathBuf::from);
        let mut list = Vec::new();
        if let Some(x86) = env("ProgramFiles(x86)") {
            list.push(x86.join(r"Steam\steamapps\common"));
        }
        if let Some(programs) = env("ProgramFiles") {
            list.push(programs.join("Epic Games"));
        }
        if let Some(local) = env("LOCALAPPDATA") {
            list.push(local.join("Programs"));
        }
        list.retain(|path| path.is_dir());
        list
    }

    pub(super) fn folder_compressed(&mut self, folder: PathBuf, mode: Mode, result: Result<CompressResult, admin::RunError>) {
        let english = self.english;
        match result {
            Ok(result) => {
                let saved = result.before.on_disk.saturating_sub(result.after.on_disk);
                let grew = result.after.on_disk.saturating_sub(result.before.on_disk);
                let group = match mode {
                    Mode::Compress => "LZX compression",
                    Mode::Decompress => "Decompressed",
                };
                let entry = history::Entry::now(history::Action::Compressed, saved, group, folder.display().to_string());
                let _ = history::append(&[entry]);
                self.history_loaded = false;
                let text = match (mode, english) {
                    (Mode::Compress, true) => format!("Compression freed {}.", format_size(saved)),
                    (Mode::Compress, false) => format!("Nén xong, giải phóng {}.", format_size(saved)),
                    (Mode::Decompress, true) => format!("Decompressed. The folder now uses {} more.", format_size(grew)),
                    (Mode::Decompress, false) => format!("Đã giải nén. Thư mục dùng thêm {}.", format_size(grew)),
                };
                self.say(if result.error.is_some() { Tone::Warning } else { Tone::Success }, text);
                if self.compress_folder.as_ref() == Some(&folder) {
                    self.compress_stats = Some(result.after);
                    self.compress_result = Some((mode, result));
                }
            }
            Err(admin::RunError::Cancelled) => self.say(
                Tone::Info,
                tr(
                    english,
                    "Bạn đã từ chối quyền quản trị, nên không có gì bị thay đổi.",
                    "Administrator rights were declined, so nothing was changed.",
                ),
            ),
            Err(admin::RunError::Failed(error)) => {
                let text = if english {
                    format!("Could not compress the folder ({error}).")
                } else {
                    format!("Không nén được thư mục ({error}).")
                };
                self.say(Tone::Error, text);
            }
        }
        self.drives = platform::drives();
    }

    pub(super) fn compress_page(&mut self, ui: &mut egui::Ui) {
        let english = self.english;
        page_header(
            ui,
            tr(english, "Nén thư mục", "Compress folders"),
            tr(
                english,
                "Nén trong suốt bằng LZX của Windows (compact /exe:lzx): tệp vẫn nằm nguyên chỗ và mở như bình thường. Thường giảm 30–60% với chương trình và game.",
                "Transparent compression with Windows' own LZX (compact /exe:lzx): files stay where they are and open as usual. Programs and games often shrink by 30–60%.",
            ),
        );
        if self.job == Some(Job::CompressFolder) {
            card(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.label(RichText::new(tr(english, "Đang chạy compact.exe…", "Running compact.exe…")).size(17.0).strong().color(TEXT));
                });
                ui.label(
                    RichText::new(tr(
                        english,
                        "Thư mục lớn có thể mất nhiều phút. Đừng mở chương trình trong thư mục này.",
                        "Large folders can take several minutes. Do not start programs from this folder meanwhile.",
                    ))
                    .color(MUTED),
                );
            });
            ui.add_space(12.0);
        }
        let idle = self.idle();
        card(ui, |ui| {
            ui.label(RichText::new(tr(english, "Chọn thư mục", "Choose a folder")).size(18.0).strong().color(TEXT));
            ui.horizontal_wrapped(|ui| {
                if ui.add_enabled(idle, primary_button(tr(english, "Chọn thư mục…", "Choose folder…"))).clicked() {
                    if let Some(folder) = rfd::FileDialog::new().pick_folder() {
                        self.choose_compress_folder(folder);
                    }
                }
                for folder in Self::compress_suggestions() {
                    let name = folder.display().to_string();
                    if ui.add_enabled(idle, secondary_button(name)).clicked() {
                        self.choose_compress_folder(folder);
                    }
                }
            });
            ui.add_space(4.0);
            bullet(
                ui,
                tr(
                    english,
                    "Nên nén: game, chương trình trong Program Files, công cụ lập trình (SDK, IDE), thư viện ít thay đổi.",
                    "Good candidates: games, programs in Program Files, developer tools (SDKs, IDEs), libraries that rarely change.",
                ),
            );
            bullet(
                ui,
                tr(
                    english,
                    "Không hiệu quả: ảnh, video, nhạc, tệp .zip — vốn đã được nén.",
                    "Little gain: photos, video, music and .zip files — they are already compressed.",
                ),
            );
            bullet(ui, tr(english, "Không cho nén: Windows, ProgramData, cả ổ đĩa, thư mục người dùng, Temp, cache, .git, OneDrive — những nơi thay đổi liên tục.", "Not allowed: Windows, ProgramData, whole drives, the user profile, Temp, caches, .git and OneDrive — places that change all the time."));
        });
        ui.add_space(12.0);

        let Some(folder) = self.compress_folder.clone() else { return };
        if self.compress_stats.is_none() && self.idle() {
            self.measure_compress_folder();
        }
        let blocked = compress::blocked(&folder);
        let needs_admin = compress::needs_admin(&folder);
        card(ui, |ui| {
            ui.label(RichText::new(folder.display().to_string()).size(17.0).strong().color(TEXT));
            match self.compress_stats {
                None => {
                    ui.horizontal(|ui| {
                        ui.spinner();
                        let files = self.progress.files.load(Ordering::Relaxed);
                        ui.label(
                            RichText::new(if english {
                                format!("Measuring… {files} files")
                            } else {
                                format!("Đang đo… {files} tệp")
                            })
                            .color(MUTED),
                        );
                    });
                }
                Some(stats) => {
                    let ratio = if stats.logical > 0 { 100.0 * stats.on_disk as f64 / stats.logical as f64 } else { 100.0 };
                    egui::Grid::new("compress-stats").num_columns(2).spacing([24.0, 6.0]).show(ui, |ui| {
                        ui.label(RichText::new(tr(english, "Số tệp", "Files")).color(MUTED));
                        ui.label(RichText::new(stats.files.to_string()).color(TEXT));
                        ui.end_row();
                        ui.label(RichText::new(tr(english, "Kích thước", "Size")).color(MUTED));
                        ui.label(RichText::new(format_size(stats.logical)).strong().color(TEXT));
                        ui.end_row();
                        ui.label(RichText::new(tr(english, "Dung lượng trên đĩa", "Size on disk")).color(MUTED));
                        ui.label(RichText::new(format!("{} ({ratio:.0}%)", format_size(stats.on_disk))).strong().color(TEXT));
                        ui.end_row();
                    });
                    if stats.on_disk + stats.logical / 20 < stats.logical {
                        notice(
                            ui,
                            Tone::Info,
                            tr(
                                english,
                                "Thư mục này đã được nén một phần hoặc toàn bộ.",
                                "This folder is already partly or fully compressed.",
                            ),
                        );
                    }
                }
            }
            ui.add_space(6.0);
            match blocked {
                Some(reason) => {
                    let text = match reason {
                        Blocked::System => tr(english, "Thư mục hệ thống Windows: không cho phép nén ở đây. Dùng \"Nén Windows (Compact OS)\" trên trang Dọn Windows.", "A Windows system folder: compression is not allowed here. Use \"Compress Windows (Compact OS)\" on the Windows cleanup page."),
                        Blocked::TooBroad => tr(english, "Quá rộng (cả ổ đĩa, hồ sơ người dùng hoặc AppData). Hãy chọn một thư mục chương trình hoặc game cụ thể.", "Too broad (a whole drive, the user profile or AppData). Choose a specific program or game folder."),
                        Blocked::Busy => tr(english, "Thư mục thay đổi liên tục (Temp, cache, .git, OneDrive): nén không có lợi.", "This folder changes all the time (Temp, cache, .git, OneDrive): compression would not help."),
                    };
                    notice(ui, Tone::Error, text);
                }
                None => {
                    if needs_admin {
                        notice(
                            ui,
                            Tone::Info,
                            tr(
                                english,
                                "Thư mục trong Program Files: Windows sẽ hỏi quyền quản trị (UAC).",
                                "Inside Program Files: Windows will ask for administrator rights (UAC).",
                            ),
                        );
                        ui.add_space(4.0);
                    }
                    ui.horizontal(|ui| {
                        let ready = idle && self.compress_stats.is_some() && cfg!(windows);
                        if ui.add_enabled(ready, primary_button(tr(english, "Nén (LZX)…", "Compress (LZX)…"))).clicked() {
                            self.dialog = Some(Dialog::CompressFolder(Mode::Compress));
                        }
                        if ui.add_enabled(ready, secondary_button(tr(english, "Giải nén…", "Decompress…"))).clicked() {
                            self.dialog = Some(Dialog::CompressFolder(Mode::Decompress));
                        }
                        if ui.add_enabled(idle, secondary_button(tr(english, "Đo lại", "Measure again"))).clicked() {
                            self.compress_stats = None;
                            self.measure_compress_folder();
                        }
                    });
                }
            }
            if let Some((mode, result)) = &self.compress_result {
                let before = result.before.on_disk;
                let after = result.after.on_disk;
                let text = match (mode, english) {
                    (Mode::Compress, true) => format!("Last run: {} on disk before, {} after.", format_size(before), format_size(after)),
                    (Mode::Compress, false) => {
                        format!("Lần chạy trước: {} trên đĩa trước khi nén, {} sau khi nén.", format_size(before), format_size(after))
                    }
                    (Mode::Decompress, true) => {
                        format!("Decompressed: {} on disk before, {} after.", format_size(before), format_size(after))
                    }
                    (Mode::Decompress, false) => {
                        format!("Đã giải nén: {} trên đĩa trước, {} sau khi giải nén.", format_size(before), format_size(after))
                    }
                };
                let text = match &result.error {
                    Some(error) => format!("{text} {error}"),
                    None => text,
                };
                notice(ui, if result.error.is_some() { Tone::Warning } else { Tone::Success }, text);
            }
        });
    }

    pub(super) fn compress_dialog(&mut self, ctx: &egui::Context) {
        let english = self.english;
        let Some(Dialog::CompressFolder(mode)) = self.dialog else { return };
        let Some(folder) = self.compress_folder.clone() else {
            self.dialog = None;
            return;
        };
        let needs_admin = compress::needs_admin(&folder);
        let mut close = false;
        let mut confirmed = false;
        let response = egui::Modal::new(egui::Id::unique("confirm-compress")).frame(dialog_frame()).show(ctx, |ui| {
            ui.set_width(460.0);
            let title = match mode {
                Mode::Compress => tr(english, "Nén thư mục bằng LZX?", "Compress this folder with LZX?"),
                Mode::Decompress => tr(english, "Giải nén thư mục?", "Decompress this folder?"),
            };
            ui.label(RichText::new(title).size(20.0).strong().color(TEXT));
            ui.label(RichText::new(folder.display().to_string()).color(MUTED));
            ui.add_space(6.0);
            match mode {
                Mode::Compress => {
                    bullet(
                        ui,
                        tr(
                            english,
                            "Không tệp nào bị xóa hay di chuyển. Mở tệp vẫn như bình thường.",
                            "No file is deleted or moved. Files open as usual.",
                        ),
                    );
                    bullet(
                        ui,
                        tr(
                            english,
                            "Tệp đang mở sẽ được bỏ qua. Hãy đóng chương trình hoặc game này trước.",
                            "Files in use are skipped. Close this program or game first.",
                        ),
                    );
                    bullet(
                        ui,
                        tr(
                            english,
                            "Khi chương trình tự cập nhật, tệp mới sẽ không được nén — có thể nén lại sau.",
                            "When the program updates itself, new files are not compressed — you can run this again later.",
                        ),
                    );
                    bullet(
                        ui,
                        tr(
                            english,
                            "Một số game có phần mềm chống gian lận có thể không thích tệp bị nén. Nếu game lỗi, hãy Giải nén.",
                            "Some games with anti-cheat software may not like compressed files. If a game misbehaves, Decompress it.",
                        ),
                    );
                }
                Mode::Decompress => {
                    bullet(
                        ui,
                        tr(
                            english,
                            "Tệp sẽ chiếm lại toàn bộ dung lượng gốc. Hãy chắc chắn ổ đĩa còn đủ chỗ.",
                            "Files take their full size again. Make sure the drive has enough free space.",
                        ),
                    );
                }
            }
            if needs_admin {
                ui.add_space(4.0);
                notice(
                    ui,
                    Tone::Info,
                    tr(
                        english,
                        "Windows sẽ hiện hộp thoại UAC. Bấm \"Có\" để tiếp tục.",
                        "Windows will show a UAC prompt. Choose \"Yes\" to continue.",
                    ),
                );
            }
            ui.add_space(10.0);
            ui.horizontal(|ui| {
                if ui.add(secondary_button(tr(english, "Hủy", "Cancel"))).clicked() {
                    close = true;
                }
                let label = match mode {
                    Mode::Compress => tr(english, "Nén", "Compress"),
                    Mode::Decompress => tr(english, "Giải nén", "Decompress"),
                };
                if ui.add(primary_button(label)).clicked() {
                    confirmed = true;
                }
            });
        });
        if response.should_close() || close {
            self.dialog = None;
        }
        if confirmed {
            self.dialog = None;
            self.compress_result = None;
            self.spawn(Job::CompressFolder, move || {
                let result = if needs_admin { compress::run_elevated(&folder, mode) } else { Ok(compress::run(&folder, mode)) };
                WorkerMsg::FolderCompressed(folder, mode, result)
            });
        }
    }
}
