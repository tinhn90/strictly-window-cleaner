//! Windows-specific notes and warnings shared by the cleanup wizard and its report.

use super::*;
use admin::WinTask;

/// Warnings for the chosen administrator tasks, shown before they run.
pub(super) fn windows_task_warnings(ui: &mut egui::Ui, english: bool, tasks: &[WinTask]) {
    if tasks.contains(&WinTask::RestorePoints) {
        notice(
            ui,
            Tone::Warning,
            tr(
                english,
                "Nếu điểm khôi phục đang chiếm hơn 5% ổ đĩa, Windows sẽ xóa các điểm cũ nhất.",
                "If restore points use more than 5% of the drive, Windows deletes the oldest ones.",
            ),
        );
        ui.add_space(4.0);
    }
    if tasks.contains(&WinTask::ReservedStorage) {
        notice(
            ui,
            Tone::Warning,
            tr(
                english,
                "Khi tắt Bộ nhớ dự trữ, hãy luôn chừa vài GB trống, nếu không bản cập nhật Windows có thể cài thất bại.",
                "With Reserved Storage off, keep a few GB free at all times, or Windows updates may fail to install.",
            ),
        );
        ui.add_space(4.0);
    }
    if tasks.contains(&WinTask::Hibernation) {
        notice(
                ui,
                Tone::Warning,
                tr(
                    english,
                    "Ngủ đông và Khởi động nhanh sẽ bị tắt. Laptop sẽ không tự ngủ đông khi gần hết pin. Bật lại bằng powercfg /h on.",
                    "Hibernate and Fast Startup will be turned off. Laptops no longer hibernate when the battery runs low. Turn it back on with powercfg /h on.",
                ),
            );
        ui.add_space(4.0);
    }
    notice(
        ui,
        Tone::Info,
        tr(
            english,
            "Windows sẽ hiện hộp thoại UAC. Bấm \"Có\" để tiếp tục. Trong lúc dọn, Windows Update tạm dừng và tự bật lại sau đó.",
            "Windows will show a UAC prompt. Choose \"Yes\" to continue. Windows Update pauses while cleaning and restarts afterwards.",
        ),
    );
}

/// Explains how to remove a previous Windows installation (the app never deletes it itself).
pub(super) fn windows_old_card(ui: &mut egui::Ui, english: bool, path: &Path) {
    card(ui, |ui| {
        ui.label(
            RichText::new(tr(english, "Bản cài Windows cũ (Windows.old)", "Previous Windows installation (Windows.old)"))
                .strong()
                .color(TEXT),
        );
        ui.label(
            RichText::new(if english {
                format!("{} exists. Remove it from Windows Settings › System › Storage › Temporary files › \"Previous Windows installation(s)\". After that you can no longer go back to the previous version.", path.display())
            } else {
                format!("Có thư mục {}. Hãy xóa trong Cài đặt Windows › Hệ thống › Lưu trữ › Tệp tạm thời › \"Bản cài đặt Windows trước đây\". Sau khi xóa sẽ không quay lại phiên bản cũ được.", path.display())
            })
            .color(MUTED),
        );
        if ui.add(secondary_button(tr(english, "Mở Cài đặt Lưu trữ", "Open Storage settings"))).clicked() {
            platform::open_in_explorer("ms-settings:storagesense");
        }
    });
}

impl CleanerApp {
    /// The page file: its size and a shortcut to the virtual memory settings.
    pub(super) fn pagefile_card(&mut self, ui: &mut egui::Ui) {
        let english = self.english;
        card(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label(RichText::new(tr(english, "Tệp hoán trang (pagefile.sys)", "Page file (pagefile.sys)")).strong().color(TEXT));
                if let Some(size) = admin::pagefile_size() {
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.label(RichText::new(format_size(size)).color(MUTED));
                    });
                }
            });
            ui.label(
                RichText::new(tr(
                    english,
                    "Ứng dụng không tự thay đổi tệp này. Nếu nó quá lớn, bạn có thể đặt kích thước cố định (ví dụ 4–8 GB) hoặc chuyển sang ổ khác: Hiệu năng › Nâng cao › Bộ nhớ ảo › Thay đổi. Đừng tắt hẳn: nhiều ứng dụng và báo cáo lỗi của Windows cần nó.",
                    "The app never changes this file itself. If it is very large, you can set a fixed size (for example 4–8 GB) or move it to another drive: Performance Options › Advanced › Virtual memory › Change. Do not turn it off completely: many apps and Windows crash reports need it.",
                ))
                .color(MUTED),
            );
            if ui
                .add_enabled(cfg!(windows), secondary_button(tr(english, "Mở cài đặt Bộ nhớ ảo", "Open virtual memory settings")))
                .clicked()
            {
                let program = admin::system32("SystemPropertiesPerformance.exe");
                if platform::shell_execute(&program.display().to_string(), "").is_err() {
                    self.say(Tone::Error, tr(english, "Không mở được cài đặt Hiệu năng.", "Could not open Performance Options."));
                }
            }
        });
    }
}
