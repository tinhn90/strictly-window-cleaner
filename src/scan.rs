//! Scanning and deletion logic. Nothing in this module touches the UI.

use crate::{history, platform};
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
    // Developer project build output and dependencies (whole folders).
    NodeModules,
    RustTarget,
    DotnetBuild,
    GradleBuild,
    NextBuild,
    PythonVenv,
    PyCache,
    // Developer global caches (whole folders).
    GradleCache,
    MavenRepo,
    CargoCache,
    NuGetPackages,
    GoBuildCache,
    // Downloaded AI models (whole folders).
    OllamaModels,
    HuggingFace,
    LmStudio,
    /// Installer or disk image in Downloads, unchanged for a month.
    OldInstaller,
    /// Extra copy of a file that exists elsewhere with the same contents.
    Duplicate,
}

impl Category {
    pub fn risk(self) -> Risk {
        match self {
            // Virtual environments, the Maven repository and NuGet packages can hold
            // things installed by hand, so they deserve a look before deleting.
            Category::Temp
            | Category::CrashDump
            | Category::AppLog
            | Category::PythonVenv
            | Category::MavenRepo
            | Category::NuGetPackages
            | Category::OllamaModels
            | Category::HuggingFace
            | Category::LmStudio
            | Category::OldInstaller => Risk::Warning,
            Category::LargeFile | Category::Duplicate => Risk::Dangerous,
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
            Category::NodeModules => ("node_modules (Node.js)", "node_modules (Node.js)"),
            Category::RustTarget => ("target (Rust)", "target (Rust)"),
            Category::DotnetBuild => ("bin/obj (.NET)", "bin/obj (.NET)"),
            Category::GradleBuild => ("build (Gradle)", "build (Gradle)"),
            Category::NextBuild => (".next (Next.js)", ".next (Next.js)"),
            Category::PythonVenv => ("Môi trường ảo Python", "Python virtual env"),
            Category::PyCache => ("__pycache__ (Python)", "__pycache__ (Python)"),
            Category::GradleCache => ("Cache Gradle", "Gradle cache"),
            Category::MavenRepo => ("Kho Maven (.m2)", "Maven repository (.m2)"),
            Category::CargoCache => ("Cache Cargo (Rust)", "Cargo cache (Rust)"),
            Category::NuGetPackages => ("Gói NuGet toàn cục", "NuGet global packages"),
            Category::GoBuildCache => ("Cache build Go", "Go build cache"),
            Category::OllamaModels => ("Model AI Ollama", "Ollama AI models"),
            Category::HuggingFace => ("Model AI Hugging Face", "Hugging Face AI models"),
            Category::LmStudio => ("Model AI LM Studio", "LM Studio AI models"),
            Category::OldInstaller => ("Bộ cài cũ trong Downloads", "Old installer in Downloads"),
            Category::Duplicate => ("Bản trùng lặp", "Duplicate copy"),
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
    /// A whole folder (developer build output or cache) rather than one file.
    pub is_dir: bool,
    /// Last time the project was changed, for developer folders.
    pub modified: Option<SystemTime>,
    /// For a duplicate: the identical copy that is kept.
    pub keep: Option<PathBuf>,
}

impl Item {
    pub fn new(path: PathBuf, size: u64, category: Category) -> Self {
        let path_lower = path.to_string_lossy().to_lowercase();
        Self { path, path_lower, size, category, selected: false, is_dir: false, modified: None, keep: None }
    }

    pub fn folder(path: PathBuf, size: u64, category: Category, modified: Option<SystemTime>) -> Self {
        Self { is_dir: true, modified, ..Self::new(path, size, category) }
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
        old_installers: bool,
        /// Only offer TEMP files not modified for at least this many days.
        temp_min_age_days: u64,
    },
    LargeFiles {
        folder: PathBuf,
        min_size: u64,
    },
    /// Global developer caches, one row per cache.
    DevCaches,
    /// Files with identical contents in a folder.
    Duplicates {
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

/// File types that are only needed to install something: once installed, the copy in
/// Downloads can be downloaded again.
const INSTALLER_EXTENSIONS: [&str; 6] = ["exe", "msi", "msix", "msixbundle", "appx", "iso"];
pub const OLD_INSTALLER_MIN_AGE_DAYS: u64 = 30;

/// The Downloads folder, wherever the user moved it.
pub fn downloads_dir() -> Option<PathBuf> {
    platform::known_folder_path(platform::KnownFolder::Downloads)
        .or_else(|| env_path("USERPROFILE").or_else(|| env_path("HOME")).map(|home| home.join("Downloads")))
}

fn old_downloaded_installers(progress: &Progress, out: &mut Vec<Item>, skipped: &mut u64) {
    let Some(root) = downloads_dir() else { return };
    if is_protected_system_path(&root) || !root.is_dir() {
        return;
    }
    progress.set_current(&root);
    let now = SystemTime::now();
    let min_age = Some(DAY * OLD_INSTALLER_MIN_AGE_DAYS as u32);
    for entry in WalkDir::new(&root).follow_links(false).max_depth(3).into_iter().filter_map(Result::ok) {
        if progress.cancelled() {
            break;
        }
        let path = entry.path();
        let installer = path
            .extension()
            .and_then(|ext| ext.to_str())
            .is_some_and(|ext| INSTALLER_EXTENSIONS.iter().any(|known| ext.eq_ignore_ascii_case(known)));
        if !entry.file_type().is_file() || !installer {
            continue;
        }
        let Ok(meta) = entry.metadata() else { continue };
        if platform::is_cloud_or_system_file(&meta) {
            *skipped += 1;
            continue;
        }
        if !old_enough(&meta, min_age, now) {
            continue;
        }
        progress.files.fetch_add(1, Ordering::Relaxed);
        progress.bytes.fetch_add(meta.len(), Ordering::Relaxed);
        let mut item = Item::new(entry.into_path(), meta.len(), Category::OldInstaller);
        item.modified = meta.modified().ok();
        out.push(item);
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
        ScanRequest::Cleanup {
            app_caches,
            dev_caches,
            old_dumps,
            thumbnail_cache,
            shader_cache,
            app_logs,
            old_installers,
            temp_min_age_days,
        } => {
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
            if *old_installers && !progress.cancelled() {
                old_downloaded_installers(progress, &mut items, &mut skipped_cloud);
            }
        }
        ScanRequest::Duplicates { folder, min_size } => {
            let (found, skipped) = crate::duplicates::find(folder, *min_size, progress);
            items = found;
            skipped_cloud += skipped;
        }
        ScanRequest::DevCaches => {
            for (path, category) in dev_global_caches() {
                if progress.cancelled() {
                    break;
                }
                if let Some(item) = folder_item(&path, category, None, progress) {
                    items.push(item);
                }
            }
        }
        ScanRequest::LargeFiles { folder, min_size } => {
            let filter = Filter { min_size: *min_size, min_age: None };
            collect_files(folder, Category::LargeFile, filter, progress, &mut items, &mut skipped_cloud);
        }
    }
    let mut seen = HashSet::new();
    items.retain(|item| seen.insert(item.path_lower.clone()));
    // Duplicates stay next to each other: sorted by size, then by the copy they match.
    items.sort_by(|a, b| b.size.cmp(&a.size).then_with(|| a.keep.cmp(&b.keep)));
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
    /// Items went to the Recycle Bin instead of being deleted for good.
    pub recycled: bool,
    /// One history entry per item, for the cleanup log.
    pub history: Vec<history::Entry>,
}

/// What the user chose to delete.
#[derive(Clone, Debug)]
pub struct DeleteTarget {
    pub path: PathBuf,
    pub category: Category,
    pub is_dir: bool,
    pub size: u64,
    /// For a duplicate: the copy that must still exist before this one is removed.
    pub keep: Option<PathBuf>,
}

impl From<&Item> for DeleteTarget {
    fn from(item: &Item) -> Self {
        Self { path: item.path.clone(), category: item.category, is_dir: item.is_dir, size: item.size, keep: item.keep.clone() }
    }
}

/// Deletes (or recycles) the chosen items. Each path is re-checked right before removal:
/// links, protected locations, `.sys` and cloud-only files are never removed, and a
/// folder is only removed when it was scanned as one.
pub fn delete_items(targets: Vec<DeleteTarget>, recycle: bool) -> DeleteReport {
    let mut report = DeleteReport { recycled: recycle, ..DeleteReport::default() };
    let temp_root = temp_dir();
    for target in targets {
        let DeleteTarget { path, category, is_dir, size, keep } = target;
        let label = category.label(true);
        let Ok(meta) = fs::symlink_metadata(&path) else {
            report.missing += 1;
            continue;
        };
        let right_kind = if is_dir { meta.is_dir() } else { meta.is_file() };
        if !right_kind || meta.file_type().is_symlink() {
            report.missing += 1;
            continue;
        }
        // Never remove the last copy: the kept copy must still be there, and be another file.
        let keep_missing = keep.as_ref().is_some_and(|keep| {
            !fs::symlink_metadata(keep).is_ok_and(|kept| kept.is_file() && kept.len() == meta.len())
                || fs::canonicalize(keep).ok() == fs::canonicalize(&path).ok()
        });
        if keep_missing || is_protected_system_path(&path) || is_system_file(&path) || (!is_dir && platform::is_cloud_or_system_file(&meta))
        {
            report.failed += 1;
            report.history.push(history::Entry::now(history::Action::Failed, size, label, path.display().to_string()));
            continue;
        }
        let size = if is_dir { size } else { meta.len() };
        let outcome = if recycle {
            platform::move_to_recycle_bin(&path).map_err(|_| std::io::Error::other("recycle failed"))
        } else if is_dir {
            fs::remove_dir_all(&path)
        } else {
            fs::remove_file(&path)
        };
        match outcome {
            Ok(()) => {
                report.freed += size;
                if category == Category::Temp {
                    if let Some(root) = &temp_root {
                        prune_empty_parents(&path, root);
                    }
                }
                let action = if recycle { history::Action::Recycled } else { history::Action::Deleted };
                report.history.push(history::Entry::now(action, size, label, path.display().to_string()));
                report.deleted.push(path);
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => report.missing += 1,
            Err(_) => {
                // A folder may be partly deleted when some files were in use.
                if is_dir && !recycle {
                    report.freed += size.saturating_sub(dir_size(&path));
                }
                report.failed += 1;
                report.history.push(history::Entry::now(history::Action::Failed, size, label, path.display().to_string()));
            }
        }
    }
    report
}

/// Permanently deletes the given files. Kept for callers that only handle files.
#[cfg(test)]
pub fn delete_files(files: Vec<(PathBuf, Category)>) -> DeleteReport {
    let targets = files.into_iter().map(|(path, category)| DeleteTarget { path, category, is_dir: false, size: 0, keep: None }).collect();
    delete_items(targets, false)
}

/// Size of all files under `path`, without following links.
pub fn dir_size(path: &Path) -> u64 {
    WalkDir::new(path)
        .follow_links(false)
        .into_iter()
        .filter_map(Result::ok)
        .filter(|entry| entry.file_type().is_file())
        .filter_map(|entry| entry.metadata().ok())
        .map(|meta| meta.len())
        .sum()
}

// ------------------------------------------------------------- Developer folders

/// What kind of build/dependency folder `dir` is, judging by its name and the
/// project files next to it. `None` for ordinary folders.
fn dev_folder_kind(dir: &Path) -> Option<Category> {
    let name = dir.file_name()?.to_str()?;
    let parent = dir.parent()?;
    let has = |file: &str| parent.join(file).is_file();
    let has_ext = |extensions: &[&str]| {
        fs::read_dir(parent)
            .map(|entries| {
                entries.flatten().any(|entry| {
                    let path = entry.path();
                    path.extension().and_then(|ext| ext.to_str()).is_some_and(|ext| extensions.iter().any(|e| ext.eq_ignore_ascii_case(e)))
                })
            })
            .unwrap_or(false)
    };
    match name {
        "node_modules" if has("package.json") => Some(Category::NodeModules),
        ".next" if has("package.json") => Some(Category::NextBuild),
        "target" if has("Cargo.toml") => Some(Category::RustTarget),
        "bin" | "obj" if has_ext(&["csproj", "fsproj", "vbproj"]) => Some(Category::DotnetBuild),
        "build" | ".gradle" if has("build.gradle") || has("build.gradle.kts") || has("settings.gradle") || has("settings.gradle.kts") => {
            Some(Category::GradleBuild)
        }
        "__pycache__" => Some(Category::PyCache),
        _ if dir.join("pyvenv.cfg").is_file() => Some(Category::PythonVenv),
        _ => None,
    }
}

/// Most recent change among the project's own files (the folder holding `dir`),
/// ignoring build output, so an old project with a fresh `node_modules` still counts as old.
fn project_last_change(dir: &Path) -> Option<SystemTime> {
    let parent = dir.parent()?;
    fs::read_dir(parent)
        .ok()?
        .flatten()
        .filter(|entry| entry.path() != dir)
        .filter_map(|entry| {
            let meta = entry.metadata().ok()?;
            if meta.is_dir() && dev_folder_kind(&entry.path()).is_some() {
                return None;
            }
            meta.modified().ok()
        })
        .max()
}

fn folder_item(path: &Path, category: Category, modified: Option<SystemTime>, progress: &Progress) -> Option<Item> {
    if !path.is_dir() || is_protected_system_path(path) {
        return None;
    }
    progress.set_current(path);
    let size = dir_size(path);
    if size == 0 {
        return None;
    }
    progress.files.fetch_add(1, Ordering::Relaxed);
    progress.bytes.fetch_add(size, Ordering::Relaxed);
    Some(Item::folder(path.to_path_buf(), size, category, modified))
}

/// Folders where installed apps and games keep their own files. A `node_modules` in there
/// belongs to the app, not to a project of the user, so the cleanup wizard never looks inside.
const APP_FOLDER_NAMES: [&str; 7] = ["AppData", "SteamLibrary", "steamapps", "Epic Games", "XboxGames", "GOG Games", "Riot Games"];

/// Old project build folders under each root, for the cleanup wizard. Unlike a scan of a folder the
/// user picked, app folders (AppData, game libraries) and hidden folders such as `.vscode` are skipped.
pub fn wizard_dev_projects(roots: &[PathBuf], min_age_days: u64, progress: &Progress) -> Vec<Item> {
    let mut items = Vec::new();
    for root in roots {
        if progress.cancelled() {
            break;
        }
        dev_projects(root, DAY * min_age_days as u32, true, progress, &mut items);
    }
    let mut seen = HashSet::new();
    items.retain(|item| seen.insert(item.path_lower.clone()));
    items.sort_by_key(|item| std::cmp::Reverse(item.size));
    items
}

fn dev_projects(root: &Path, min_age: Duration, skip_app_folders: bool, progress: &Progress, out: &mut Vec<Item>) {
    if is_protected_system_path(root) || !root.is_dir() {
        return;
    }
    let cutoff = SystemTime::now().checked_sub(min_age);
    let mut walker = WalkDir::new(root).follow_links(false).into_iter();
    while let Some(entry) = walker.next() {
        if progress.cancelled() {
            break;
        }
        let Ok(entry) = entry else { continue };
        if !entry.file_type().is_dir() {
            continue;
        }
        let path = entry.path();
        let name = entry.file_name().to_string_lossy();
        if is_protected_system_path(path) || name == ".git" {
            walker.skip_current_dir();
            continue;
        }
        progress.set_current(path);
        let Some(category) = dev_folder_kind(path) else {
            let app_folder = name.starts_with(['.', '$']) || APP_FOLDER_NAMES.iter().any(|app| name.eq_ignore_ascii_case(app));
            if skip_app_folders && entry.depth() > 0 && app_folder {
                walker.skip_current_dir();
            }
            continue;
        };
        // Never look inside a build folder: it can be huge and holds nested projects.
        walker.skip_current_dir();
        // Fall back to the folder's own date when the project has no other files.
        let last_change = project_last_change(path).or_else(|| entry.metadata().ok().and_then(|meta| meta.modified().ok()));
        let old_enough = match (cutoff, last_change) {
            (Some(cutoff), Some(changed)) => changed <= cutoff,
            (None, _) => true,
            (_, None) => true,
        };
        if old_enough {
            out.extend(folder_item(path, category, last_change, progress));
        }
    }
}

/// Global developer caches, honouring the locations users may have customized.
pub fn dev_global_caches() -> Vec<(PathBuf, Category)> {
    let local = env_path("LOCALAPPDATA");
    let profile = env_path("USERPROFILE").or_else(|| env_path("HOME"));
    let custom_or = |var: &str, default: Option<PathBuf>| platform::user_env(var).map(PathBuf::from).or(default);
    let mut caches = Vec::new();
    let simple = [
        ("npm_config_cache", local.as_ref().map(|base| base.join("npm-cache")), Category::Npm),
        ("YARN_CACHE_FOLDER", local.as_ref().map(|base| base.join("Yarn").join("Cache")), Category::Yarn),
        ("PIP_CACHE_DIR", local.as_ref().map(|base| base.join("pip").join("Cache")), Category::Pip),
        ("NUGET_HTTP_CACHE_PATH", local.as_ref().map(|base| base.join("NuGet").join("v3-cache")), Category::NuGet),
        ("NUGET_PACKAGES", profile.as_ref().map(|base| base.join(".nuget").join("packages")), Category::NuGetPackages),
        ("GOCACHE", local.as_ref().map(|base| base.join("go-build")), Category::GoBuildCache),
    ];
    for (var, default, category) in simple {
        if let Some(path) = custom_or(var, default) {
            caches.push((path, category));
        }
    }
    let gradle_home = custom_or("GRADLE_USER_HOME", profile.as_ref().map(|base| base.join(".gradle")));
    if let Some(home) = gradle_home {
        caches.push((home.join("caches"), Category::GradleCache));
    }
    if let Some(profile) = &profile {
        caches.push((profile.join(".m2").join("repository"), Category::MavenRepo));
    }
    let cargo_home = custom_or("CARGO_HOME", profile.as_ref().map(|base| base.join(".cargo")));
    if let Some(home) = cargo_home {
        // Downloaded crates and git checkouts only; installed tools in `bin` are kept.
        caches.push((home.join("registry").join("cache"), Category::CargoCache));
        caches.push((home.join("registry").join("src"), Category::CargoCache));
        caches.push((home.join("git").join("checkouts"), Category::CargoCache));
    }
    // Downloaded AI models: often tens of GB each, downloaded again on the next use.
    let ollama = custom_or("OLLAMA_MODELS", profile.as_ref().map(|base| base.join(".ollama").join("models")));
    if let Some(models) = ollama {
        caches.push((models, Category::OllamaModels));
    }
    let hf_home = custom_or("HF_HOME", profile.as_ref().map(|base| base.join(".cache").join("huggingface")));
    if let Some(hub) = custom_or("HF_HUB_CACHE", hf_home.map(|home| home.join("hub"))) {
        caches.push((hub, Category::HuggingFace));
    }
    if let Some(profile) = &profile {
        caches.push((profile.join(".lmstudio").join("models"), Category::LmStudio));
        caches.push((profile.join(".cache").join("lm-studio").join("models"), Category::LmStudio));
    }
    caches
}

/// WSL distributions and Docker Desktop keep Linux disks in `.vhdx` files that grow but
/// never shrink by themselves. Listed for information only.
pub fn virtual_disks() -> Vec<(PathBuf, u64)> {
    let Some(local) = env_path("LOCALAPPDATA") else { return Vec::new() };
    let mut disks = Vec::new();
    if let Ok(packages) = fs::read_dir(local.join("Packages")) {
        for package in packages.flatten() {
            let disk = package.path().join("LocalState").join("ext4.vhdx");
            if let Ok(meta) = fs::metadata(&disk) {
                disks.push((disk, meta.len()));
            }
        }
    }
    for entry in WalkDir::new(local.join("Docker")).follow_links(false).max_depth(4).into_iter().filter_map(Result::ok) {
        if entry.path().extension().is_some_and(|ext| ext.eq_ignore_ascii_case("vhdx")) {
            if let Ok(meta) = entry.metadata() {
                disks.push((entry.into_path(), meta.len()));
            }
        }
    }
    disks.sort_by_key(|(_, size)| std::cmp::Reverse(*size));
    disks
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

    /// Every build folder under `root`, without the wizard's app-folder guard.
    fn project_scan(root: &Path, min_age_days: u64, progress: &Progress) -> ScanResult {
        let mut items = Vec::new();
        dev_projects(root, DAY * min_age_days as u32, false, progress, &mut items);
        items.sort_by_key(|item| std::cmp::Reverse(item.size));
        ScanResult { items, cancelled: false, skipped_cloud: 0 }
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
    fn finds_build_folders_and_skips_inside_them() {
        let root = scratch_dir("dev");
        let web = root.join("web");
        fs::create_dir_all(web.join("node_modules/pkg/node_modules/inner")).unwrap();
        fs::write(web.join("package.json"), b"{}").unwrap();
        fs::write(web.join("node_modules/pkg/index.js"), vec![0u8; 300]).unwrap();
        let rust = root.join("tool");
        fs::create_dir_all(rust.join("target/debug")).unwrap();
        fs::write(rust.join("Cargo.toml"), b"[package]").unwrap();
        fs::write(rust.join("target/debug/app"), vec![0u8; 700]).unwrap();
        // A folder named target without Cargo.toml is not touched.
        fs::create_dir_all(root.join("photos/target")).unwrap();
        fs::write(root.join("photos/target/me.jpg"), vec![0u8; 50]).unwrap();
        let venv = root.join("py/.venv");
        fs::create_dir_all(&venv).unwrap();
        fs::write(venv.join("pyvenv.cfg"), b"home = x").unwrap();

        let progress = Progress::default();
        // Projects were just created, so a 30-day filter finds nothing.
        let recent = project_scan(&root, 30, &progress);
        assert!(recent.items.is_empty());
        let result = project_scan(&root, 0, &progress);
        let found: Vec<(Category, u64)> = result.items.iter().map(|item| (item.category, item.size)).collect();
        assert_eq!(found, vec![(Category::RustTarget, 700), (Category::NodeModules, 300), (Category::PythonVenv, 8)]);
        assert!(result.items.iter().all(|item| item.is_dir));

        // Deleting a folder item removes the whole folder.
        let targets: Vec<DeleteTarget> = result.items.iter().map(DeleteTarget::from).collect();
        let report = delete_items(targets, false);
        assert_eq!(report.deleted.len(), 3);
        assert_eq!(report.freed, 1008);
        assert_eq!(report.history.len(), 3);
        assert!(!web.join("node_modules").exists());
        assert!(web.join("package.json").exists());
        assert!(root.join("photos/target/me.jpg").exists());
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn wizard_skips_app_and_hidden_folders() {
        let root = scratch_dir("wizard-dev");
        for project in ["code/site", "AppData/Local/tool", ".vscode/extensions/ext", "SteamLibrary/game"] {
            let dir = root.join(project);
            fs::create_dir_all(dir.join("node_modules/pkg")).unwrap();
            fs::write(dir.join("package.json"), b"{}").unwrap();
            fs::write(dir.join("node_modules/pkg/index.js"), vec![0u8; 100]).unwrap();
        }
        let progress = Progress::default();
        let found = wizard_dev_projects(std::slice::from_ref(&root), 0, &progress);
        let paths: Vec<PathBuf> = found.iter().map(|item| item.path.clone()).collect();
        assert_eq!(paths, vec![root.join("code/site/node_modules")]);
        // Without the guard every project is found.
        let all = project_scan(&root, 0, &progress);
        assert_eq!(all.items.len(), 4);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn folder_targets_must_still_be_folders() {
        let root = scratch_dir("kind");
        fs::write(root.join("file"), b"x").unwrap();
        let report = delete_items(
            vec![DeleteTarget { path: root.join("file"), category: Category::NodeModules, is_dir: true, size: 1, keep: None }],
            false,
        );
        assert_eq!(report.missing, 1);
        assert!(root.join("file").exists());
        fs::remove_dir_all(root).unwrap();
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
