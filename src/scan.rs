//! Scanning and deletion logic. Nothing in this module touches the UI.

use crate::platform;
use std::{
    collections::HashSet,
    fs,
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, AtomicU64, Ordering},
        Mutex,
    },
    time::{Duration, SystemTime},
};
use walkdir::WalkDir;

const DAY: Duration = Duration::from_secs(24 * 60 * 60);
/// Crash dumps are only offered once they are this old.
pub const CRASH_DUMP_MIN_AGE_DAYS: u64 = 30;

/// How carefully an item should be reviewed before deletion.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Risk {
    /// Recognized, regenerable cache.
    Normal,
    /// Temporary file or diagnostic data: usually safe, but worth a look.
    Warning,
    /// User file found by the large-file search: may be personal data.
    Dangerous,
}

/// Where an item came from. Labels are localized when drawn, so switching
/// language after a scan updates every row.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Category {
    Temp,
    Chrome,
    Edge,
    Brave,
    Vivaldi,
    Opera,
    OperaGx,
    Firefox,
    Discord,
    Slack,
    Teams,
    VsCode,
    Npm,
    Yarn,
    Pip,
    NuGet,
    CrashDump,
    ThumbnailCache,
    DirectXShader,
    NvidiaShader,
    AmdShader,
    AppLog,
    LargeFile,
}

impl Category {
    pub fn risk(self) -> Risk {
        match self {
            Category::Temp | Category::CrashDump | Category::AppLog => Risk::Warning,
            Category::LargeFile => Risk::Dangerous,
            _ => Risk::Normal,
        }
    }

    pub fn label(self, english: bool) -> &'static str {
        let (vi, en) = match self {
            Category::Temp => ("Tệp tạm", "Temporary files"),
            Category::Chrome => ("Cache Chrome", "Chrome cache"),
            Category::Edge => ("Cache Edge", "Edge cache"),
            Category::Brave => ("Cache Brave", "Brave cache"),
            Category::Vivaldi => ("Cache Vivaldi", "Vivaldi cache"),
            Category::Opera => ("Cache Opera", "Opera cache"),
            Category::OperaGx => ("Cache Opera GX", "Opera GX cache"),
            Category::Firefox => ("Cache Firefox", "Firefox cache"),
            Category::Discord => ("Cache Discord", "Discord cache"),
            Category::Slack => ("Cache Slack", "Slack cache"),
            Category::Teams => ("Cache Teams", "Teams cache"),
            Category::VsCode => ("Cache VS Code", "VS Code cache"),
            Category::Npm => ("Cache npm", "npm cache"),
            Category::Yarn => ("Cache Yarn", "Yarn cache"),
            Category::Pip => ("Cache Python pip", "Python pip cache"),
            Category::NuGet => ("Cache HTTP NuGet (.NET)", ".NET NuGet HTTP cache"),
            Category::CrashDump => ("Tệp dump ứng dụng cũ", "Old app crash dump"),
            Category::ThumbnailCache => ("Cache ảnh thu nhỏ Windows", "Windows thumbnail cache"),
            Category::DirectXShader => ("Cache shader DirectX", "DirectX shader cache"),
            Category::NvidiaShader => ("Cache shader NVIDIA", "NVIDIA shader cache"),
            Category::AmdShader => ("Cache shader AMD", "AMD shader cache"),
            Category::AppLog => ("Log ứng dụng cũ", "Old user app log"),
            Category::LargeFile => ("Tệp lớn", "Large file"),
        };
        if english {
            en
        } else {
            vi
        }
    }
}

#[derive(Clone, Debug)]
pub struct Item {
    pub path: PathBuf,
    /// Lower-cased path, kept for fast searching in the results table.
    pub path_lower: String,
    pub size: u64,
    pub category: Category,
    pub selected: bool,
}

impl Item {
    pub fn new(path: PathBuf, size: u64, category: Category) -> Self {
        let path_lower = path.to_string_lossy().to_lowercase();
        Self { path, path_lower, size, category, selected: false }
    }

    pub fn risk(&self) -> Risk {
        self.category.risk()
    }
}

/// What the user asked to scan.
#[derive(Clone, Debug)]
pub enum ScanRequest {
    Cleanup {
        app_caches: bool,
        dev_caches: bool,
        old_dumps: bool,
        thumbnail_cache: bool,
        shader_cache: bool,
        app_logs: bool,
        /// Only offer TEMP files not modified for at least this many days.
        temp_min_age_days: u64,
    },
    LargeFiles {
        folder: PathBuf,
        min_size: u64,
    },
}

/// Live counters shared with the UI while a scan runs.
#[derive(Default)]
pub struct Progress {
    pub files: AtomicU64,
    pub bytes: AtomicU64,
    pub current: Mutex<String>,
    pub cancel: AtomicBool,
}

impl Progress {
    pub fn reset(&self) {
        self.files.store(0, Ordering::Relaxed);
        self.bytes.store(0, Ordering::Relaxed);
        self.cancel.store(false, Ordering::Relaxed);
        if let Ok(mut current) = self.current.lock() {
            current.clear();
        }
    }

    pub fn cancelled(&self) -> bool {
        self.cancel.load(Ordering::Relaxed)
    }

    fn set_current(&self, path: &Path) {
        if let Ok(mut current) = self.current.lock() {
            *current = path.display().to_string();
        }
    }
}

pub struct ScanResult {
    pub items: Vec<Item>,
    pub cancelled: bool,
    /// Cloud-only (OneDrive Files On-Demand) and system-attribute files that were left out.
    pub skipped_cloud: u64,
}

/// Filters applied to each file found under a root.
#[derive(Clone, Copy, Default)]
struct Filter {
    min_size: u64,
    min_age: Option<Duration>,
}

fn env_path(name: &str) -> Option<PathBuf> {
    std::env::var_os(name).filter(|value| !value.is_empty()).map(PathBuf::from)
}

pub fn temp_dir() -> Option<PathBuf> {
    env_path("TEMP").or_else(|| env_path("TMP"))
}

const CHROMIUM_CACHES: [&str; 3] = ["Cache", "Code Cache", "GPUCache"];

pub fn browser_cache_dirs() -> Vec<(PathBuf, Category)> {
    let mut dirs = Vec::new();
    let local = env_path("LOCALAPPDATA");
    let roaming = env_path("APPDATA");
    if let Some(local) = &local {
        for (relative, category) in [
            ("Google/Chrome/User Data", Category::Chrome),
            ("Microsoft/Edge/User Data", Category::Edge),
            ("BraveSoftware/Brave-Browser/User Data", Category::Brave),
            ("Vivaldi/User Data", Category::Vivaldi),
        ] {
            let Ok(profiles) = fs::read_dir(local.join(relative)) else { continue };
            for profile in profiles.flatten() {
                let Ok(kind) = profile.file_type() else { continue };
                let name = profile.file_name().to_string_lossy().to_ascii_lowercase();
                if !kind.is_dir() || !(name == "default" || name.starts_with("profile ")) {
                    continue;
                }
                for cache in CHROMIUM_CACHES {
                    dirs.push((profile.path().join(cache), category));
                }
            }
        }
    }
    // Firefox keeps profile metadata under Roaming, but its cache itself is under Local.
    if let (Some(local), Some(roaming)) = (&local, &roaming) {
        if let Ok(entries) = fs::read_dir(roaming.join("Mozilla/Firefox/Profiles")) {
            for entry in entries.flatten() {
                if entry.file_type().is_ok_and(|kind| kind.is_dir()) {
                    let cache = local.join("Mozilla/Firefox/Profiles").join(entry.file_name());
                    dirs.push((cache.join("cache2"), Category::Firefox));
                    dirs.push((cache.join("startupCache"), Category::Firefox));
                }
            }
        }
    }
    // Opera has moved its caches between Roaming and Local over the years, and newer
    // builds add a "Default" profile folder. Check every known layout; missing folders
    // are skipped and duplicates are removed after the scan.
    for (relative, category) in [("Opera Software/Opera Stable", Category::Opera), ("Opera Software/Opera GX Stable", Category::OperaGx)] {
        for base in [&roaming, &local].into_iter().flatten() {
            for profile in [base.join(relative), base.join(relative).join("Default")] {
                for cache in CHROMIUM_CACHES {
                    dirs.push((profile.join(cache), category));
                }
            }
        }
    }
    dirs
}

pub fn app_cache_dirs() -> Vec<(PathBuf, Category)> {
    let mut dirs = Vec::new();
    // Limit this list to clearly disposable web/render caches inside user profiles.
    if let Some(roaming) = env_path("APPDATA") {
        for (app, category) in
            [("Discord", Category::Discord), ("Slack", Category::Slack), ("Microsoft/Teams", Category::Teams), ("Code", Category::VsCode)]
        {
            for cache in ["Cache", "Code Cache", "GPUCache", "DawnCache", "CachedData"] {
                dirs.push((roaming.join(app).join(cache), category));
            }
        }
    }
    // New Teams keeps its cache in a per-user package folder. Only the known WebView
    // cache subdirectories are scanned, never the whole package data.
    if let Some(local) = env_path("LOCALAPPDATA") {
        if let Ok(entries) = fs::read_dir(local.join("Packages")) {
            for entry in entries.flatten() {
                if !entry.file_name().to_string_lossy().to_ascii_lowercase().starts_with("msteams_") {
                    continue;
                }
                let webview = entry.path().join("LocalCache/Microsoft/MSTeams/EBWebView/Default");
                for cache in CHROMIUM_CACHES {
                    dirs.push((webview.join(cache), Category::Teams));
                }
            }
        }
    }
    dirs
}

pub fn developer_cache_dirs() -> Vec<(PathBuf, Category)> {
    let mut dirs = Vec::new();
    let local = env_path("LOCALAPPDATA");
    let roaming = env_path("APPDATA");
    for (base, relative, category) in [
        (&local, "npm-cache", Category::Npm),
        (&roaming, "npm-cache", Category::Npm),
        (&local, "Yarn/Cache", Category::Yarn),
        (&local, "pip/Cache", Category::Pip),
        (&local, "NuGet/v3-cache", Category::NuGet),
    ] {
        if let Some(base) = base {
            dirs.push((base.join(relative), category));
        }
    }
    if let Some(profile) = env_path("USERPROFILE") {
        dirs.push((profile.join(".cache/pip"), Category::Pip));
    }
    dirs
}

pub fn shader_cache_dirs() -> Vec<(PathBuf, Category)> {
    let Some(local) = env_path("LOCALAPPDATA") else { return Vec::new() };
    [
        ("D3DSCache", Category::DirectXShader),
        ("NVIDIA/GLCache", Category::NvidiaShader),
        ("NVIDIA/DXCache", Category::NvidiaShader),
        ("AMD/DxCache", Category::AmdShader),
    ]
    .into_iter()
    .map(|(relative, category)| (local.join(relative), category))
    .collect()
}

fn thumbnail_cache_files(progress: &Progress, out: &mut Vec<Item>, skipped: &mut u64) {
    let Some(root) = env_path("LOCALAPPDATA").map(|local| local.join("Microsoft/Windows/Explorer")) else { return };
    let Ok(entries) = fs::read_dir(&root) else { return };
    progress.set_current(&root);
    for entry in entries.flatten() {
        if progress.cancelled() {
            break;
        }
        let path = entry.path();
        let name = path.file_name().unwrap_or_default().to_string_lossy().to_ascii_lowercase();
        if !(name.starts_with("thumbcache_") || name.starts_with("iconcache_"))
            || !path.extension().is_some_and(|ext| ext.eq_ignore_ascii_case("db"))
        {
            continue;
        }
        let Ok(meta) = fs::symlink_metadata(&path) else { continue };
        if !meta.is_file() || meta.file_type().is_symlink() || platform::is_cloud_or_system_file(&meta) {
            *skipped += 1;
            continue;
        }
        progress.files.fetch_add(1, Ordering::Relaxed);
        progress.bytes.fetch_add(meta.len(), Ordering::Relaxed);
        out.push(Item::new(path, meta.len(), Category::ThumbnailCache));
    }
}

fn old_user_app_logs(progress: &Progress, out: &mut Vec<Item>, skipped: &mut u64) {
    let Some(roaming) = env_path("APPDATA") else { return };
    let roots = ["Discord/logs", "Slack/logs", "Code/logs", "Microsoft/Teams/logs"];
    let min_age = Some(DAY * 30);
    let now = SystemTime::now();
    for relative in roots {
        let root = roaming.join(relative);
        if !root.is_dir() {
            continue;
        }
        progress.set_current(&root);
        for entry in WalkDir::new(root).follow_links(false).into_iter().filter_map(Result::ok) {
            if progress.cancelled() {
                break;
            }
            if !entry.file_type().is_file() || !entry.path().extension().is_some_and(|ext| ext.eq_ignore_ascii_case("log")) {
                continue;
            }
            let Ok(meta) = fs::symlink_metadata(entry.path()) else { continue };
            if meta.file_type().is_symlink() || !old_enough(&meta, min_age, now) {
                continue;
            }
            if platform::is_cloud_or_system_file(&meta) {
                *skipped += 1;
                continue;
            }
            progress.files.fetch_add(1, Ordering::Relaxed);
            progress.bytes.fetch_add(meta.len(), Ordering::Relaxed);
            out.push(Item::new(entry.into_path(), meta.len(), Category::AppLog));
        }
    }
}

/// Computes folder totals for an informational, read-only system storage view.
pub fn protected_folder_sizes() -> Vec<(String, u64, bool)> {
    let Some(windows) = env_path("WINDIR").or_else(|| env_path("SystemRoot")) else { return Vec::new() };
    let old_windows = windows.parent().unwrap_or(&windows).join("Windows.old");
    [("Windows.old", old_windows), ("WinSxS", windows.join("WinSxS")), ("Installer", windows.join("Installer"))]
        .into_iter()
        .map(|(label, root)| {
            let present = root.is_dir();
            let bytes = if present {
                WalkDir::new(root)
                    .follow_links(false)
                    .into_iter()
                    .filter_map(Result::ok)
                    .filter(|entry| entry.file_type().is_file())
                    .filter_map(|entry| entry.metadata().ok())
                    .fold(0_u64, |sum, meta| sum.saturating_add(meta.len()))
            } else {
                0
            };
            (label.to_string(), bytes, present)
        })
        .collect()
}

const PROTECTED_NAMES: [&str; 9] = [
    "Windows",
    "Windows.old",
    "Program Files",
    "Program Files (x86)",
    "ProgramData",
    "System Volume Information",
    "$Recycle.Bin",
    "Recovery",
    "WindowsApps",
];

fn normalize(path: &Path) -> String {
    path.to_string_lossy().replace('/', "\\").trim_end_matches('\\').to_lowercase()
}

/// True for Windows system locations that the app must never scan or delete from.
pub fn is_protected_system_path(path: &Path) -> bool {
    // Split on the normalized separator so `/` and `\` are both handled the same way.
    let candidate = normalize(path);
    if candidate.split('\\').any(|component| PROTECTED_NAMES.iter().any(|name| component.eq_ignore_ascii_case(name))) {
        return true;
    }
    ["WINDIR", "SystemRoot", "ProgramFiles", "ProgramFiles(x86)", "ProgramW6432", "ProgramData"]
        .iter()
        .filter_map(|&name| env_path(name))
        .any(|root| {
            let root = normalize(&root);
            !root.is_empty() && (candidate == root || candidate.starts_with(&(root + "\\")))
        })
}

pub fn is_system_file(path: &Path) -> bool {
    path.extension().is_some_and(|extension| extension.eq_ignore_ascii_case("sys"))
}

fn old_enough(meta: &fs::Metadata, min_age: Option<Duration>, now: SystemTime) -> bool {
    let Some(min_age) = min_age else { return true };
    let Some(cutoff) = now.checked_sub(min_age) else { return false };
    meta.modified().is_ok_and(|modified| modified <= cutoff)
}

fn collect_files(root: &Path, category: Category, filter: Filter, progress: &Progress, out: &mut Vec<Item>, skipped: &mut u64) {
    if is_protected_system_path(root) || !root.is_dir() {
        return;
    }
    progress.set_current(root);
    let now = SystemTime::now();
    let walker = WalkDir::new(root)
        .follow_links(false)
        .into_iter()
        .filter_entry(|entry| !is_protected_system_path(entry.path()))
        .filter_map(Result::ok);
    for entry in walker {
        if progress.cancelled() {
            break;
        }
        if !entry.file_type().is_file() || is_system_file(entry.path()) {
            continue;
        }
        let Ok(meta) = entry.metadata() else { continue };
        if platform::is_cloud_or_system_file(&meta) {
            *skipped += 1;
            continue;
        }
        if meta.len() < filter.min_size || !old_enough(&meta, filter.min_age, now) {
            continue;
        }
        progress.files.fetch_add(1, Ordering::Relaxed);
        progress.bytes.fetch_add(meta.len(), Ordering::Relaxed);
        out.push(Item::new(entry.into_path(), meta.len(), category));
    }
}

fn old_crash_dumps(progress: &Progress, out: &mut Vec<Item>) {
    let Some(root) = env_path("LOCALAPPDATA").map(|local| local.join("CrashDumps")) else { return };
    let Ok(entries) = fs::read_dir(&root) else { return };
    progress.set_current(&root);
    let now = SystemTime::now();
    let min_age = Some(DAY * CRASH_DUMP_MIN_AGE_DAYS as u32);
    for entry in entries.flatten() {
        let path = entry.path();
        let Ok(meta) = fs::symlink_metadata(&path) else { continue };
        if meta.is_file()
            && !meta.file_type().is_symlink()
            && path.extension().is_some_and(|ext| ext.eq_ignore_ascii_case("dmp"))
            && old_enough(&meta, min_age, now)
        {
            progress.files.fetch_add(1, Ordering::Relaxed);
            progress.bytes.fetch_add(meta.len(), Ordering::Relaxed);
            out.push(Item::new(path, meta.len(), Category::CrashDump));
        }
    }
}

/// Runs a scan on the calling thread. Call it from a worker thread.
pub fn run_scan(request: &ScanRequest, progress: &Progress) -> ScanResult {
    let mut items = Vec::new();
    let mut skipped_cloud = 0;
    match request {
        ScanRequest::Cleanup { app_caches, dev_caches, old_dumps, thumbnail_cache, shader_cache, app_logs, temp_min_age_days } => {
            if let Some(temp) = temp_dir() {
                let filter = Filter { min_size: 0, min_age: Some(DAY * *temp_min_age_days as u32) };
                collect_files(&temp, Category::Temp, filter, progress, &mut items, &mut skipped_cloud);
            }
            let mut roots = browser_cache_dirs();
            if *app_caches {
                roots.extend(app_cache_dirs());
            }
            if *dev_caches {
                roots.extend(developer_cache_dirs());
            }
            if *shader_cache {
                roots.extend(shader_cache_dirs());
            }
            if *thumbnail_cache {
                thumbnail_cache_files(progress, &mut items, &mut skipped_cloud);
            }
            if *app_logs {
                old_user_app_logs(progress, &mut items, &mut skipped_cloud);
            }
            for (root, category) in roots {
                if progress.cancelled() {
                    break;
                }
                collect_files(&root, category, Filter::default(), progress, &mut items, &mut skipped_cloud);
            }
            if *old_dumps && !progress.cancelled() {
                old_crash_dumps(progress, &mut items);
            }
        }
        ScanRequest::LargeFiles { folder, min_size } => {
            let filter = Filter { min_size: *min_size, min_age: None };
            collect_files(folder, Category::LargeFile, filter, progress, &mut items, &mut skipped_cloud);
        }
    }
    let mut seen = HashSet::new();
    items.retain(|item| seen.insert(item.path_lower.clone()));
    items.sort_by_key(|item| std::cmp::Reverse(item.size));
    ScanResult { items, cancelled: progress.cancelled(), skipped_cloud }
}

#[derive(Default, Debug)]
pub struct DeleteReport {
    pub deleted: Vec<PathBuf>,
    pub freed: u64,
    /// In use, read-only or access denied.
    pub failed: usize,
    /// Already gone, or no longer a plain file.
    pub missing: usize,
}

/// Permanently deletes the given files. Each path is re-checked right before deletion:
/// directories, links, protected locations, `.sys` and cloud-only files are never removed.
pub fn delete_files(files: Vec<(PathBuf, Category)>) -> DeleteReport {
    let mut report = DeleteReport::default();
    let temp_root = temp_dir();
    for (path, category) in files {
        let Ok(meta) = fs::symlink_metadata(&path) else {
            report.missing += 1;
            continue;
        };
        if !meta.is_file() || meta.file_type().is_symlink() {
            report.missing += 1;
            continue;
        }
        if is_protected_system_path(&path) || is_system_file(&path) || platform::is_cloud_or_system_file(&meta) {
            report.failed += 1;
            continue;
        }
        match fs::remove_file(&path) {
            Ok(()) => {
                report.freed += meta.len();
                if category == Category::Temp {
                    if let Some(root) = &temp_root {
                        prune_empty_parents(&path, root);
                    }
                }
                report.deleted.push(path);
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => report.missing += 1,
            Err(_) => report.failed += 1,
        }
    }
    report
}

/// Removes now-empty folders between a deleted file and `root` (exclusive).
/// `remove_dir` only succeeds on empty folders, so nothing else can be removed.
fn prune_empty_parents(file: &Path, root: &Path) {
    let root = normalize(root);
    let mut current = file.parent();
    while let Some(dir) = current {
        let normalized = normalize(dir);
        if normalized == root || !normalized.starts_with(&(root.clone() + "\\")) || fs::remove_dir(dir).is_err() {
            break;
        }
        current = dir.parent();
    }
}

pub fn format_size(bytes: u64) -> String {
    const UNITS: [&str; 5] = ["B", "KB", "MB", "GB", "TB"];
    let mut value = bytes as f64;
    let mut unit = 0;
    while value >= 1024.0 && unit < UNITS.len() - 1 {
        value /= 1024.0;
        unit += 1;
    }
    if unit == 0 {
        format!("{bytes} B")
    } else if value >= 100.0 || value.fract() < 0.05 {
        format!("{value:.0} {}", UNITS[unit])
    } else {
        format!("{value:.1} {}", UNITS[unit])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn protected_components_are_detected() {
        for path in [
            r"C:\Windows\Temp\a.tmp",
            r"C:\Program Files\App\x.dll",
            r"D:\Program Files (x86)\App\x.dll",
            r"C:\ProgramData\cache.bin",
            r"C:\$Recycle.Bin\S-1\file",
            "C:/windows/system32/x",
        ] {
            assert!(is_protected_system_path(Path::new(path)), "{path} should be protected");
        }
    }

    #[test]
    fn user_paths_are_not_protected() {
        for path in [r"C:\Users\me\AppData\Local\Temp\a.tmp", r"C:\Users\me\Downloads\Windows 11.iso", r"D:\Games\ProgramDataBackup\x"] {
            assert!(!is_protected_system_path(Path::new(path)), "{path} should not be protected");
        }
    }

    #[test]
    fn sys_files_are_excluded() {
        assert!(is_system_file(Path::new(r"C:\pagefile.sys")));
        assert!(is_system_file(Path::new(r"C:\x\DRIVER.SYS")));
        assert!(!is_system_file(Path::new(r"C:\x\system.txt")));
    }

    #[test]
    fn risk_follows_category() {
        assert_eq!(Category::Chrome.risk(), Risk::Normal);
        assert_eq!(Category::Npm.risk(), Risk::Normal);
        assert_eq!(Category::Temp.risk(), Risk::Warning);
        assert_eq!(Category::CrashDump.risk(), Risk::Warning);
        assert_eq!(Category::LargeFile.risk(), Risk::Dangerous);
    }

    #[test]
    fn sizes_are_formatted() {
        assert_eq!(format_size(0), "0 B");
        assert_eq!(format_size(1023), "1023 B");
        assert_eq!(format_size(1536), "1.5 KB");
        assert_eq!(format_size(500 * 1024 * 1024), "500 MB");
        assert_eq!(format_size(1024 * 1024 * 1024 + 300 * 1024 * 1024), "1.3 GB");
        assert_eq!(format_size(3 * 1024 * 1024 * 1024), "3 GB");
    }

    fn scratch_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("swc-test-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn large_file_scan_respects_threshold() {
        let dir = scratch_dir("large");
        fs::write(dir.join("small.bin"), vec![0u8; 10]).unwrap();
        fs::write(dir.join("big.bin"), vec![0u8; 4096]).unwrap();
        let progress = Progress::default();
        let result = run_scan(&ScanRequest::LargeFiles { folder: dir.clone(), min_size: 1024 }, &progress);
        assert_eq!(result.items.len(), 1);
        assert!(result.items[0].path.ends_with("big.bin"));
        assert_eq!(result.items[0].risk(), Risk::Dangerous);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn age_filter_skips_recent_files() {
        let dir = scratch_dir("age");
        fs::write(dir.join("fresh.tmp"), b"x").unwrap();
        let progress = Progress::default();
        let mut out = Vec::new();
        let mut skipped = 0;
        let filter = Filter { min_size: 0, min_age: Some(DAY) };
        collect_files(&dir, Category::Temp, filter, &progress, &mut out, &mut skipped);
        assert!(out.is_empty());
        collect_files(&dir, Category::Temp, Filter::default(), &progress, &mut out, &mut skipped);
        assert_eq!(out.len(), 1);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn delete_reports_missing_and_never_removes_directories() {
        let dir = scratch_dir("delete");
        let file = dir.join("a.tmp");
        fs::write(&file, b"hello").unwrap();
        let subdir = dir.join("folder");
        fs::create_dir(&subdir).unwrap();
        let report = delete_files(vec![
            (file.clone(), Category::Chrome),
            (dir.join("gone.tmp"), Category::Chrome),
            (subdir.clone(), Category::Chrome),
        ]);
        assert_eq!(report.deleted, vec![file.clone()]);
        assert_eq!(report.freed, 5);
        assert_eq!(report.missing, 2);
        assert!(!file.exists());
        assert!(subdir.exists());
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn prune_stops_at_root_and_non_empty_folders() {
        let root = scratch_dir("prune");
        let keep = root.join("keep");
        let nested = keep.join("a").join("b");
        fs::create_dir_all(&nested).unwrap();
        fs::write(keep.join("other.txt"), b"x").unwrap();
        // Paths are compared Windows-style; use the platform form here.
        prune_empty_parents(&nested.join("deleted.tmp"), &root);
        assert!(!keep.join("a").exists());
        assert!(keep.exists());
        assert!(root.exists());
        fs::remove_dir_all(root).unwrap();
    }
}
