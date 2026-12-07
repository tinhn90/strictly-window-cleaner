//! Docker cleanup and WSL/Docker virtual disk compaction, shown on the developer page.

use super::*;
use docker::{DockerError, DockerTask};

impl CleanerApp {
    fn start_docker_check(&mut self) {
        if self.idle() {
            self.spawn(Job::DockerCheck, || WorkerMsg::DockerUsage(docker::usage()));
        }
    }

    fn chosen_docker_tasks(&self) -> Vec<DockerTask> {
        DockerTask::ALL.into_iter().zip(self.docker_selected).filter(|(_, chosen)| *chosen).map(|(task, _)| task).collect()
    }

    fn chosen_disks(&self) -> Vec<PathBuf> {
        let Some(disks) = &self.virtual_disks else { return Vec::new() };
        disks.iter().zip(&self.vdisk_selected).filter(|(_, chosen)| **chosen).map(|((path, _), _)| path.clone()).collect()
    }

    fn refresh_virtual_disks(&mut self) {
        let disks = scan::virtual_disks();
        self.vdisk_selected = vec![true; disks.len()];
        self.virtual_disks = Some(disks);
    }

    pub(super) fn docker_cleaned(&mut self, results: Vec<docker::TaskResult>, usage: Result<Vec<docker::Usage>, DockerError>) {
        let english = self.english;
        let freed: u64 = results.iter().map(|r| r.freed).sum();
        let errors = results.iter().filter(|r| r.error.is_some()).count();
        let entries: Vec<_> = results
            .iter()
            .map(|r| history::Entry::now(history::Action::Docker, r.freed, r.task.title(true), r.error.clone().unwrap_or_default()))
            .collect();
        let _ = history::append(&entries);
        self.history_loaded = false;
        let text = if english {
            format!("Docker cleanup freed {}. Compact the Docker disk below to give the space back to Windows.", format_size(freed))
        } else {
            format!(
                "Dọn Docker đã giải phóng {}. Hãy thu nhỏ ổ ảo của Docker bên dưới để trả dung lượng lại cho Windows.",
                format_size(freed)
            )
        };
        self.say(if errors > 0 { Tone::Warning } else { Tone::Success }, text);
        self.docker_results = results;
        self.docker_usage = Some(usage);
    }

    pub(super) fn compacted(&mut self, notes: Vec<String>, result: Result<Vec<CompactResult>, admin::RunError>) {
        let english = self.english;
        match result {
            Ok(results) => {
                let freed: u64 = results.iter().map(CompactResult::freed).sum();
                let errors = results.iter().filter(|r| r.error.is_some()).count();
                let entries: Vec<_> = results
                    .iter()
                    .map(|r| {
                        let group = r.error.clone().unwrap_or_else(|| "compact vdisk".into());
                        history::Entry::now(history::Action::Compacted, r.freed(), group, r.path.display().to_string())
                    })
                    .collect();
                let _ = history::append(&entries);
                self.history_loaded = false;
                let mut text = if english {
                    format!("Compacting freed {}.", format_size(freed))
                } else {
                    format!("Thu nhỏ ổ ảo đã giải phóng {}.", format_size(freed))
                };
                if !notes.is_empty() {
                    text.push_str(if english {
                        " Some preparation steps failed: "
                    } else {
                        " Một số bước chuẩn bị không chạy được: "
                    });
                    text.push_str(&notes.join(", "));
                }
                self.say(if errors > 0 || !notes.is_empty() { Tone::Warning } else { Tone::Success }, text);
                self.vdisk_results = results;
            }
            Err(admin::RunError::Cancelled) => self.say(
                Tone::Info,
                tr(
                    english,
                    "Bạn đã từ chối quyền quản trị, nên ổ ảo không được thu nhỏ. WSL đã được tắt và sẽ tự bật lại khi bạn mở.",
                    "Administrator rights were declined, so nothing was compacted. WSL was shut down and starts again when you open it.",
                ),
            ),
            Err(admin::RunError::Failed(error)) => {
                let text = if english {
                    format!("Could not run with administrator rights ({error}).")
                } else {
                    format!("Không chạy được với quyền quản trị ({error}).")
                };
                self.say(Tone::Error, text);
            }
        }
        self.drives = platform::drives();
        self.refresh_virtual_disks();
    }

    pub(super) fn docker_card(&mut self, ui: &mut egui::Ui) {
        let english = self.english;
        let idle = self.idle();
        card(ui, |ui| {
            ui.label(RichText::new(tr(english, "Dọn Docker", "Docker cleanup")).size(18.0).strong().color(TEXT));
            ui.label(
                RichText::new(tr(
                    english,
                    "Dùng chính lệnh docker … prune của Docker, nên Docker tự giữ lại mọi thứ đang được container sử dụng. Cần mở Docker Desktop (hoặc Docker Engine) trước.",
                    "Uses Docker's own docker … prune commands, so Docker keeps everything a container still uses. Docker Desktop (or Docker Engine) must be running.",
                ))
                .color(MUTED),
            );
            ui.add_space(4.0);
            match &self.docker_usage {
                None => {}
                Some(Err(DockerError::NotInstalled)) => {
                    notice(
                        ui,
                        Tone::Info,
                        tr(english, "Không tìm thấy lệnh docker trên máy này.", "The docker command was not found on this PC."),
                    );
                }
                Some(Err(DockerError::Failed(error))) => {
                    let text = if english {
                        format!("Docker did not answer. Start Docker Desktop and check again. ({error})")
                    } else {
                        format!("Docker không phản hồi. Hãy mở Docker Desktop rồi kiểm tra lại. ({error})")
                    };
                    notice(ui, Tone::Warning, text);
                }
                Some(Ok(rows)) => {
                    egui::Grid::new("docker-usage").num_columns(4).spacing([24.0, 4.0]).show(ui, |ui| {
                        for header in [
                            tr(english, "Loại", "Type"),
                            tr(english, "Số lượng", "Count"),
                            tr(english, "Dung lượng", "Size"),
                            tr(english, "Có thể giải phóng", "Reclaimable"),
                        ] {
                            ui.label(RichText::new(header).small().strong().color(MUTED));
                        }
                        ui.end_row();
                        for row in rows {
                            ui.label(RichText::new(&row.kind).color(TEXT));
                            ui.label(RichText::new(&row.count).color(MUTED));
                            ui.label(RichText::new(&row.size).color(TEXT));
                            ui.label(RichText::new(&row.reclaimable).strong().color(SUCCESS));
                            ui.end_row();
                        }
                    });
                    ui.add_space(6.0);
                    for (index, task) in DockerTask::ALL.into_iter().enumerate() {
                        let color = if task.risky() { DANGER } else { TEXT };
                        ui.checkbox(&mut self.docker_selected[index], RichText::new(task.title(english)).strong().color(color));
                        ui.indent(("docker-task", index), |ui| {
                            ui.label(RichText::new(task.description(english)).small().color(if task.risky() { DANGER } else { MUTED }));
                            if let Some(result) = self.docker_results.iter().find(|r| r.task == task) {
                                let text = match (&result.error, english) {
                                    (Some(error), _) => error.clone(),
                                    (None, true) => format!("Last run: freed {}", format_size(result.freed)),
                                    (None, false) => format!("Lần chạy trước: giải phóng {}", format_size(result.freed)),
                                };
                                let color = if result.error.is_some() { DANGER } else { SUCCESS };
                                ui.label(RichText::new(text).small().color(color));
                            }
                        });
                    }
                }
            }
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                let label = if self.docker_usage.is_some() {
                    tr(english, "Kiểm tra lại", "Check again")
                } else {
                    tr(english, "Kiểm tra Docker", "Check Docker")
                };
                if ui.add_enabled(idle, secondary_button(label)).clicked() {
                    self.start_docker_check();
                }
                if matches!(self.docker_usage, Some(Ok(_))) {
                    let chosen = self.chosen_docker_tasks().len();
                    let label = if english { format!("Clean {chosen} items…") } else { format!("Dọn {chosen} mục…") };
                    if ui.add_enabled(idle && chosen > 0, primary_button(label)).clicked() {
                        self.dialog = Some(Dialog::Docker);
                    }
                }
            });
        });
    }

    pub(super) fn vdisk_card(&mut self, ui: &mut egui::Ui) {
        let english = self.english;
        let idle = self.idle();
        card(ui, |ui| {
            ui.label(RichText::new(tr(english, "Ổ đĩa ảo WSL và Docker", "WSL and Docker virtual disks")).size(18.0).strong().color(TEXT));
            ui.label(
                RichText::new(tr(
                    english,
                    "Tệp .vhdx của WSL và Docker Desktop chỉ phình to, không tự co lại khi bạn xóa dữ liệu bên trong. Thu nhỏ trả phần trống lại cho Windows; không xóa gì bên trong ổ.",
                    "WSL and Docker Desktop .vhdx files only grow; deleting data inside does not shrink them. Compacting gives the free space back to Windows without deleting anything inside.",
                ))
                .color(MUTED),
            );
            ui.add_space(4.0);
            if ui.add_enabled(idle, secondary_button(tr(english, "Tìm ổ đĩa ảo", "Find virtual disks"))).clicked() {
                self.refresh_virtual_disks();
            }
            let Some(disks) = self.virtual_disks.clone() else { return };
            if disks.is_empty() {
                ui.label(RichText::new(tr(english, "Không tìm thấy ổ đĩa ảo nào.", "No virtual disks found.")).color(MUTED));
                return;
            }
            self.vdisk_selected.resize(disks.len(), true);
            let mut reveal = None;
            for (index, (path, size)) in disks.iter().enumerate() {
                ui.horizontal(|ui| {
                    ui.checkbox(&mut self.vdisk_selected[index], "");
                    ui.add_sized([80.0, 20.0], egui::Label::new(RichText::new(format_size(*size)).strong().color(TEXT)));
                    ui.add(egui::Label::new(RichText::new(path.display().to_string()).color(MUTED)).truncate());
                    if platform::CAN_REVEAL
                        && ui.add(egui::Button::new(RichText::new(tr(english, "Mở", "Open")).small().color(ACCENT)).frame(false)).clicked()
                    {
                        reveal = Some(path.clone());
                    }
                });
                if let Some(result) = self.vdisk_results.iter().find(|r| &r.path == path) {
                    let text = match (&result.error, english) {
                        (Some(error), true) => format!("Not compacted: {error}"),
                        (Some(error), false) => format!("Chưa thu nhỏ được: {error}"),
                        (None, true) => format!(
                            "{} → {} (freed {})",
                            format_size(result.before),
                            format_size(result.after),
                            format_size(result.freed())
                        ),
                        (None, false) => format!(
                            "{} → {} (giải phóng {})",
                            format_size(result.before),
                            format_size(result.after),
                            format_size(result.freed())
                        ),
                    };
                    ui.indent(("vdisk-result", index), |ui| {
                        ui.label(RichText::new(text).small().color(if result.error.is_some() { DANGER } else { SUCCESS }));
                    });
                }
            }
            if let Some(path) = reveal {
                platform::reveal_in_explorer(&path);
            }
            ui.add_space(4.0);
            ui.checkbox(
                &mut self.vdisk_fstrim,
                tr(
                    english,
                    "Chạy fstrim trong từng bản Linux WSL trước (nên bật, giúp thu nhỏ được nhiều hơn)",
                    "Run fstrim in each WSL Linux distribution first (recommended, frees more)",
                ),
            );
            notice(
                ui,
                Tone::Warning,
                tr(
                    english,
                    "Trước khi thu nhỏ: lưu công việc trong WSL và thoát Docker Desktop. Ứng dụng sẽ chạy wsl --shutdown, nên mọi cửa sổ WSL đang mở sẽ bị tắt.",
                    "Before compacting: save your work in WSL and quit Docker Desktop. The app runs wsl --shutdown, which closes every open WSL window.",
                ),
            );
            ui.add_space(4.0);
            let chosen = self.chosen_disks().len();
            let label = if english {
                format!("Compact {chosen} disks (needs admin)…")
            } else {
                format!("Thu nhỏ {chosen} ổ (cần quyền quản trị)…")
            };
            if ui.add_enabled(idle && chosen > 0 && cfg!(windows), primary_button(label)).clicked() {
                self.dialog = Some(Dialog::Compact);
            }
        });
    }

    pub(super) fn containers_dialog(&mut self, ctx: &egui::Context) {
        let english = self.english;
        let docker = matches!(self.dialog, Some(Dialog::Docker));
        let tasks = self.chosen_docker_tasks();
        let disks = self.chosen_disks();
        let mut close = false;
        let mut confirmed = false;
        let response = egui::Modal::new(egui::Id::unique("confirm-containers")).frame(dialog_frame()).show(ctx, |ui| {
            ui.set_width(480.0);
            let title = if docker { tr(english, "Dọn Docker?", "Clean Docker?") } else { tr(english, "Thu nhỏ ổ đĩa ảo?", "Compact virtual disks?") };
            ui.label(RichText::new(title).size(20.0).strong().color(TEXT));
            ui.add_space(4.0);
            if docker {
                for task in &tasks {
                    bullet(ui, task.title(english));
                }
                ui.add_space(6.0);
                if tasks.contains(&DockerTask::Volumes) {
                    notice(
                        ui,
                        Tone::Error,
                        tr(
                            english,
                            "Bạn đã chọn xóa volume. Cơ sở dữ liệu và dữ liệu ứng dụng trong các volume không có container dùng sẽ mất vĩnh viễn.",
                            "You chose to remove volumes. Databases and app data in volumes no container uses are lost for good.",
                        ),
                    );
                } else {
                    notice(ui, Tone::Info, tr(english, "Docker sẽ tải lại image khi cần. Volume không bị đụng tới.", "Docker downloads images again when needed. Volumes are not touched."));
                }
            } else {
                for disk in &disks {
                    bullet(ui, disk.display().to_string());
                }
                ui.add_space(6.0);
                notice(
                    ui,
                    Tone::Info,
                    tr(
                        english,
                        "Các bước: tắt WSL (wsl --shutdown), Windows hỏi quyền quản trị (UAC), rồi diskpart gắn từng ổ ở chế độ chỉ đọc và thu nhỏ. Có thể mất vài phút với ổ lớn.",
                        "Steps: WSL is shut down (wsl --shutdown), Windows asks for administrator rights (UAC), then diskpart attaches each disk read-only and compacts it. Large disks can take a few minutes.",
                    ),
                );
            }
            ui.add_space(10.0);
            ui.horizontal(|ui| {
                if ui.add(secondary_button(tr(english, "Hủy", "Cancel"))).clicked() {
                    close = true;
                }
                let action = if docker { tr(english, "Dọn", "Clean") } else { tr(english, "Thu nhỏ", "Compact") };
                let button = if docker && tasks.contains(&DockerTask::Volumes) { danger_button(action) } else { primary_button(action) };
                if ui.add(button).clicked() {
                    confirmed = true;
                }
            });
        });
        if response.should_close() || close {
            self.dialog = None;
        }
        if confirmed {
            self.dialog = None;
            if docker {
                self.spawn(Job::DockerClean, move || {
                    let results = docker::clean(&tasks);
                    WorkerMsg::DockerCleaned(results, docker::usage())
                });
            } else {
                let fstrim = self.vdisk_fstrim;
                self.spawn(Job::Compact, move || {
                    let notes = vdisk::prepare(fstrim);
                    WorkerMsg::Compacted(notes, vdisk::compact_elevated(&disks))
                });
            }
        }
    }
}
