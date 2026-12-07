//! "For developers" page: build folders in old projects, global caches, Docker and WSL/Docker disks.

use super::*;

const PROJECT_AGE_CHOICES: [u64; 5] = [0, 30, 90, 180, 365];

impl CleanerApp {
    pub(super) fn dev_page(&mut self, ui: &mut egui::Ui) {
        let english = self.english;
        page_header(
            ui,
            tr(english, "Dọn cho lập trình viên", "Cleanup for developers"),
            tr(
                english,
                "Tìm thư mục build, thư viện đã tải và cache có thể tạo lại. Mọi thứ được liệt kê để bạn tự chọn trước khi xóa.",
                "Finds build output, downloaded dependencies and caches that can be recreated. Everything is listed for you to choose before deleting.",
            ),
        );
        if self.job == Some(Job::Scan) {
            self.scan_progress(ui);
        }
        let idle = self.idle();

        card(ui, |ui| {
            ui.label(
                RichText::new(tr(english, "Thư mục build trong dự án cũ", "Build folders in old projects")).size(18.0).strong().color(TEXT),
            );
            ui.label(
                RichText::new(tr(
                    english,
                    "Chỉ nhận diện khi có tệp dự án đi kèm, ví dụ target chỉ được tính khi bên cạnh có Cargo.toml. Mã nguồn không bao giờ bị liệt kê.",
                    "Only recognized next to a project file, for example target only counts when Cargo.toml sits beside it. Source code is never listed.",
                ))
                .color(MUTED),
            );
            ui.add_space(4.0);
            for line in [
                "node_modules, .next — Node.js (package.json)",
                "target — Rust (Cargo.toml)",
                "bin, obj — .NET (*.csproj, *.fsproj, *.vbproj)",
                "build, .gradle — Gradle (build.gradle)",
                ".venv, venv — Python (pyvenv.cfg), __pycache__",
            ] {
                bullet(ui, line);
            }
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                ui.label(tr(english, "Dự án không sửa trong", "Projects unchanged for"));
                let label = |days: u64| match (days, english) {
                    (0, true) => "any age".to_string(),
                    (0, false) => "mọi thời gian".to_string(),
                    (days, true) => format!("{days}+ days"),
                    (days, false) => format!("từ {days} ngày"),
                };
                egui::ComboBox::from_id_salt("project-age").selected_text(label(self.dev_age_days)).show_ui(ui, |ui| {
                    for days in PROJECT_AGE_CHOICES {
                        ui.selectable_value(&mut self.dev_age_days, days, label(days));
                    }
                });
            });
            if let Some(folder) = &self.dev_folder {
                ui.label(RichText::new(format!("{} {}", tr(english, "Thư mục:", "Folder:"), folder.display())).small().color(MUTED));
            }
            ui.horizontal(|ui| {
                if ui
                    .add_enabled(idle, primary_button(tr(english, "Chọn thư mục dự án và quét…", "Choose projects folder & scan…")))
                    .clicked()
                {
                    if let Some(folder) = rfd::FileDialog::new().pick_folder() {
                        self.dev_folder = Some(folder.clone());
                        self.start_scan(ScanRequest::DevProjects { folder, min_age_days: self.dev_age_days });
                    }
                }
                if let Some(folder) = self.dev_folder.clone() {
                    if ui.add_enabled(idle, secondary_button(tr(english, "Quét lại", "Rescan"))).clicked() {
                        self.start_scan(ScanRequest::DevProjects { folder, min_age_days: self.dev_age_days });
                    }
                }
            });
        });
        ui.add_space(12.0);

        card(ui, |ui| {
            ui.label(RichText::new(tr(english, "Cache toàn cục của công cụ", "Global tool caches")).size(18.0).strong().color(TEXT));
            ui.label(
                RichText::new(tr(
                    english,
                    "Mỗi cache là một dòng để bạn chọn: npm, Yarn, pip, NuGet, Gradle, Maven, Cargo (chỉ phần tải về, giữ nguyên công cụ đã cài), Go build. Công cụ sẽ tải lại khi cần.",
                    "One row per cache for you to choose: npm, Yarn, pip, NuGet, Gradle, Maven, Cargo (downloads only, installed tools are kept), Go build. Tools download again when needed.",
                ))
                .color(MUTED),
            );
            ui.add_space(4.0);
            notice(
                ui,
                Tone::Warning,
                tr(
                    english,
                    "Cũng liệt kê model AI đã tải: Ollama (~/.ollama/models), Hugging Face (~/.cache/huggingface/hub) và LM Studio. Mỗi model thường nặng vài GB đến vài chục GB; sau khi xóa phải tải lại khi dùng (nhóm \"Nên xem lại\").",
                    "Also lists downloaded AI models: Ollama (~/.ollama/models), Hugging Face (~/.cache/huggingface/hub) and LM Studio. Each model is often several to tens of GB; once deleted it must be downloaded again (shown as \"Review\").",
                ),
            );
            ui.add_space(4.0);
            if ui.add_enabled(idle, primary_button(tr(english, "Quét cache", "Scan caches"))).clicked() {
                self.start_scan(ScanRequest::DevCaches);
            }
        });
        ui.add_space(12.0);

        self.docker_card(ui);
        ui.add_space(12.0);
        self.vdisk_card(ui);
    }
}
