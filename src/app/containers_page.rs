//! "WSL & Docker" page: Docker cleanup and WSL/Docker virtual disk compaction.

use super::*;

impl CleanerApp {
    pub(super) fn containers_page(&mut self, ui: &mut egui::Ui) {
        let english = self.english;
        page_header(
            ui,
            tr(english, "WSL & Docker", "WSL & Docker"),
            tr(
                english,
                "Dọn Docker và thu nhỏ ổ đĩa ảo của WSL/Docker để trả dung lượng trống lại cho Windows.",
                "Clean Docker and compact WSL/Docker virtual disks to give free space back to Windows.",
            ),
        );
        self.docker_card(ui);
        ui.add_space(12.0);
        self.vdisk_card(ui);
    }
}
