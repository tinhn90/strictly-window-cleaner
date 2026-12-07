//! "Windows cleanup" page: system caches that need administrator rights.

use super::*;
use admin::WinTask;

impl CleanerApp {
    fn load_estimates(&mut self) {
        if self.idle() {
            self.spawn(Job::Measure, || {
                let estimates = WinTask::ALL.into_iter().map(admin::estimate).collect();
                WorkerMsg::Estimates(estimates, admin::windows_old())
            });
        }
    }

    fn chosen_tasks(&self) -> Vec<WinTask> {
        WinTask::ALL.into_iter().zip(self.win_selected).filter(|(_, chosen)| *chosen).map(|(task, _)| task).collect()
    }

    pub(super) fn admin_done(&mut self, result: Result<Vec<TaskResult>, admin::RunError>) {
        let english = self.english;
        match result {
            Ok(results) => {
                let freed: u64 = results.iter().map(|r| r.freed).sum();
                let errors = results.iter().filter(|r| r.error.is_some()).count();
                let entries: Vec<_> = results
                    .iter()
                    .map(|r| {
                        history::Entry::now(
                            history::Action::WindowsCleanup,
                            r.freed,
                            r.task.title(true),
                            r.error.clone().unwrap_or_default(),
                        )
                    })
                    .collect();
                let _ = history::append(&entries);
                let text = if english {
                    format!("Windows cleanup freed {}.", format_size(freed))
                } else {
                    format!("Dọn Windows đã giải phóng {}.", format_size(freed))
                };
                self.say(if errors > 0 { Tone::Warning } else { Tone::Success }, text);
                self.win_results = results;
                self.history_loaded = false;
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
                    format!("Could not run with administrator rights ({error}).")
                } else {
                    format!("Không chạy được với quyền quản trị ({error}).")
                };
                self.say(Tone::Error, text);
            }
        }
        self.drives = platform::drives();
        self.win_estimates = None;
    }

    pub(super) fn windows_page(&mut self, ui: &mut egui::Ui) {
        let english = self.english;
        page_header(
            ui,
            tr(english, "Dọn Windows", "Windows cleanup"),
            tr(
                english,
                "Bộ nhớ đệm và tệp tạm của chính Windows. Các mục này nằm trong thư mục hệ thống nên cần quyền quản trị.",
                "Caches and temporary files of Windows itself. They live in system folders, so administrator rights are needed.",
            ),
        );
        if self.win_estimates.is_none() && self.idle() {
            self.load_estimates();
        }
        if self.job == Some(Job::Admin) {
            card(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.label(
                        RichText::new(tr(english, "Đang dọn với quyền quản trị…", "Cleaning with administrator rights…"))
                            .size(17.0)
                            .strong()
                            .color(TEXT),
                    );
                });
                ui.label(
                    RichText::new(tr(
                        english,
                        "Đừng tắt máy. Dọn kho thành phần (DISM) và Nén Windows (Compact OS) có thể mất 5–30 phút.",
                        "Keep your PC on. Component store cleanup (DISM) and Compact OS can take 5–30 minutes.",
                    ))
                    .color(MUTED),
                );
            });
            ui.add_space(12.0);
        }
        notice(
            ui,
            Tone::Info,
            tr(
                english,
                "Khi bạn bấm Dọn, Windows sẽ hỏi xác nhận quyền quản trị (UAC). Ứng dụng chỉ chạy đúng các mục bạn chọn bên dưới, dùng công cụ có sẵn của Windows khi có.",
                "When you press Clean, Windows asks you to allow administrator rights (UAC). Only the items you choose below run, using Windows' own tools where they exist.",
            ),
        );
        ui.add_space(8.0);
        let idle = self.idle();
        for (index, task) in WinTask::ALL.into_iter().enumerate() {
            card(ui, |ui| {
                ui.horizontal(|ui| {
                    // Hibernation that is already off has nothing to do.
                    let hibernation = matches!(task, WinTask::Hibernation | WinTask::HibernationReduced);
                    let already_off = hibernation && self.win_estimates.as_ref().is_some_and(|list| list[index] == Some(0));
                    if already_off {
                        self.win_selected[index] = false;
                    }
                    let toggled = ui
                        .add_enabled(
                            !already_off,
                            egui::Checkbox::new(&mut self.win_selected[index], RichText::new(task.title(english)).strong().color(TEXT)),
                        )
                        .changed();
                    // Choosing one hibernation option clears the other.
                    if toggled && self.win_selected[index] {
                        if let Some(other) = task.conflicts_with() {
                            if let Some(position) = WinTask::ALL.iter().position(|candidate| *candidate == other) {
                                self.win_selected[position] = false;
                            }
                        }
                    }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let estimate = match self.win_estimates.as_ref().map(|list| list[index]) {
                            None => tr(english, "Đang đo…", "Measuring…").to_string(),
                            Some(Some(0)) if hibernation => tr(english, "Đã tắt", "Already off").to_string(),
                            Some(Some(bytes)) => {
                                if english {
                                    format!("About {}", format_size(bytes))
                                } else {
                                    format!("Khoảng {}", format_size(bytes))
                                }
                            }
                            Some(None) => task
                                .unknown_size_hint(english)
                                .unwrap_or(tr(english, "Cần quyền quản trị để đo", "Needs admin rights to measure"))
                                .to_string(),
                        };
                        ui.label(RichText::new(estimate).color(MUTED));
                    });
                });
                ui.label(RichText::new(task.description(english)).color(MUTED));
                if let Some(result) = self.win_results.iter().find(|result| result.task == task) {
                    let (tone, text) = match &result.error {
                        Some(error) => (
                            Tone::Warning,
                            if english {
                                format!("Last run: freed {} — {error}", format_size(result.freed))
                            } else {
                                format!("Lần chạy trước: giải phóng {} — {error}", format_size(result.freed))
                            },
                        ),
                        None => (
                            Tone::Success,
                            if english {
                                format!("Last run: freed {}", format_size(result.freed))
                            } else {
                                format!("Lần chạy trước: giải phóng {}", format_size(result.freed))
                            },
                        ),
                    };
                    notice(ui, tone, text);
                }
            });
            ui.add_space(8.0);
        }
        let chosen = self.chosen_tasks().len();
        ui.horizontal(|ui| {
            let label = if english {
                format!("Clean {chosen} items (needs admin)…")
            } else {
                format!("Dọn {chosen} mục (cần quyền quản trị)…")
            };
            if ui.add_enabled(idle && chosen > 0 && cfg!(windows), primary_button(label)).clicked() {
                self.dialog = Some(Dialog::Admin);
            }
            if ui.add_enabled(idle, secondary_button(tr(english, "Đo lại", "Measure again"))).clicked() {
                self.win_estimates = None;
            }
        });
        if let Some(path) = self.windows_old.clone() {
            ui.add_space(12.0);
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
        ui.add_space(12.0);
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

    pub(super) fn windows_dialog(&mut self, ctx: &egui::Context) {
        let english = self.english;
        let tasks = self.chosen_tasks();
        let mut close = false;
        let mut confirmed = false;
        let response = egui::Modal::new(egui::Id::unique("confirm-admin")).frame(dialog_frame()).show(ctx, |ui| {
            ui.set_width(460.0);
            ui.label(RichText::new(tr(english, "Dọn Windows với quyền quản trị?", "Clean Windows with administrator rights?")).size(20.0).strong().color(TEXT));
            ui.add_space(4.0);
            for task in &tasks {
                bullet(ui, task.title(english));
            }
            ui.add_space(6.0);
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
            ui.add_space(10.0);
            ui.horizontal(|ui| {
                if ui.add(secondary_button(tr(english, "Hủy", "Cancel"))).clicked() {
                    close = true;
                }
                if ui.add(primary_button(tr(english, "Tiếp tục", "Continue"))).clicked() {
                    confirmed = true;
                }
            });
        });
        if response.should_close() || close {
            self.dialog = None;
        }
        if confirmed {
            self.dialog = None;
            self.spawn(Job::Admin, move || WorkerMsg::AdminDone(admin::run_elevated(&tasks)));
        }
    }
}
