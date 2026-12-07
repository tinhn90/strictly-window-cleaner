//! Windows cleanup tasks that need administrator rights.
//!
//! The app itself always runs as a normal user. When the user starts these tasks,
//! it launches a second copy of itself through the UAC prompt with
//! `--admin-tasks <ids> --result <file>`. That copy runs only the fixed tasks below,
//! using Windows' own tools from System32 where one exists, writes a result file and exits.

use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
    time::{Duration, SystemTime},
};
use walkdir::WalkDir;

pub const ARG_TASKS: &str = "--admin-tasks";
pub const ARG_RESULT: &str = "--result";
/// Files in C:\Windows\Temp younger than this are left alone.
const WINDOWS_TEMP_MIN_AGE: Duration = Duration::from_secs(7 * 24 * 60 * 60);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WinTask {
    UpdateCache,
    DeliveryOptimization,
    WindowsTemp,
    ErrorReports,
    DriverInstallers,
    ComponentStore,
    Hibernation,
    HibernationReduced,
    RestorePoints,
    ReservedStorage,
    CompactOs,
}

impl WinTask {
    pub const ALL: [WinTask; 11] = [
        WinTask::UpdateCache,
        WinTask::DeliveryOptimization,
        WinTask::WindowsTemp,
        WinTask::ErrorReports,
        WinTask::DriverInstallers,
        WinTask::ComponentStore,
        WinTask::Hibernation,
        WinTask::HibernationReduced,
        WinTask::RestorePoints,
        WinTask::ReservedStorage,
        WinTask::CompactOs,
    ];

    /// Selected when the page opens. Everything that changes how Windows behaves, or
    /// removes something the user may still want, has to be chosen by the user.
    pub fn default_selected(self) -> bool {
        matches!(self, WinTask::UpdateCache | WinTask::DeliveryOptimization | WinTask::WindowsTemp | WinTask::ErrorReports)
    }

    /// Tasks that cannot run together: both change the hibernation file.
    pub fn conflicts_with(self) -> Option<WinTask> {
        match self {
            WinTask::Hibernation => Some(WinTask::HibernationReduced),
            WinTask::HibernationReduced => Some(WinTask::Hibernation),
            _ => None,
        }
    }

    /// What the page shows when the size cannot be measured beforehand.
    pub fn unknown_size_hint(self, english: bool) -> Option<&'static str> {
        let (vi, en) = match self {
            WinTask::ComponentStore => ("Không ước tính trước được", "Not known in advance"),
            WinTask::RestorePoints => ("Tùy số điểm khôi phục", "Depends on your restore points"),
            WinTask::ReservedStorage => ("Thường khoảng 7 GB", "Usually about 7 GB"),
            WinTask::CompactOs => ("Thường 2–5 GB", "Usually 2–5 GB"),
            _ => return None,
        };
        Some(if english { en } else { vi })
    }

    pub fn id(self) -> &'static str {
        match self {
            WinTask::UpdateCache => "wu",
            WinTask::DeliveryOptimization => "do",
            WinTask::WindowsTemp => "temp",
            WinTask::ErrorReports => "wer",
            WinTask::DriverInstallers => "drivers",
            WinTask::ComponentStore => "dism",
            WinTask::Hibernation => "hiber",
            WinTask::HibernationReduced => "hiber-reduced",
            WinTask::RestorePoints => "restore",
            WinTask::ReservedStorage => "reserved",
            WinTask::CompactOs => "compactos",
        }
    }

    pub fn from_id(id: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|task| task.id() == id)
    }

    pub fn title(self, english: bool) -> &'static str {
        let (vi, en) = match self {
            WinTask::UpdateCache => ("Bộ nhớ đệm Windows Update", "Windows Update cache"),
            WinTask::DeliveryOptimization => ("Bộ nhớ đệm Delivery Optimization", "Delivery Optimization cache"),
            WinTask::WindowsTemp => ("Tệp tạm của Windows (cũ hơn 7 ngày)", "Windows temporary files (older than 7 days)"),
            WinTask::ErrorReports => ("Báo cáo lỗi Windows", "Windows error reports"),
            WinTask::ComponentStore => ("Dọn kho thành phần (DISM)", "Component store cleanup (DISM)"),
            WinTask::DriverInstallers => {
                ("Bộ cài driver đã giải nén (C:\\NVIDIA, C:\\AMD)", "Extracted driver installers (C:\\NVIDIA, C:\\AMD)")
            }
            WinTask::Hibernation => ("Tắt ngủ đông (powercfg /h off)", "Turn off hibernation (powercfg /h off)"),
            WinTask::HibernationReduced => {
                ("Thu nhỏ tệp ngủ đông (powercfg /h /type reduced)", "Shrink the hibernation file (powercfg /h /type reduced)")
            }
            WinTask::RestorePoints => ("Giới hạn điểm khôi phục ở 5% ổ đĩa", "Limit restore points to 5% of the drive"),
            WinTask::ReservedStorage => ("Tắt Bộ nhớ dự trữ (Reserved Storage)", "Turn off Reserved Storage"),
            WinTask::CompactOs => ("Nén Windows (Compact OS)", "Compress Windows (Compact OS)"),
        };
        if english {
            en
        } else {
            vi
        }
    }

    pub fn description(self, english: bool) -> &'static str {
        let (vi, en) = match self {
            WinTask::UpdateCache => (
                "Bản cập nhật đã tải về và đã cài xong. Windows tạm dừng dịch vụ Windows Update trong lúc dọn rồi bật lại.",
                "Update files that were already downloaded and installed. Windows Update is paused while cleaning, then restarted.",
            ),
            WinTask::DeliveryOptimization => (
                "Bản cập nhật được giữ lại để chia sẻ với máy khác. Dọn bằng lệnh chính thức Delete-DeliveryOptimizationCache.",
                "Updates kept for sharing with other PCs. Cleaned with the official Delete-DeliveryOptimizationCache command.",
            ),
            WinTask::WindowsTemp => (
                "Tệp tạm trong C:\\Windows\\Temp mà các trình cài đặt để lại. Chỉ xóa tệp không thay đổi trong 7 ngày.",
                "Temporary files installers leave in C:\\Windows\\Temp. Only files unchanged for 7 days are removed.",
            ),
            WinTask::ErrorReports => (
                "Báo cáo sự cố đã lưu hoặc đang chờ gửi cho Microsoft.",
                "Crash reports that were archived or are waiting to be sent to Microsoft.",
            ),
            WinTask::ComponentStore => (
                "Gỡ các phiên bản cũ của thành phần Windows đã được thay thế, bằng công cụ DISM của Windows. Có thể mất 5–20 phút. Sau khi dọn sẽ không gỡ được các bản cập nhật đã cài.",
                "Removes superseded versions of Windows components with Windows' DISM tool. Can take 5–20 minutes. Installed updates can no longer be uninstalled afterwards.",
            ),
            WinTask::Hibernation => (
                "Xóa tệp hiberfil.sys (thường bằng 40–75% dung lượng RAM). Đồng thời tắt Ngủ đông và Khởi động nhanh (Fast Startup): máy bật từ trạng thái tắt sẽ chậm hơn vài giây, laptop không tự ngủ đông khi gần hết pin. Bật lại bất cứ lúc nào bằng lệnh powercfg /h on (quyền quản trị).",
                "Deletes hiberfil.sys (usually 40–75% of your RAM size). Also turns off Hibernate and Fast Startup: starting from shutdown takes a few seconds longer, and laptops no longer hibernate when the battery runs low. Turn it back on any time with powercfg /h on (as administrator).",
            ),
            WinTask::DriverInstallers => (
                "Thư mục mà trình cài driver NVIDIA và AMD giải nén ra rồi để lại. Driver đã cài không bị ảnh hưởng; trình cài sẽ giải nén lại khi bạn cập nhật driver. Không đụng tới C:\\Intel.",
                "Folders the NVIDIA and AMD driver installers extract and leave behind. Installed drivers are not affected; the installer extracts them again on the next update. C:\\Intel is left alone.",
            ),
            WinTask::HibernationReduced => (
                "Giữ Khởi động nhanh (Fast Startup) nhưng tắt Ngủ đông, nên hiberfil.sys chỉ còn khoảng 20% RAM thay vì 40%+. Ước tính bên phải là khoảng một nửa tệp hiện tại. Không chọn cùng lúc với \"Tắt ngủ đông\". Hoàn tác bằng powercfg /h /type full.",
                "Keeps Fast Startup but turns off Hibernate, so hiberfil.sys shrinks to about 20% of RAM instead of 40% or more. The estimate is about half of the current file. Cannot be combined with \"Turn off hibernation\". Undo with powercfg /h /type full.",
            ),
            WinTask::RestorePoints => (
                "Đặt giới hạn dung lượng cho Bảo vệ hệ thống (vssadmin resize shadowstorage /maxsize=5%). Nếu điểm khôi phục đang dùng nhiều hơn, Windows sẽ xóa các điểm CŨ NHẤT. Điểm khôi phục mới vẫn được tạo bình thường.",
                "Sets a size limit for System Protection (vssadmin resize shadowstorage /maxsize=5%). If restore points use more than that, Windows deletes the OLDEST ones. New restore points are still created as usual.",
            ),
            WinTask::ReservedStorage => (
                "Windows giữ khoảng 7 GB để cài bản cập nhật. Tắt bằng DISM /Set-ReservedStorageState. Nếu đang có bản cập nhật chờ cài, dung lượng chỉ được trả lại sau lần cập nhật tới. Khi ổ đầy, cập nhật có thể thất bại; bật lại bằng /State:Enabled.",
                "Windows keeps about 7 GB for installing updates. Turned off with DISM /Set-ReservedStorageState. If an update is pending, the space comes back only after the next update. When the drive is full, updates may fail; turn it back on with /State:Enabled.",
            ),
            WinTask::CompactOs => (
                "Nén tệp hệ thống Windows và ứng dụng có sẵn (compact /compactos:always). Có thể mất 10–30 phút. Máy rất yếu có thể chậm đi chút ít. Hoàn tác bằng compact /compactos:never.",
                "Compresses Windows system files and built-in apps (compact /compactos:always). Can take 10–30 minutes. Very slow PCs may become slightly slower. Undo with compact /compactos:never.",
            ),
        };
        if english {
            en
        } else {
            vi
        }
    }

    /// Folders this task empties, used to estimate the space it frees.
    pub fn folders(self) -> Vec<PathBuf> {
        let windows = system_root();
        let program_data = std::env::var_os("ProgramData").map(PathBuf::from).unwrap_or_else(|| PathBuf::from(r"C:\ProgramData"));
        match self {
            WinTask::UpdateCache => vec![windows.join(r"SoftwareDistribution\Download")],
            WinTask::DeliveryOptimization => {
                vec![windows.join(r"ServiceProfiles\NetworkService\AppData\Local\Microsoft\Windows\DeliveryOptimization\Cache")]
            }
            WinTask::WindowsTemp => vec![windows.join("Temp")],
            WinTask::ErrorReports => {
                let wer = program_data.join(r"Microsoft\Windows\WER");
                vec![wer.join("ReportArchive"), wer.join("ReportQueue")]
            }
            WinTask::DriverInstallers => vec![system_drive().join("NVIDIA"), system_drive().join("AMD")],
            WinTask::ComponentStore
            | WinTask::Hibernation
            | WinTask::HibernationReduced
            | WinTask::RestorePoints
            | WinTask::ReservedStorage
            | WinTask::CompactOs => Vec::new(),
        }
    }
}

fn system_root() -> PathBuf {
    std::env::var_os("SystemRoot").map(PathBuf::from).unwrap_or_else(|| PathBuf::from(r"C:\Windows"))
}

/// The root of the drive Windows is installed on, such as `C:\`.
pub fn system_drive() -> PathBuf {
    std::env::var_os("SystemDrive")
        .map(|drive| PathBuf::from(format!("{}\\", drive.to_string_lossy())))
        .or_else(|| system_root().ancestors().last().map(Path::to_path_buf))
        .unwrap_or_else(|| PathBuf::from("C:\\"))
}

/// The hibernation file on the system drive. It exists only while hibernation is on.
pub fn hiberfil() -> PathBuf {
    system_drive().join("hiberfil.sys")
}

/// The page file on the system drive. Normal users can read its size.
pub fn pagefile_size() -> Option<u64> {
    fs::metadata(system_drive().join("pagefile.sys")).ok().map(|meta| meta.len())
}

/// `C:` for `vssadmin`, which wants a drive letter without a backslash.
fn system_drive_letter() -> String {
    system_drive().to_string_lossy().trim_end_matches(['\\', '/']).to_string()
}

/// Runs a Windows tool and reports how much free space the system drive gained.
fn free_space_gain(program: &Path, args: &[&str], result: &mut TaskResult) {
    let drive = system_drive();
    let before = crate::platform::free_space(&drive).unwrap_or(0);
    if let Err(error) = run_hidden(program, args) {
        result.error = Some(error);
    }
    let after = crate::platform::free_space(&drive).unwrap_or(0);
    result.freed = after.saturating_sub(before);
}

fn hiberfil_size() -> u64 {
    // Reading the size works for normal users even though the file itself is locked.
    fs::metadata(hiberfil()).map(|meta| meta.len()).unwrap_or(0)
}

pub(crate) fn system32(tool: &str) -> PathBuf {
    system_root().join("System32").join(tool)
}

/// Estimated size before running. `None` when the folder cannot be read without
/// administrator rights or the task size is unknown (DISM).
pub fn estimate(task: WinTask) -> Option<u64> {
    match task {
        // 0 means hibernation is already off.
        WinTask::Hibernation => return Some(hiberfil_size()),
        // A reduced file is about half the size of a full one.
        WinTask::HibernationReduced => return Some(hiberfil_size() / 2),
        _ => {}
    }
    let folders = task.folders();
    if folders.is_empty() {
        return None;
    }
    let mut total = 0;
    for folder in folders {
        if !folder.exists() {
            continue;
        }
        fs::read_dir(&folder).ok()?;
        total += WalkDir::new(&folder)
            .follow_links(false)
            .into_iter()
            .filter_map(Result::ok)
            .filter(|entry| entry.file_type().is_file())
            .filter_map(|entry| entry.metadata().ok())
            .map(|meta| meta.len())
            .sum::<u64>();
    }
    Some(total)
}

/// Size of an old Windows installation (C:\Windows.old), if present.
/// It is removed through Windows Settings, not by this app.
pub fn windows_old() -> Option<PathBuf> {
    let drive = system_root().ancestors().last().map(Path::to_path_buf)?;
    let path = drive.join("Windows.old");
    path.is_dir().then_some(path)
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TaskResult {
    pub task: WinTask,
    pub freed: u64,
    pub failed: u64,
    pub error: Option<String>,
}

/// Deletes the files inside `root` (not `root` itself) and then any folders left
/// empty. Links and junctions are never followed. Returns (bytes freed, files failed).
pub fn clear_folder_contents(root: &Path, min_age: Option<Duration>) -> (u64, u64) {
    let (mut freed, mut failed) = (0, 0);
    if !root.is_dir() {
        return (0, 0);
    }
    let cutoff = min_age.and_then(|age| SystemTime::now().checked_sub(age));
    // These folders are writable by normal users, so a folder could be swapped for a
    // junction while we run as administrator. Re-resolve each path and skip anything
    // that no longer lies inside the real root.
    let Ok(real_root) = fs::canonicalize(root) else { return (0, 0) };
    let inside_root =
        |path: &Path| path.parent().and_then(|parent| fs::canonicalize(parent).ok()).is_some_and(|parent| parent.starts_with(&real_root));
    for entry in WalkDir::new(root).follow_links(false).min_depth(1).contents_first(true).into_iter().filter_map(Result::ok) {
        let kind = entry.file_type();
        if !inside_root(entry.path()) {
            failed += u64::from(kind.is_file());
            continue;
        }
        if kind.is_dir() {
            let _ = fs::remove_dir(entry.path());
            continue;
        }
        let Ok(meta) = entry.metadata() else { continue };
        if let Some(cutoff) = cutoff {
            if meta.modified().map_or(true, |modified| modified > cutoff) {
                continue;
            }
        }
        if kind.is_symlink() {
            // Remove the link itself, never its target.
            let _ = fs::remove_file(entry.path()).or_else(|_| fs::remove_dir(entry.path()));
            continue;
        }
        match fs::remove_file(entry.path()) {
            Ok(()) => freed += meta.len(),
            Err(_) => failed += 1,
        }
    }
    (freed, failed)
}

#[cfg(windows)]
pub(crate) fn run_hidden(program: &Path, args: &[&str]) -> Result<(), String> {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let status = Command::new(program).args(args).creation_flags(CREATE_NO_WINDOW).status().map_err(|error| error.to_string())?;
    if status.success() {
        Ok(())
    } else {
        Err(format!("{} exited with {}", program.display(), status.code().unwrap_or(-1)))
    }
}

#[cfg(not(windows))]
pub(crate) fn run_hidden(program: &Path, args: &[&str]) -> Result<(), String> {
    let status = Command::new(program).args(args).status().map_err(|error| error.to_string())?;
    status.success().then_some(()).ok_or_else(|| format!("{} failed", program.display()))
}

/// Runs one task. Called only in the elevated copy of the app.
fn run_task(task: WinTask) -> TaskResult {
    let mut result = TaskResult { task, freed: 0, failed: 0, error: None };
    match task {
        WinTask::UpdateCache => {
            let net = system32("net.exe");
            // Stop Windows Update and BITS so no download is in progress, then start them again.
            let stopped: Vec<&str> =
                ["wuauserv", "bits"].into_iter().filter(|service| run_hidden(&net, &["stop", service]).is_ok()).collect();
            for folder in task.folders() {
                let (freed, failed) = clear_folder_contents(&folder, None);
                result.freed += freed;
                result.failed += failed;
            }
            for service in stopped.into_iter().rev() {
                let _ = run_hidden(&net, &["start", service]);
            }
        }
        WinTask::DeliveryOptimization => {
            let before = estimate(task).unwrap_or(0);
            let powershell = system32(r"WindowsPowerShell\v1.0\powershell.exe");
            if let Err(error) =
                run_hidden(&powershell, &["-NoProfile", "-NonInteractive", "-Command", "Delete-DeliveryOptimizationCache -Force"])
            {
                result.error = Some(error);
            }
            result.freed = before.saturating_sub(estimate(task).unwrap_or(0));
        }
        WinTask::WindowsTemp => {
            for folder in task.folders() {
                let (freed, failed) = clear_folder_contents(&folder, Some(WINDOWS_TEMP_MIN_AGE));
                result.freed += freed;
                result.failed += failed;
            }
        }
        WinTask::ErrorReports => {
            for folder in task.folders() {
                let (freed, failed) = clear_folder_contents(&folder, None);
                result.freed += freed;
                result.failed += failed;
            }
        }
        WinTask::Hibernation => {
            let before = hiberfil_size();
            if let Err(error) = run_hidden(&system32("powercfg.exe"), &["/hibernate", "off"]) {
                result.error = Some(error);
            }
            result.freed = before.saturating_sub(hiberfil_size());
        }
        WinTask::HibernationReduced => {
            let before = hiberfil_size();
            if let Err(error) = run_hidden(&system32("powercfg.exe"), &["/hibernate", "/type", "reduced"]) {
                result.error = Some(error);
            }
            result.freed = before.saturating_sub(hiberfil_size());
        }
        WinTask::DriverInstallers => {
            for folder in task.folders() {
                let (freed, failed) = clear_folder_contents(&folder, None);
                result.freed += freed;
                result.failed += failed;
                // The folder itself goes too once it is empty; a link is never followed.
                if fs::symlink_metadata(&folder).is_ok_and(|meta| meta.is_dir()) {
                    let _ = fs::remove_dir(&folder);
                }
            }
        }
        WinTask::ComponentStore => {
            free_space_gain(&system32("Dism.exe"), &["/Online", "/Cleanup-Image", "/StartComponentCleanup", "/Quiet"], &mut result);
        }
        WinTask::RestorePoints => {
            let drive = system_drive_letter();
            let (for_arg, on_arg) = (format!("/For={drive}"), format!("/On={drive}"));
            free_space_gain(&system32("vssadmin.exe"), &["Resize", "ShadowStorage", &for_arg, &on_arg, "/MaxSize=5%"], &mut result);
        }
        WinTask::ReservedStorage => {
            free_space_gain(&system32("Dism.exe"), &["/Online", "/Set-ReservedStorageState", "/State:Disabled", "/Quiet"], &mut result);
        }
        WinTask::CompactOs => {
            free_space_gain(&system32("compact.exe"), &["/CompactOS:always"], &mut result);
        }
    }
    result
}

fn encode(results: &[TaskResult]) -> String {
    results
        .iter()
        .map(|r| format!("{}\t{}\t{}\t{}\n", r.task.id(), r.freed, r.failed, r.error.as_deref().unwrap_or("").replace(['\t', '\n'], " ")))
        .collect()
}

fn decode(text: &str) -> Vec<TaskResult> {
    text.lines()
        .filter_map(|line| {
            let mut parts = line.splitn(4, '\t');
            let task = WinTask::from_id(parts.next()?)?;
            let freed = parts.next()?.parse().ok()?;
            let failed = parts.next()?.parse().ok()?;
            let error = parts.next().map(str::trim).filter(|text| !text.is_empty()).map(str::to_string);
            Some(TaskResult { task, freed, failed, error })
        })
        .collect()
}

/// Opens the brand-new result file named after `--result`. Only a new file with the
/// expected name is accepted, so the elevated copy can never be pointed at an existing
/// file (or a link to one) and overwrite it.
pub(crate) fn open_result_file(args: &[String]) -> Result<fs::File, i32> {
    let result_path = args.iter().position(|arg| arg == ARG_RESULT).and_then(|i| args.get(i + 1)).map(PathBuf::from).ok_or(3)?;
    let expected_name =
        result_path.file_name().and_then(|name| name.to_str()).is_some_and(|name| name.starts_with("swc-admin-") && name.ends_with(".txt"));
    if !expected_name {
        return Err(3);
    }
    fs::OpenOptions::new().write(true).create_new(true).open(&result_path).map_err(|_| 3)
}

pub(crate) fn write_result(mut file: fs::File, text: &str) -> i32 {
    if std::io::Write::write_all(&mut file, text.as_bytes()).is_ok() {
        0
    } else {
        2
    }
}

/// Entry point of the elevated copy. Returns `None` when the arguments are not an
/// admin request, so `main` starts the normal window instead.
pub fn run_from_args(args: &[String]) -> Option<i32> {
    let position = args.iter().position(|arg| arg == ARG_TASKS)?;
    let mut tasks: Vec<WinTask> = args.get(position + 1)?.split(',').filter_map(WinTask::from_id).collect();
    // Never run two tasks that undo each other, whatever the command line says.
    if tasks.contains(&WinTask::Hibernation) {
        tasks.retain(|task| *task != WinTask::HibernationReduced);
    }
    let file = match open_result_file(args) {
        Ok(file) => file,
        Err(code) => return Some(code),
    };
    let results: Vec<TaskResult> = tasks.into_iter().map(run_task).collect();
    Some(write_result(file, &encode(&results)))
}

#[derive(Debug)]
pub enum RunError {
    Cancelled,
    Failed(String),
}

/// Starts an elevated copy of the app with `arguments` plus a fresh result file,
/// waits for it, and returns what it wrote.
pub(crate) fn launch_elevated(arguments: &str) -> Result<String, RunError> {
    let stamp = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0);
    let result_path = std::env::temp_dir().join(format!("swc-admin-{}-{stamp}.txt", std::process::id()));
    let arguments = format!("{arguments} {ARG_RESULT} \"{}\"", result_path.display());
    match crate::platform::run_self_as_admin(&arguments) {
        Err(crate::platform::RunAsError::Cancelled) => Err(RunError::Cancelled),
        Err(crate::platform::RunAsError::Failed(code)) => Err(RunError::Failed(format!("0x{:08X}", code as u32))),
        Ok(_) => {
            let text = fs::read_to_string(&result_path).map_err(|error| RunError::Failed(error.to_string()))?;
            let _ = fs::remove_file(&result_path);
            Ok(text)
        }
    }
}

/// Runs the tasks in an elevated copy of the app and waits for the results.
pub fn run_elevated(tasks: &[WinTask]) -> Result<Vec<TaskResult>, RunError> {
    let ids: Vec<&str> = tasks.iter().map(|task| task.id()).collect();
    launch_elevated(&format!("{ARG_TASKS} {}", ids.join(","))).map(|text| decode(&text))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn task_ids_round_trip() {
        for task in WinTask::ALL {
            assert_eq!(WinTask::from_id(task.id()), Some(task));
        }
        assert_eq!(WinTask::from_id("format-c"), None);
    }

    #[test]
    fn results_round_trip() {
        let results = vec![
            TaskResult { task: WinTask::UpdateCache, freed: 1234, failed: 2, error: None },
            TaskResult { task: WinTask::ComponentStore, freed: 0, failed: 0, error: Some("Dism.exe exited\twith 5".into()) },
        ];
        let decoded = decode(&encode(&results));
        assert_eq!(decoded[0], results[0]);
        assert_eq!(decoded[1].error.as_deref(), Some("Dism.exe exited with 5"));
    }

    #[test]
    fn admin_args_are_parsed_and_unknown_tasks_ignored() {
        let dir = std::env::temp_dir().join(format!("swc-admin-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let result = dir.join("swc-admin-test.txt");
        // Only unknown ids: nothing runs, an empty result is written.
        let args: Vec<String> =
            ["app.exe", ARG_TASKS, "bogus,rm-rf", ARG_RESULT, result.to_str().unwrap()].iter().map(|s| s.to_string()).collect();
        assert_eq!(run_from_args(&args), Some(0));
        assert_eq!(fs::read_to_string(&result).unwrap(), "");
        assert_eq!(run_from_args(&["app.exe".to_string()]), None);
        // An existing file is never overwritten.
        assert_eq!(run_from_args(&args), Some(3));
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn clears_contents_but_keeps_root_and_young_files() {
        let root = std::env::temp_dir().join(format!("swc-clear-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(root.join("nested/deep")).unwrap();
        fs::write(root.join("nested/deep/a.log"), vec![0u8; 50]).unwrap();
        fs::write(root.join("b.log"), vec![0u8; 25]).unwrap();
        let (freed, failed) = clear_folder_contents(&root, Some(Duration::from_secs(3600)));
        assert_eq!((freed, failed), (0, 0));
        assert!(root.join("b.log").exists());
        let (freed, failed) = clear_folder_contents(&root, None);
        assert_eq!((freed, failed), (75, 0));
        assert!(root.exists());
        assert!(!root.join("nested").exists());
        fs::remove_dir_all(root).unwrap();
    }
}
