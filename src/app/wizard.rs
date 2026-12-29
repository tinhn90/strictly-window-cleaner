//! Cleanup wizard: choose drives and sections, review what was found one step at a time,
//! clean everything chosen in one go, then read a report that links to the other tools.
//!
//! Safe ("An toàn") groups are ticked by default. Groups to review ("Nên xem lại") start
//! unticked and can be added one by one or all at once. Files are deleted permanently.

use super::*;
use admin::WinTask;
use docker::{DockerError, DockerTask};
use scan::Category;
use windows::{windows_old_card, windows_task_warnings};

const PROJECT_AGE_CHOICES: [u64; 4] = [30, 90, 180, 365];
/// Rows shown when a group is expanded.
const PREVIEW_ROWS: usize = 30;

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub(super) enum Step {
    Start,
    Scanning,
    Temp,
    Dev,
    Windows,
    Confirm,
    Running,
    Report,
}

/// Items of one category found by the wizard, chosen or not as a whole.
pub(super) struct Group {
    category: Category,
    items: Vec<Item>,
    bytes: u64,
    chosen: bool,
}

impl Group {
    fn risk(&self) -> Risk {
        self.category.risk()
    }
}

/// Splits items into one group per category: safe groups first, then the largest.
fn into_groups(items: Vec<Item>) -> Vec<Group> {
    let mut groups: Vec<Group> = Vec::new();
    for item in items {
        match groups.iter_mut().find(|group| group.category == item.category) {
            Some(group) => {
                group.bytes += item.size;
                group.items.push(item);
            }
            None => {
                groups.push(Group { category: item.category, bytes: item.size, chosen: item.risk() == Risk::Normal, items: vec![item] })
            }
        }
    }
    for group in &mut groups {
        group.items.sort_by_key(|item| std::cmp::Reverse(item.size));
    }
    groups.sort_by(|a, b| risk_index(a.risk()).cmp(&risk_index(b.risk())).then(b.bytes.cmp(&a.bytes)));
    groups
}

fn chosen_targets(groups: &[Group]) -> Vec<DeleteTarget> {
    groups.iter().filter(|group| group.chosen).flat_map(|group| group.items.iter().map(DeleteTarget::from)).collect()
}

fn chosen_totals(groups: &[Group]) -> (usize, u64) {
    groups.iter().filter(|group| group.chosen).fold((0, 0), |(count, bytes), group| (count + group.items.len(), bytes + group.bytes))
}

/// Everything the wizard's scan found.
pub(super) struct Found {
    temp: Vec<Item>,
    dev: Vec<Item>,
    cancelled: bool,
    skipped_cloud: u64,
    bin: Option<RecycleBinInfo>,
    docker: Option<Result<Vec<docker::Usage>, DockerError>>,
    estimates: Option<Vec<Option<u64>>>,
}

/// What the wizard did.
pub(super) struct Outcome {
    temp: DeleteReport,
    dev: DeleteReport,
    bin: Option<(EmptyOutcome, u64)>,
    docker: Vec<docker::TaskResult>,
    windows: Option<Result<Vec<TaskResult>, admin::RunError>>,
}

impl Outcome {
    fn bin_freed(&self) -> u64 {
        match self.bin {
            Some((EmptyOutcome::Emptied, bytes)) => bytes,
            _ => 0,
        }
    }

    fn docker_freed(&self) -> u64 {
        self.docker.iter().map(|result| result.freed).sum()
    }

    fn windows_freed(&self) -> u64 {
        match &self.windows {
            Some(Ok(results)) => results.iter().map(|result| result.freed).sum(),
            _ => 0,
        }
    }

    fn freed(&self) -> u64 {
        self.temp.freed + self.dev.freed + self.bin_freed() + self.docker_freed() + self.windows_freed()
    }

    fn deleted(&self) -> usize {
        self.temp.deleted.len() + self.dev.deleted.len()
    }

    fn failed(&self) -> usize {
        self.temp.failed + self.dev.failed
    }
}

pub(super) struct Wizard {
    pub(super) step: Step,
    dev: bool,
    windows: bool,
    /// Drives other than the system drive, searched for old project build folders.
    extra_drives: Vec<(PathBuf, bool)>,
    temp_age: u64,
    project_age: u64,
    temp_groups: Vec<Group>,
    dev_groups: Vec<Group>,
    skipped_cloud: u64,
    bin: Option<RecycleBinInfo>,
    empty_bin: bool,
    docker: Option<Result<Vec<docker::Usage>, DockerError>>,
    docker_selected: [bool; DockerTask::ALL.len()],
    estimates: Option<Vec<Option<u64>>>,
    win_selected: [bool; WinTask::ALL.len()],
    free_before: Option<u64>,
    free_after: Option<u64>,
    windows_old: Option<PathBuf>,
    outcome: Option<Outcome>,
    /// Groups whose items are shown.
    expanded: HashSet<Category>,
}

pub(super) fn same_drive(a: &Path, b: &Path) -> bool {
    let key = |path: &Path| path.to_string_lossy().trim_end_matches(['\\', '/']).to_ascii_lowercase();
    key(a) == key(b)
}

impl Wizard {
    pub(super) fn new(drives: &[DriveInfo]) -> Self {
        let system = admin::system_drive();
        Self {
            step: Step::Start,
            dev: false,
            windows: false,
            extra_drives: drives
                .iter()
                .filter(|drive| !same_drive(&drive.root, &system))
                .map(|drive| (drive.root.clone(), false))
                .collect(),
            temp_age: 1,
            project_age: 30,
            temp_groups: Vec::new(),
            dev_groups: Vec::new(),
            skipped_cloud: 0,
            bin: None,
            empty_bin: false,
            docker: None,
            docker_selected: DockerTask::ALL.map(DockerTask::default_selected),
            estimates: None,
            win_selected: WinTask::ALL.map(WinTask::default_selected),
            free_before: None,
            free_after: None,
            windows_old: None,
            outcome: None,
            expanded: HashSet::new(),
        }
    }

    /// Steps shown in the header, in order.
    fn steps(&self) -> Vec<Step> {
        let mut steps = vec![Step::Start, Step::Temp];
        if self.dev {
            steps.push(Step::Dev);
        }
        if self.windows {
            steps.push(Step::Windows);
        }
        steps.extend([Step::Confirm, Step::Report]);
        steps
    }

    /// The header step a transient step belongs to.
    fn shown_step(&self) -> Step {
        match self.step {
            Step::Scanning => Step::Start,
            Step::Running => Step::Confirm,
            step => step,
        }
    }

    fn move_by(&mut self, offset: isize) {
        let steps = self.steps();
        let current = steps.iter().position(|step| *step == self.shown_step()).unwrap_or(0) as isize;
        let next = (current + offset).clamp(0, steps.len() as isize - 1) as usize;
        self.step = steps[next];
    }

    fn docker_ready(&self) -> bool {
        self.dev && matches!(self.docker, Some(Ok(_)))
    }

    fn docker_tasks(&self) -> Vec<DockerTask> {
        if !self.docker_ready() {
            return Vec::new();
        }
        DockerTask::ALL.into_iter().zip(self.docker_selected).filter(|(_, chosen)| *chosen).map(|(task, _)| task).collect()
    }

    fn windows_tasks(&self) -> Vec<WinTask> {
        if !self.windows || self.estimates.is_none() {
            return Vec::new();
        }
        WinTask::ALL
            .into_iter()
            .enumerate()
            .filter(|(index, task)| self.win_selected[*index] && !self.hibernation_off(*index, *task))
            .map(|(_, task)| task)
            .collect()
    }

    fn hibernation_off(&self, index: usize, task: WinTask) -> bool {
        matches!(task, WinTask::Hibernation | WinTask::HibernationReduced)
            && self.estimates.as_ref().is_some_and(|list| list[index] == Some(0))
    }

    fn bin_chosen(&self) -> bool {
        self.empty_bin && self.bin.is_some_and(|bin| bin.items > 0)
    }

    fn windows_estimate(&self) -> u64 {
        let Some(estimates) = &self.estimates else { return 0 };
        WinTask::ALL
            .into_iter()
            .enumerate()
            .filter(|(index, task)| self.win_selected[*index] && !self.hibernation_off(*index, *task))
            .filter_map(|(index, _)| estimates[index])
            .sum()
    }

    fn nothing_chosen(&self) -> bool {
        self.chosen_bytes() == 0 && self.docker_tasks().is_empty() && self.windows_tasks().is_empty()
    }

    /// Bytes the chosen work is expected to free (Docker is not counted: its sizes are estimates).
    fn chosen_bytes(&self) -> u64 {
        let mut bytes = chosen_totals(&self.temp_groups).1;
        if self.dev {
            bytes += chosen_totals(&self.dev_groups).1;
        }
        if self.bin_chosen() {
            bytes += self.bin.map_or(0, |bin| bin.bytes);
        }
        if self.windows {
            bytes += self.windows_estimate();
        }
        bytes
    }
}

/// One row per group in a grouped list: tick it as a whole, click the row to see its
/// largest items.
fn group_list(ui: &mut egui::Ui, english: bool, groups: &mut [Group], expanded: &mut HashSet<Category>) {
    list(ui, |list| {
        for group in groups.iter_mut() {
            let open = expanded.contains(&group.category);
            if list.row(|ui| group_row(ui, english, group, open)) && !expanded.remove(&group.category) {
                expanded.insert(group.category);
            }
            if open {
                list.detail(|ui| group_items(ui, english, group));
            }
        }
    });
}

/// Draws a group's row by hand so the whole row can be clicked; the checkbox sits on top
/// and keeps its own clicks. Returns whether the row (not the checkbox) was clicked.
fn group_row(ui: &mut egui::Ui, english: bool, group: &mut Group, open: bool) -> bool {
    let (rect, response) = ui.allocate_exact_size(egui::vec2(ui.available_width(), ROW_HEIGHT), egui::Sense::click());
    if response.hovered() {
        ui.painter().rect_filled(rect.expand2(egui::vec2(14.0, 0.0)), CornerRadius::ZERO, Color32::from_black_alpha(6));
    }
    let check_rect = egui::Rect::from_min_size(rect.left_top(), egui::vec2(16.0, rect.height()));
    ui.put(check_rect, Check::new(&mut group.chosen, ""));
    let painter = ui.painter();
    let y = rect.center().y;
    chevron(painter, egui::pos2(rect.right() - 6.0, y), 4.0, open, TERTIARY);
    let size = painter.layout_no_wrap(format_size(group.bytes), egui::FontId::proportional(13.5), TEXT);
    let size_left = rect.right() - 22.0 - size.size().x;
    painter.galley(egui::pos2(size_left, y - size.size().y / 2.0), size, TEXT);
    let count = group.items.len();
    let count = painter.layout_no_wrap(
        if english { format!("{count} item{}", if count == 1 { "" } else { "s" }) } else { format!("{count} mục") },
        egui::FontId::proportional(12.5),
        MUTED,
    );
    let count_left = size_left - 14.0 - count.size().x;
    painter.galley(egui::pos2(count_left, y - count.size().y / 2.0), count, MUTED);
    let label = painter.layout_no_wrap(group.category.label(english).to_string(), egui::FontId::proportional(13.5), TEXT);
    let label_rect = egui::Rect::from_x_y_ranges(rect.left() + 24.0..=count_left - 10.0, rect.y_range());
    painter.with_clip_rect(label_rect).galley(egui::pos2(label_rect.left(), y - label.size().y / 2.0), label, TEXT);
    response.clicked()
}

/// The largest items of an expanded group.
fn group_items(ui: &mut egui::Ui, english: bool, group: &Group) {
    ui.spacing_mut().item_spacing.y = 2.0;
    for item in group.items.iter().take(PREVIEW_ROWS) {
        ui.horizontal(|ui| {
            ui.add_space(24.0);
            ui.add_sized([72.0, 18.0], egui::Label::new(RichText::new(format_size(item.size)).small().color(TEXT)));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if cfg!(windows)
                    && ui
                        .add(link_button(tr(english, "Mở", "Open")).small())
                        .on_hover_text(tr(english, "Mở vị trí trong File Explorer", "Show in File Explorer"))
                        .clicked()
                {
                    platform::reveal_in_explorer(&item.path);
                }
                let path = display_path(&item.path);
                ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                    ui.add(egui::Label::new(RichText::new(&path).small().color(MUTED)).truncate())
                        .on_hover_text(item.path.display().to_string());
                });
            });
        });
    }
    let more = group.items.len().saturating_sub(PREVIEW_ROWS);
    if more > 0 {
        ui.horizontal(|ui| {
            ui.add_space(24.0);
            ui.label(
                RichText::new(if english { format!("… and {more} more") } else { format!("… và {more} mục khác") }).small().color(MUTED),
            );
        });
    }
}

/// A caption with a colored dot, and optionally a "choose all" box on the right.
fn risk_header(ui: &mut egui::Ui, color: Color32, text: &str, choose_all: Option<(&mut bool, &str)>) -> bool {
    ui.add_space(10.0);
    let changed = ui
        .horizontal(|ui| {
            ui.add_space(4.0);
            dot(ui, color);
            ui.label(RichText::new(text).size(12.5).strong().color(MUTED));
            let mut changed = false;
            if let Some((all, label)) = choose_all {
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.add_space(4.0);
                    changed = ui.add(Check::new(all, RichText::new(label).size(12.5).color(MUTED))).changed();
                });
            }
            changed
        })
        .inner;
    ui.add_space(2.0);
    changed
}

/// Safe groups, then groups to review with a box that ticks them all.
fn risk_sections(ui: &mut egui::Ui, english: bool, groups: &mut [Group], expanded: &mut HashSet<Category>) {
    let split = groups.iter().position(|group| group.risk() != Risk::Normal).unwrap_or(groups.len());
    let (safe, review) = groups.split_at_mut(split);
    if safe.is_empty() && review.is_empty() {
        ui.add_space(6.0);
        notice(ui, Tone::Success, tr(english, "Không tìm thấy gì cần dọn ở bước này.", "Nothing to clean in this step."));
        return;
    }
    if !safe.is_empty() {
        risk_header(ui, SUCCESS, tr(english, "An toàn — đã chọn sẵn", "Safe — chosen for you"), None);
        group_list(ui, english, safe, expanded);
        footnote(
            ui,
            tr(
                english,
                "Cache và tệp tạm được nhận diện rõ, ứng dụng tự tạo lại khi cần.",
                "Recognized caches and temporary files that apps rebuild when needed.",
            ),
        );
    }
    if !review.is_empty() {
        let mut all = review.iter().all(|group| group.chosen);
        let label = tr(english, "Chọn tất cả", "Choose all");
        if risk_header(ui, WARNING, tr(english, "Nên xem lại — chưa chọn", "Review — not chosen"), Some((&mut all, label))) {
            for group in review.iter_mut() {
                group.chosen = all;
            }
        }
        group_list(ui, english, review, expanded);
        footnote(
            ui,
            tr(
                english,
                "Thường xóa được, nhưng có thể chứa thứ bạn còn cần (bộ cài, log, dump, model AI, môi trường Python…). Bấm vào một dòng để xem trước khi chọn.",
                "Usually fine to delete, but may hold something you still need (installers, logs, crash dumps, AI models, Python environments…). Click a row to look first.",
            ),
        );
    }
}

/// A path as shown in the lists.
fn display_path(path: &Path) -> String {
    path.display().to_string()
}

/// A disk row: icon, name, second line, capacity bar, free space and an optional link on the
/// right. Returns whether the link was clicked.
pub(super) fn disk_row(
    ui: &mut egui::Ui,
    english: bool,
    name: &str,
    subtitle: &str,
    drive: Option<&DriveInfo>,
    action: Option<&str>,
) -> bool {
    let (rect, _) = ui.allocate_exact_size(egui::vec2(20.0, 20.0), egui::Sense::hover());
    icon(ui.painter(), rect, Icon::Disk, ACCENT);
    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
        let clicked = action.is_some_and(|label| ui.add(link_button(label)).clicked());
        if let Some(drive) = drive {
            let used = if drive.total > 0 { 1.0 - drive.free as f32 / drive.total as f32 } else { 0.0 };
            let text = if english {
                format!("{} free of {}", format_size(drive.free), format_size(drive.total))
            } else {
                format!("trống {} / {}", format_size(drive.free), format_size(drive.total))
            };
            ui.add_sized([128.0, 18.0], egui::Label::new(RichText::new(text).small().color(if used > 0.9 { DANGER } else { MUTED })));
            capacity_bar(ui, used, 130.0, 6.0);
        }
        ui.with_layout(egui::Layout::top_down(egui::Align::LEFT), |ui| {
            ui.add_space(6.0);
            ui.spacing_mut().item_spacing.y = 1.0;
            ui.label(RichText::new(name).strong().color(TEXT));
            ui.label(RichText::new(subtitle).small().color(MUTED));
            ui.add_space(6.0);
        });
        clicked
    })
    .inner
}

impl CleanerApp {
    pub(super) fn wizard_page(&mut self, ui: &mut egui::Ui) {
        let english = self.english;
        let (title, subtitle) = match self.wizard.step {
            Step::Start => (
                tr(english, "Dọn dẹp máy tính", "Clean up your PC"),
                tr(
                    english,
                    "Chọn những gì cần dọn. Chưa có gì bị xóa cho tới khi bạn xác nhận.",
                    "Choose what to clean. Nothing is deleted until you confirm.",
                ),
            ),
            Step::Scanning => (tr(english, "Đang quét…", "Scanning…"), ""),
            Step::Temp => (
                tr(english, "Tệp tạm & cache", "Temporary files & caches"),
                tr(
                    english,
                    "Mục an toàn đã được chọn sẵn. Bấm vào một dòng để xem bên trong.",
                    "Safe items are already chosen. Click a row to see what is inside.",
                ),
            ),
            Step::Dev => (
                tr(english, "Cho lập trình viên", "For developers"),
                tr(
                    english,
                    "Build và cache được tạo lại hoặc tải lại khi cần.",
                    "Builds and caches are rebuilt or downloaded again when needed.",
                ),
            ),
            Step::Windows => (
                tr(english, "Dọn Windows", "Windows cleanup"),
                tr(
                    english,
                    "Bộ nhớ đệm và tệp tạm của chính Windows. Windows hỏi quyền quản trị (UAC) một lần.",
                    "Caches and temporary files of Windows itself. Windows asks for administrator rights (UAC) once.",
                ),
            ),
            Step::Confirm => (tr(english, "Sẵn sàng dọn", "Ready to clean"), tr(english, "Kiểm tra lại lần cuối.", "One last look.")),
            Step::Running => (tr(english, "Đang dọn dẹp…", "Cleaning up…"), ""),
            Step::Report => (tr(english, "Đã dọn xong", "All done"), ""),
        };
        page_header(ui, title, subtitle);
        self.stepper(ui);
        ui.add_space(12.0);
        if matches!(self.wizard.step, Step::Scanning | Step::Running) {
            egui::ScrollArea::vertical().id_salt(("wizard", self.wizard.step)).auto_shrink([false; 2]).show(ui, |ui| self.wizard_step(ui));
            return;
        }
        // The action bar stays at the bottom, under long lists.
        ui.with_layout(egui::Layout::bottom_up(egui::Align::LEFT), |ui| {
            self.wizard_actions(ui);
            ui.with_layout(egui::Layout::top_down(egui::Align::LEFT), |ui| {
                egui::ScrollArea::vertical().id_salt(("wizard", self.wizard.step)).auto_shrink([false; 2]).show(ui, |ui| {
                    ui.set_max_width(ui.available_width().min(860.0));
                    self.wizard_step(ui);
                    ui.add_space(8.0);
                });
            });
        });
    }

    fn wizard_step(&mut self, ui: &mut egui::Ui) {
        match self.wizard.step {
            Step::Start => self.wizard_start(ui),
            Step::Scanning => {
                let title = tr(self.english, "Đang tìm tệp có thể dọn…", "Looking for things to clean…");
                self.progress_card(ui, title);
            }
            Step::Temp => self.wizard_temp(ui),
            Step::Dev => self.wizard_dev(ui),
            Step::Windows => self.wizard_windows(ui),
            Step::Confirm => self.wizard_confirm(ui),
            Step::Running => self.wizard_running(ui),
            Step::Report => self.wizard_report(ui),
        }
    }

    fn step_label(&self, step: Step) -> &'static str {
        let english = self.english;
        match step {
            Step::Start | Step::Scanning => tr(english, "Chọn", "Choose"),
            Step::Temp => tr(english, "Tệp tạm & cache", "Temp & cache"),
            Step::Dev => tr(english, "Lập trình viên", "Developer"),
            Step::Windows => "Windows",
            Step::Confirm | Step::Running => tr(english, "Xác nhận", "Confirm"),
            Step::Report => tr(english, "Báo cáo", "Report"),
        }
    }

    /// One thin segment per step with its name under it. Earlier steps can be clicked.
    fn stepper(&mut self, ui: &mut egui::Ui) {
        let steps = self.wizard.steps();
        let current = steps.iter().position(|step| *step == self.wizard.shown_step()).unwrap_or(0);
        let can_go_back = !matches!(self.wizard.step, Step::Scanning | Step::Running | Step::Report);
        let width = ui.available_width().min(860.0);
        let gap = 6.0;
        let segment = (width - gap * (steps.len() as f32 - 1.0)) / steps.len() as f32;
        let (rect, _) = ui.allocate_exact_size(egui::vec2(width, 26.0), egui::Sense::hover());
        let mut go_to = None;
        for (index, step) in steps.iter().enumerate() {
            let left = rect.left() + index as f32 * (segment + gap);
            let bar = egui::Rect::from_min_size(egui::pos2(left, rect.top()), egui::vec2(segment, 4.0));
            let done = index < current;
            let color = if index <= current { ACCENT } else { Color32::from_rgb(222, 222, 228) };
            ui.painter().rect_filled(bar, CornerRadius::same(2), color);
            let text_color = match index.cmp(&current) {
                std::cmp::Ordering::Less => TEXT,
                std::cmp::Ordering::Equal => ACCENT,
                std::cmp::Ordering::Greater => TERTIARY,
            };
            let area = egui::Rect::from_min_size(egui::pos2(left, rect.top()), egui::vec2(segment, rect.height()));
            let clickable = done && can_go_back;
            let response = ui.interact(area, egui::Id::unique("wizard-step").with(index), egui::Sense::click());
            let underline = clickable && response.hovered();
            let galley = ui.painter().layout_no_wrap(self.step_label(*step).to_string(), egui::FontId::proportional(12.0), text_color);
            let pos = egui::pos2(left, rect.top() + 9.0);
            if underline {
                ui.painter().hline(pos.x..=pos.x + galley.size().x, pos.y + galley.size().y, Stroke::new(1.0, text_color));
            }
            ui.painter().with_clip_rect(area).galley(pos, galley, text_color);
            if clickable && response.clicked() {
                go_to = Some(*step);
            }
        }
        if let Some(step) = go_to {
            self.wizard.step = step;
        }
    }

    /// Buttons at the bottom of each step.
    fn wizard_actions(&mut self, ui: &mut egui::Ui) {
        let english = self.english;
        let idle = self.idle();
        action_bar(ui, |ui| match self.wizard.step {
            Step::Start => {
                ui.label(RichText::new(tr(english, "Thường mất dưới một phút.", "Usually takes less than a minute.")).small().color(MUTED));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.add_enabled(idle, primary_button(tr(english, "Bắt đầu quét", "Start scan"))).clicked() {
                        self.start_wizard_scan();
                    }
                });
            }
            Step::Temp | Step::Dev | Step::Windows => {
                if ui.add(secondary_button(tr(english, "Quay lại", "Back"))).clicked() {
                    self.wizard.move_by(-1);
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.add(primary_button(tr(english, "Tiếp tục", "Continue"))).clicked() {
                        self.wizard.move_by(1);
                    }
                    let bytes = format_size(self.wizard.chosen_bytes());
                    ui.label(
                        RichText::new(if english { format!("Chosen: about {bytes}") } else { format!("Đã chọn: khoảng {bytes}") })
                            .color(MUTED),
                    );
                });
            }
            Step::Confirm => {
                if ui.add(secondary_button(tr(english, "Quay lại", "Back"))).clicked() {
                    self.wizard.move_by(-1);
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let nothing = self.wizard.nothing_chosen();
                    let label = tr(english, "Dọn ngay", "Clean now");
                    if ui.add_enabled(idle && !nothing, danger_button(label)).clicked() {
                        self.start_wizard_clean();
                    }
                });
            }
            Step::Report => {
                if ui.add(secondary_button(tr(english, "Xem lịch sử", "View history"))).clicked() {
                    self.page = Page::History;
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.add_enabled(idle, primary_button(tr(english, "Dọn lại từ đầu", "Start over"))).clicked() {
                        self.wizard.step = Step::Start;
                        self.wizard.outcome = None;
                    }
                });
            }
            Step::Scanning | Step::Running => {}
        });
    }

    // ------------------------------------------------------------------ start

    fn wizard_start(&mut self, ui: &mut egui::Ui) {
        let english = self.english;
        let system = admin::system_drive();
        let drives = self.drives.clone();
        section_header(ui, tr(english, "Ổ đĩa", "Drives"));
        let mut ticked = false;
        list(ui, |list| {
            let info = drives.iter().find(|drive| same_drive(&drive.root, &system));
            let name = system.display().to_string();
            list.row(|ui| {
                disk_row(
                    ui,
                    english,
                    &name,
                    tr(english, "Ổ hệ thống — tệp tạm, cache, build dự án cũ", "System drive — temp files, caches, old project builds"),
                    info,
                    None,
                )
            });
            for (root, chosen) in &mut self.wizard.extra_drives {
                let info = drives.iter().find(|drive| same_drive(&drive.root, root));
                let name = root.display().to_string();
                list.row(|ui| {
                    if ui.add(Check::new(chosen, "")).changed() && *chosen {
                        ticked = true;
                    }
                    disk_row(ui, english, &name, tr(english, "Chỉ tìm build của dự án cũ", "Old project builds only"), info, None);
                });
            }
        });
        if ticked {
            self.wizard.dev = true;
        }

        section_header(ui, tr(english, "Nội dung cần dọn", "What to clean"));
        let wizard = &mut self.wizard;
        let mut dev_changed = false;
        list(ui, |list| {
            list.titled_row(
                RichText::new(tr(english, "Tệp tạm & cache", "Temporary files & caches")).color(TEXT),
                tr(
                    english,
                    "Tệp tạm, cache trình duyệt và ứng dụng, cache shader và ảnh thu nhỏ, log và dump cũ, bộ cài cũ trong Downloads, Thùng rác.",
                    "Temp files, browser and app caches, shader and thumbnail caches, old logs and crash dumps, old installers in Downloads, the Recycle Bin.",
                ),
                |ui| ui.label(RichText::new(tr(english, "Luôn bật", "Always on")).color(MUTED)),
            );
            list.titled_row(
                RichText::new(tr(english, "Cho lập trình viên", "For developers")).color(TEXT),
                tr(
                    english,
                    "node_modules, target, bin/obj, .venv… trong dự án lâu không sửa; cache npm, pip, Gradle, Maven, Cargo, NuGet, Go; model AI; Docker.",
                    "node_modules, target, bin/obj, .venv… in projects not changed for a while; npm, pip, Gradle, Maven, Cargo, NuGet, Go caches; AI models; Docker.",
                ),
                |ui| dev_changed = toggle(ui, &mut wizard.dev).changed(),
            );
            list.titled_row(
                RichText::new(tr(english, "Dọn Windows", "Windows cleanup")).color(TEXT),
                tr(
                    english,
                    "Bộ nhớ đệm Windows Update, Delivery Optimization, Windows\\Temp, báo cáo lỗi, kho thành phần, ngủ đông… Cần quyền quản trị (UAC).",
                    "Windows Update cache, Delivery Optimization, Windows\\Temp, error reports, component store, hibernation… Needs administrator rights (UAC).",
                ),
                |ui| toggle(ui, &mut wizard.windows),
            );
        });
        if dev_changed && !wizard.dev {
            for (_, chosen) in &mut wizard.extra_drives {
                *chosen = false;
            }
        }

        section_header(ui, tr(english, "Tùy chọn", "Options"));
        list(ui, |list| {
            list.titled_row(
                RichText::new(tr(english, "Chỉ xóa tệp tạm không đổi trong", "Only temporary files unchanged for")).color(TEXT),
                "",
                |ui| {
                    let label = |days: u64| {
                        if english {
                            format!("{days} day{}", if days == 1 { "" } else { "s" })
                        } else {
                            format!("{days} ngày")
                        }
                    };
                    egui::ComboBox::from_id_salt("wizard-temp-age").icon(popup_icon).selected_text(label(wizard.temp_age)).show_ui(
                        ui,
                        |ui| {
                            for days in TEMP_AGE_CHOICES {
                                ui.selectable_value(&mut wizard.temp_age, days, label(days));
                            }
                        },
                    );
                },
            );
            list.titled_row(
                RichText::new(tr(english, "Dự án được coi là cũ khi không sửa trong", "A project is old when unchanged for")).color(TEXT),
                "",
                |ui| {
                    let label = |days: u64| if english { format!("{days}+ days") } else { format!("từ {days} ngày") };
                    egui::ComboBox::from_id_salt("wizard-project-age").icon(popup_icon).selected_text(label(wizard.project_age)).show_ui(
                        ui,
                        |ui| {
                            for days in PROJECT_AGE_CHOICES {
                                ui.selectable_value(&mut wizard.project_age, days, label(days));
                            }
                        },
                    );
                },
            );
        });
        footnote(
            ui,
            tr(
                english,
                "Luôn bỏ qua: thư mục Windows, Program Files, tệp hệ thống, tệp OneDrive chỉ có trên cloud, cookie, mật khẩu và lịch sử duyệt web.",
                "Always left alone: the Windows folder, Program Files, system files, cloud-only OneDrive files, cookies, passwords and browsing history.",
            ),
        );
    }

    fn start_wizard_scan(&mut self) {
        if !self.idle() {
            return;
        }
        let wizard = &mut self.wizard;
        let request = ScanRequest::Cleanup {
            app_caches: true,
            // Developer caches are listed as whole folders by the developer step instead.
            dev_caches: false,
            old_dumps: true,
            thumbnail_cache: true,
            shader_cache: true,
            app_logs: true,
            old_installers: true,
            temp_min_age_days: wizard.temp_age,
        };
        let dev = wizard.dev;
        let windows = wizard.windows;
        let project_age = wizard.project_age;
        let mut roots = vec![admin::system_drive()];
        roots.extend(wizard.extra_drives.iter().filter(|(_, chosen)| *chosen).map(|(root, _)| root.clone()));
        wizard.step = Step::Scanning;
        wizard.outcome = None;
        self.progress.reset();
        let progress = self.progress.clone();
        self.spawn(Job::Wizard, move || {
            let cleanup = scan::run_scan(&request, &progress);
            let mut found = Found {
                temp: cleanup.items,
                dev: Vec::new(),
                cancelled: false,
                skipped_cloud: cleanup.skipped_cloud,
                bin: None,
                docker: None,
                estimates: None,
            };
            if dev && !progress.cancelled() {
                found.dev = scan::run_scan(&ScanRequest::DevCaches, &progress).items;
                found.dev.extend(scan::wizard_dev_projects(&roots, project_age, &progress));
                if !progress.cancelled() {
                    found.docker = Some(docker::usage());
                }
            }
            if windows && !progress.cancelled() {
                found.estimates = Some(WinTask::ALL.into_iter().map(admin::estimate).collect());
            }
            found.bin = platform::query_recycle_bin();
            found.cancelled = progress.cancelled();
            WorkerMsg::WizardScanned(Box::new(found))
        });
    }

    pub(super) fn wizard_scanned(&mut self, found: Found) {
        let english = self.english;
        let wizard = &mut self.wizard;
        if found.cancelled {
            wizard.step = Step::Start;
            self.say(Tone::Info, tr(english, "Đã dừng quét. Chưa có gì bị xóa.", "Scan stopped. Nothing was deleted."));
            return;
        }
        wizard.temp_groups = into_groups(found.temp);
        wizard.dev_groups = into_groups(found.dev);
        wizard.skipped_cloud = found.skipped_cloud;
        wizard.bin = found.bin;
        wizard.empty_bin = false;
        wizard.docker = found.docker;
        wizard.docker_selected = DockerTask::ALL.map(DockerTask::default_selected);
        wizard.estimates = found.estimates;
        wizard.win_selected = WinTask::ALL.map(WinTask::default_selected);
        wizard.expanded.clear();
        wizard.step = Step::Temp;
        self.set_status(Status::Welcome);
    }

    // ---------------------------------------------------------- review steps

    fn wizard_temp(&mut self, ui: &mut egui::Ui) {
        let english = self.english;
        let wizard = &mut self.wizard;
        risk_sections(ui, english, &mut wizard.temp_groups, &mut wizard.expanded);
        if let Some(bin) = wizard.bin.filter(|bin| bin.items > 0) {
            risk_header(ui, WARNING, tr(english, "Thùng rác", "Recycle Bin"), None);
            let count = match (english, bin.items) {
                (true, 1) => "1 item".to_string(),
                (true, items) => format!("{items} items"),
                (false, items) => format!("{items} mục"),
            };
            list(ui, |list| {
                list.check_row(
                    &mut wizard.empty_bin,
                    tr(english, "Làm trống Thùng rác", "Empty the Recycle Bin"),
                    tr(
                        english,
                        "Những thứ bạn đã xóa trước đây trên mọi ổ đĩa sẽ mất hẳn.",
                        "Things you deleted earlier, on every drive, are gone for good.",
                    ),
                    RichText::new(format!("{count}   {}", format_size(bin.bytes))).color(TEXT),
                );
            });
        }
        if wizard.skipped_cloud > 0 {
            let skipped = wizard.skipped_cloud;
            footnote(
                ui,
                &if english {
                    format!("{skipped} cloud-only or system files were left out.")
                } else {
                    format!("Đã bỏ qua {skipped} tệp chỉ có trên cloud hoặc tệp hệ thống.")
                },
            );
        }
    }

    fn wizard_dev(&mut self, ui: &mut egui::Ui) {
        let english = self.english;
        let wizard = &mut self.wizard;
        let mut drives = vec![admin::system_drive().display().to_string()];
        drives.extend(wizard.extra_drives.iter().filter(|(_, chosen)| *chosen).map(|(root, _)| root.display().to_string()));
        let days = wizard.project_age;
        ui.label(
            RichText::new(if english {
                format!("Build folders of projects unchanged for {days}+ days on {}, plus global tool caches.", drives.join(", "))
            } else {
                format!("Thư mục build của dự án không sửa từ {days} ngày trên {}, cùng cache toàn cục của công cụ.", drives.join(", "))
            })
            .color(MUTED),
        );
        risk_sections(ui, english, &mut wizard.dev_groups, &mut wizard.expanded);
        section_header(ui, "Docker");
        match &wizard.docker {
            Some(Ok(usage)) => {
                list(ui, |list| {
                    for (index, task) in DockerTask::ALL.into_iter().enumerate() {
                        let title = RichText::new(task.title(english)).color(if task.risky() { DANGER } else { TEXT });
                        let right = if task.default_selected() {
                            RichText::new("")
                        } else {
                            RichText::new(risk_label(Risk::Warning, english)).small().color(WARNING)
                        };
                        list.check_row(&mut wizard.docker_selected[index], title, "", right).on_hover_text(task.description(english));
                    }
                });
                let summary: Vec<String> = usage
                    .iter()
                    .map(|row| {
                        if english {
                            format!("{} {} ({} reclaimable)", row.kind, row.size, row.reclaimable)
                        } else {
                            format!("{} {} (thu hồi được {})", row.kind, row.size, row.reclaimable)
                        }
                    })
                    .collect();
                footnote(
                    ui,
                    &format!(
                        "{} — {}",
                        summary.join(" • "),
                        tr(
                            english,
                            "dùng docker … prune, nên mọi thứ container còn dùng được giữ lại. Volume có thể chứa dữ liệu không tải lại được.",
                            "uses docker … prune, so anything a container still uses is kept. Volumes can hold data that cannot be downloaded again.",
                        )
                    ),
                );
            }
            Some(Err(DockerError::NotInstalled)) | None => {
                list(ui, |list| {
                    list.row(|ui| {
                        ui.label(
                            RichText::new(tr(english, "Không tìm thấy Docker trên máy này.", "Docker was not found on this PC."))
                                .color(MUTED),
                        )
                    });
                });
            }
            Some(Err(DockerError::Failed(_))) => {
                notice(
                    ui,
                    Tone::Info,
                    tr(
                        english,
                        "Docker chưa chạy. Mở Docker Desktop rồi quét lại nếu muốn dọn Docker.",
                        "Docker is not running. Start Docker Desktop and scan again to clean Docker.",
                    ),
                );
            }
        }
    }

    fn wizard_windows(&mut self, ui: &mut egui::Ui) {
        let english = self.english;
        if !cfg!(windows) {
            notice(ui, Tone::Warning, tr(english, "Chỉ chạy được trên Windows.", "Only works on Windows."));
        }
        let wizard = &mut self.wizard;
        for safe in [true, false] {
            if safe {
                risk_header(ui, SUCCESS, tr(english, "An toàn — đã chọn sẵn", "Safe — chosen for you"), None);
            } else {
                risk_header(ui, WARNING, tr(english, "Nên xem lại — chưa chọn", "Review — not chosen"), None);
            }
            list(ui, |list| {
                for (index, task) in WinTask::ALL.into_iter().enumerate() {
                    if task.default_selected() != safe {
                        continue;
                    }
                    let already_off = wizard.hibernation_off(index, task);
                    let estimate = match wizard.estimates.as_ref().map(|list| list[index]) {
                        None => String::new(),
                        Some(Some(0)) if already_off => tr(english, "đã tắt", "already off").to_string(),
                        Some(Some(0)) => tr(english, "không có", "none").to_string(),
                        Some(Some(bytes)) => {
                            if english {
                                format!("about {}", format_size(bytes))
                            } else {
                                format!("khoảng {}", format_size(bytes))
                            }
                        }
                        Some(None) => task
                            .unknown_size_hint(english)
                            .unwrap_or(tr(english, "đo khi có quyền quản trị", "measured with admin rights"))
                            .to_string(),
                    };
                    let mut chosen = wizard.win_selected[index] && !already_off;
                    let changed = list
                        .check_row_enabled(
                            !already_off,
                            &mut chosen,
                            RichText::new(task.title(english)).color(TEXT),
                            task.description(english),
                            RichText::new(estimate).color(MUTED),
                        )
                        .changed();
                    if changed {
                        wizard.win_selected[index] = chosen;
                        // Choosing one hibernation option clears the other.
                        if chosen {
                            if let Some(other) = task.conflicts_with().and_then(|other| WinTask::ALL.iter().position(|c| *c == other)) {
                                wizard.win_selected[other] = false;
                            }
                        }
                    }
                }
            });
            if !safe {
                footnote(
                    ui,
                    tr(
                        english,
                        "Có thể tắt một tính năng (ngủ đông, Bộ nhớ dự trữ), xóa điểm khôi phục cũ hoặc chạy lâu (DISM, Compact OS). Đọc kỹ mô tả trước khi chọn.",
                        "May turn off a feature (hibernation, Reserved Storage), remove old restore points or run for a long time (DISM, Compact OS). Read each description first.",
                    ),
                );
            }
        }
    }

    // --------------------------------------------------------------- confirm

    fn wizard_confirm(&mut self, ui: &mut egui::Ui) {
        let english = self.english;
        let wizard = &self.wizard;
        let mut rows: Vec<(String, String)> = Vec::new();
        let count_text = |count: usize| match (english, count) {
            (true, 1) => "1 item".to_string(),
            (true, _) => format!("{count} items"),
            (false, _) => format!("{count} mục"),
        };
        let (count, bytes) = chosen_totals(&wizard.temp_groups);
        rows.push((
            tr(english, "Tệp tạm & cache", "Temporary files & caches").into(),
            format!("{} • {}", count_text(count), format_size(bytes)),
        ));
        if wizard.bin_chosen() {
            let bytes = wizard.bin.map_or(0, |bin| bin.bytes);
            rows.push((tr(english, "Làm trống Thùng rác", "Empty the Recycle Bin").into(), format_size(bytes)));
        }
        if wizard.dev {
            let (count, bytes) = chosen_totals(&wizard.dev_groups);
            rows.push((
                tr(english, "Cho lập trình viên", "For developers").into(),
                format!("{} • {}", count_text(count), format_size(bytes)),
            ));
        }
        let docker_tasks = wizard.docker_tasks();
        if !docker_tasks.is_empty() {
            let names: Vec<&str> = docker_tasks.iter().map(|task| task.title(english)).collect();
            rows.push(("Docker".into(), names.join(", ")));
        }
        let windows_tasks = wizard.windows_tasks();
        if !windows_tasks.is_empty() {
            let estimate = wizard.windows_estimate();
            let text = match (english, estimate) {
                (true, 0) => format!("{} tasks", windows_tasks.len()),
                (false, 0) => format!("{} mục", windows_tasks.len()),
                (true, _) => format!("{} tasks • about {}", windows_tasks.len(), format_size(estimate)),
                (false, _) => format!("{} mục • khoảng {}", windows_tasks.len(), format_size(estimate)),
            };
            rows.push((tr(english, "Dọn Windows (quản trị)", "Windows cleanup (admin)").into(), text));
        }
        ui.horizontal(|ui| {
            ui.label(RichText::new(format_size(wizard.chosen_bytes())).size(30.0).strong().color(TEXT));
            ui.label(RichText::new(tr(english, "sẽ được giải phóng (ước tính)", "will be freed (estimate)")).color(MUTED));
        });
        ui.add_space(4.0);
        list(ui, |list| {
            for (label, value) in &rows {
                list.titled_row(RichText::new(label).color(TEXT), "", |ui| ui.label(RichText::new(value).color(MUTED)));
            }
        });
        ui.add_space(12.0);
        notice(
            ui,
            Tone::Warning,
            tr(
                english,
                "Tệp sẽ bị xóa vĩnh viễn, không chuyển vào Thùng rác. Tệp đang được dùng sẽ được bỏ qua — hãy đóng trình duyệt và ứng dụng chat để dọn được nhiều hơn.",
                "Files are deleted permanently, not moved to the Recycle Bin. Files in use are skipped — close browsers and chat apps to free more.",
            ),
        );
        if !windows_tasks.is_empty() {
            ui.add_space(6.0);
            windows_task_warnings(ui, english, &windows_tasks);
        }
    }

    fn start_wizard_clean(&mut self) {
        if !self.idle() {
            return;
        }
        let english = self.english;
        let wizard = &mut self.wizard;
        let temp = chosen_targets(&wizard.temp_groups);
        let dev = if wizard.dev { chosen_targets(&wizard.dev_groups) } else { Vec::new() };
        let bin = wizard.bin_chosen().then(|| wizard.bin.map_or(0, |bin| bin.bytes));
        let docker_tasks = wizard.docker_tasks();
        let windows_tasks = wizard.windows_tasks();
        wizard.free_before = platform::free_space(&admin::system_drive());
        wizard.step = Step::Running;
        self.progress.reset();
        let progress = self.progress.clone();
        self.spawn(Job::Wizard, move || {
            let stage = |vi: &'static str, en: &'static str| {
                if let Ok(mut current) = progress.current.lock() {
                    *current = tr(english, vi, en).to_string();
                }
            };
            stage("Đang xóa tệp tạm và cache…", "Deleting temporary files and caches…");
            let temp = scan::delete_items(temp, false);
            let _ = history::append(&temp.history);
            stage("Đang xóa thư mục build và cache lập trình…", "Deleting build folders and developer caches…");
            let dev = scan::delete_items(dev, false);
            let _ = history::append(&dev.history);
            let bin = bin.map(|bytes| {
                stage("Đang làm trống Thùng rác…", "Emptying the Recycle Bin…");
                (platform::empty_recycle_bin(), bytes)
            });
            let docker = if docker_tasks.is_empty() {
                Vec::new()
            } else {
                stage("Đang dọn Docker…", "Cleaning Docker…");
                let results = docker::clean(&docker_tasks);
                let _ = history::append(&docker_entries(&results));
                results
            };
            let windows = (!windows_tasks.is_empty()).then(|| {
                stage(
                    "Đang dọn Windows với quyền quản trị… (DISM có thể mất nhiều phút)",
                    "Cleaning Windows with administrator rights… (DISM can take several minutes)",
                );
                let result = admin::run_elevated(&windows_tasks);
                if let Ok(results) = &result {
                    let _ = history::append(&windows_entries(results));
                }
                result
            });
            WorkerMsg::WizardDone(Box::new(Outcome { temp, dev, bin, docker, windows }))
        });
    }

    fn wizard_running(&mut self, ui: &mut egui::Ui) {
        let english = self.english;
        card(ui, |ui| {
            ui.horizontal(|ui| {
                ui.spinner();
                let current = self.progress.current.lock().map(|current| current.clone()).unwrap_or_default();
                ui.label(RichText::new(current).strong().color(TEXT));
            });
            ui.label(
                RichText::new(tr(
                    english,
                    "Đừng tắt máy. Nếu Windows hỏi quyền quản trị, hãy chọn \"Có\".",
                    "Keep your PC on. If Windows asks for administrator rights, choose \"Yes\".",
                ))
                .small()
                .color(MUTED),
            );
        });
    }

    pub(super) fn wizard_done(&mut self, outcome: Outcome) {
        self.drives = platform::drives();
        self.history_loaded = false;
        let wizard = &mut self.wizard;
        wizard.free_after = platform::free_space(&admin::system_drive());
        wizard.windows_old = admin::windows_old();
        // Drop what was deleted so a second run does not offer it again.
        let deleted: HashSet<PathBuf> = outcome.temp.deleted.iter().chain(&outcome.dev.deleted).cloned().collect();
        for group in wizard.temp_groups.iter_mut().chain(&mut wizard.dev_groups) {
            group.items.retain(|item| !deleted.contains(&item.path));
        }
        wizard.outcome = Some(outcome);
        wizard.step = Step::Report;
        // The report says it all; no toast on top of it.
        self.set_status(Status::Welcome);
    }

    // ---------------------------------------------------------------- report

    fn wizard_report(&mut self, ui: &mut egui::Ui) {
        let english = self.english;
        if let Some(outcome) = &self.wizard.outcome {
            let wizard = &self.wizard;
            let windows_failed = matches!(outcome.windows, Some(Err(admin::RunError::Failed(_))));
            ui.horizontal(|ui| {
                icon_badge(ui, if outcome.failed() > 0 || windows_failed { Tone::Warning } else { Tone::Success }, 18.0);
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing.y = 0.0;
                    ui.label(
                        RichText::new(if english {
                            format!("{} freed", format_size(outcome.freed()))
                        } else {
                            format!("Đã giải phóng {}", format_size(outcome.freed()))
                        })
                        .size(24.0)
                        .strong()
                        .color(TEXT),
                    );
                    let deleted = outcome.deleted();
                    let mut line = if english {
                        format!("{deleted} files and folders deleted")
                    } else {
                        format!("Đã xóa {deleted} tệp và thư mục")
                    };
                    if let (Some(before), Some(after)) = (wizard.free_before, wizard.free_after) {
                        let drive = admin::system_drive().display().to_string();
                        line += &if english {
                            format!(" • {drive} {} free before, {} now", format_size(before), format_size(after))
                        } else {
                            format!(" • Ổ {drive} trống {} trước, giờ {}", format_size(before), format_size(after))
                        };
                    }
                    ui.label(RichText::new(line).color(MUTED));
                });
            });

            section_header(ui, tr(english, "Chi tiết", "Details"));
            let mut errors: Vec<String> = Vec::new();
            list(ui, |list| {
                let mut row = |label: &str, value: String| {
                    list.titled_row(RichText::new(label).color(TEXT), "", |ui| ui.label(RichText::new(value).color(MUTED)));
                };
                let deleted_text = |report: &DeleteReport| {
                    let count = report.deleted.len();
                    if english {
                        format!("{count} item{} • {}", if count == 1 { "" } else { "s" }, format_size(report.freed))
                    } else {
                        format!("{count} mục • {}", format_size(report.freed))
                    }
                };
                row(tr(english, "Tệp tạm & cache", "Temporary files & caches"), deleted_text(&outcome.temp));
                if wizard.dev {
                    row(tr(english, "Cho lập trình viên", "For developers"), deleted_text(&outcome.dev));
                }
                if let Some((result, _)) = outcome.bin {
                    let value = match result {
                        EmptyOutcome::Emptied => format_size(outcome.bin_freed()),
                        EmptyOutcome::AlreadyEmpty => tr(english, "đã trống", "already empty").into(),
                        EmptyOutcome::Failed(code) => {
                            errors.push(format!("{}: 0x{:08X}", tr(english, "Thùng rác", "Recycle Bin"), code as u32));
                            tr(english, "lỗi", "failed").into()
                        }
                        EmptyOutcome::Unsupported => tr(english, "không hỗ trợ", "not supported").into(),
                    };
                    row(tr(english, "Thùng rác", "Recycle Bin"), value);
                }
                if !outcome.docker.is_empty() {
                    row("Docker", format_size(outcome.docker_freed()));
                    for result in outcome.docker.iter().filter(|result| result.error.is_some()) {
                        errors.push(format!("Docker {}: {}", result.task.title(english), result.error.clone().unwrap_or_default()));
                    }
                }
                let windows = tr(english, "Dọn Windows", "Windows cleanup");
                match &outcome.windows {
                    None => {}
                    Some(Ok(results)) => {
                        row(windows, format_size(outcome.windows_freed()));
                        for result in results.iter().filter(|result| result.error.is_some()) {
                            errors.push(format!("{}: {}", result.task.title(english), result.error.clone().unwrap_or_default()));
                        }
                    }
                    Some(Err(admin::RunError::Cancelled)) => {
                        row(windows, tr(english, "bạn đã từ chối quyền quản trị", "administrator rights were declined").into())
                    }
                    Some(Err(admin::RunError::Failed(error))) => {
                        errors.push(format!("{windows}: {error}"));
                        row(windows, tr(english, "lỗi", "failed").into());
                    }
                }
            });
            let failed = outcome.failed();
            if failed > 0 {
                errors.insert(
                    0,
                    if english {
                        format!("{failed} file{} could not be deleted (in use or access denied). Close the apps using them and run the cleanup again.", if failed == 1 { "" } else { "s" })
                    } else {
                        format!("{failed} tệp không xóa được (đang được dùng hoặc không có quyền). Hãy đóng ứng dụng liên quan rồi dọn lại.")
                    },
                );
            }
            for error in errors {
                ui.add_space(6.0);
                notice(ui, Tone::Warning, error);
            }
        }
        self.more_tools(ui);
    }

    /// Features outside the wizard, offered once it has finished.
    fn more_tools(&mut self, ui: &mut egui::Ui) {
        let english = self.english;
        section_header(ui, tr(english, "Muốn trống thêm?", "Want more space?"));
        let mut go_to = None;
        let mut storage = false;
        list(ui, |list| {
            let links = [
                (
                    Page::Find,
                    tr(english, "Tìm tệp lớn & trùng lặp", "Find large & duplicate files"),
                    tr(
                        english,
                        "Video, ảnh đĩa và bản sao giống hệt nhau trong thư mục bạn chọn.",
                        "Videos, disk images and identical copies in a folder you pick.",
                    ),
                ),
                (
                    Page::Apps,
                    tr(english, "Gỡ ứng dụng chiếm nhiều chỗ", "Uninstall apps that take the most space"),
                    tr(english, "Xếp ứng dụng theo dung lượng.", "Apps sorted by size."),
                ),
                (
                    Page::Compress,
                    tr(english, "Nén thư mục", "Compress folders"),
                    tr(
                        english,
                        "Nén LZX trong suốt: thư mục vẫn dùng bình thường nhưng nhỏ hơn.",
                        "Transparent LZX compression: folders work as before but take less space.",
                    ),
                ),
                (
                    Page::Relocate,
                    tr(english, "Chuyển sang ổ khác & OneDrive", "Move to another drive & OneDrive"),
                    tr(
                        english,
                        "Chuyển Tài liệu, Tải xuống, cache lập trình; giải phóng tệp OneDrive.",
                        "Move Documents, Downloads and developer caches; free up OneDrive files.",
                    ),
                ),
                (
                    Page::Space,
                    tr(english, "Xem thư mục nào lớn nhất", "See which folders are biggest"),
                    tr(english, "Phân tích dung lượng theo thư mục, chỉ đọc.", "Folder-by-folder disk usage, read only."),
                ),
                (
                    Page::Containers,
                    tr(english, "Thu nhỏ ổ đĩa ảo WSL & Docker", "Compact WSL & Docker disks"),
                    tr(
                        english,
                        "Trả lại dung lượng ổ ảo đã phình ra cho Windows.",
                        "Give the space of grown virtual disks back to Windows.",
                    ),
                ),
            ];
            for (page, title, subtitle) in links {
                if list.link_row(title, subtitle) {
                    go_to = Some(page);
                }
            }
            if list.link_row(
                tr(english, "Mở Cài đặt › Lưu trữ của Windows", "Open Windows Settings › Storage"),
                tr(
                    english,
                    "Storage Sense, bản cài Windows cũ, tệp tạm thời của Windows.",
                    "Storage Sense, previous Windows installations, temporary files.",
                ),
            ) {
                storage = true;
            }
        });
        if let Some(page) = go_to {
            self.page = page;
        }
        if storage {
            platform::open_in_explorer("ms-settings:storagesense");
        }
        if let Some(path) = self.wizard.windows_old.clone() {
            ui.add_space(12.0);
            windows_old_card(ui, english, &path);
        }
        ui.add_space(12.0);
        self.pagefile_card(ui);
        ui.add_space(12.0);
        self.protected_card(ui);
    }

    fn protected_card(&mut self, ui: &mut egui::Ui) {
        let english = self.english;
        let idle = self.idle();
        let mut check = false;
        section_header(ui, tr(english, "Windows.old, WinSxS và Installer (chỉ xem)", "Windows.old, WinSxS and Installer (view only)"));
        list(ui, |list| {
            for (name, bytes, present) in &self.protected_sizes {
                let value = if *present { format_size(*bytes) } else { tr(english, "không tồn tại", "not present").to_string() };
                list.titled_row(RichText::new(name.as_str()).color(TEXT), "", |ui| ui.label(RichText::new(value).color(MUTED)));
            }
            list.titled_row(
                RichText::new(tr(english, "Dung lượng thư mục được bảo vệ", "Size of protected folders")).color(TEXT),
                tr(
                    english,
                    "Dữ liệu khôi phục và bảo trì của Windows. Ứng dụng chỉ tính dung lượng, không bao giờ xóa.",
                    "Windows rollback and servicing data. The app only measures it and never deletes it.",
                ),
                |ui| check = ui.add_enabled(idle, secondary_button(tr(english, "Kiểm tra…", "Check…"))).clicked(),
            );
        });
        if check {
            self.dialog = Some(Dialog::ProtectedInspection);
        }
    }
}

pub(super) fn docker_entries(results: &[docker::TaskResult]) -> Vec<history::Entry> {
    results
        .iter()
        .map(|r| history::Entry::now(history::Action::Docker, r.freed, r.task.title(true), r.error.clone().unwrap_or_default()))
        .collect()
}

fn windows_entries(results: &[TaskResult]) -> Vec<history::Entry> {
    results
        .iter()
        .map(|r| history::Entry::now(history::Action::WindowsCleanup, r.freed, r.task.title(true), r.error.clone().unwrap_or_default()))
        .collect()
}
