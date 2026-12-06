#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use eframe::egui;
use std::{collections::HashSet, fs, path::{Path, PathBuf}, sync::{atomic::{AtomicBool, Ordering}, mpsc::{self, Receiver, Sender}, Arc}, thread};
use walkdir::WalkDir;

const LARGE_FILE_MIN: u64 = 500 * 1024 * 1024;

#[derive(Clone)]
struct Item { path: PathBuf, size: u64, group: String, risk: Risk }
#[derive(Clone, Copy, PartialEq, Eq)]
enum Risk { Normal, Warning, Dangerous }
enum WorkerMsg { Scan(Vec<Item>, String), Deleted(usize, String), Emptied(String), Inspected(String) }
#[derive(Clone, Copy, PartialEq)]
enum Page { Home, Options, Results }
struct CleanerApp {
    items: Vec<Item>, selected: HashSet<usize>, folder: Option<PathBuf>, tx: Sender<WorkerMsg>, rx: Receiver<WorkerMsg>,
    busy: bool, status: String, confirm_delete: bool, confirm_recycle: bool, english: bool, font_loaded: bool,
    scan_app_caches: bool, scan_dev_caches: bool, scan_old_dumps: bool,
    scan_thumbnail_cache: bool, scan_shader_cache: bool, scan_old_app_logs: bool,
    inspect_protected_folders: bool, confirm_protected_inspection: bool, protected_report: String,
    page: Page, back_stack: Vec<Page>, forward_stack: Vec<Page>, scanning: bool, cancel_scan: Arc<AtomicBool>,
}

impl Default for CleanerApp {
    fn default() -> Self {
        let (tx, rx) = mpsc::channel();
        Self { items: vec![], selected: HashSet::new(), folder: None, tx, rx, busy: false,
            status: "Chọn mục cần quét. Tệp sẽ chỉ bị xóa sau khi bạn chọn và xác nhận.".into(),
            confirm_delete: false, confirm_recycle: false, english: false, font_loaded: false,
            scan_app_caches: false, scan_dev_caches: false, scan_old_dumps: false,
            scan_thumbnail_cache: false, scan_shader_cache: false, scan_old_app_logs: false, page: Page::Home,
            inspect_protected_folders: false, confirm_protected_inspection: false, protected_report: String::new(),
            back_stack: Vec::new(), forward_stack: Vec::new(), scanning: false, cancel_scan: Arc::new(AtomicBool::new(false)) }
    }
}

fn browser_cache_dirs() -> Vec<(PathBuf, &'static str)> {
    let mut dirs = Vec::new();
    if let Some(local) = std::env::var_os("LOCALAPPDATA").map(PathBuf::from) {
        for (relative, name) in [
            ("Google/Chrome/User Data", "Chrome cache"),
            ("Microsoft/Edge/User Data", "Edge cache"),
            ("BraveSoftware/Brave-Browser/User Data", "Brave cache"),
            ("Vivaldi/User Data", "Vivaldi cache"),
        ] {
            let user_data = local.join(relative);
            if let Ok(profiles) = fs::read_dir(user_data) {
                for profile in profiles.flatten() {
                    let Ok(kind) = profile.file_type() else { continue };
                    let profile_name = profile.file_name().to_string_lossy().to_ascii_lowercase();
                    if !kind.is_dir() || !(profile_name == "default" || profile_name.starts_with("profile ")) { continue; }
                    for cache_name in ["Cache", "Code Cache", "GPUCache"] {
                        dirs.push((profile.path().join(cache_name), name));
                    }
                }
            }
        }
        // Firefox keeps profile metadata under Roaming, but its cache itself is under Local.
        if let Some(roaming) = std::env::var_os("APPDATA").map(PathBuf::from) {
            let profiles = roaming.join("Mozilla/Firefox/Profiles");
            if let Ok(entries) = fs::read_dir(profiles) {
                for entry in entries.flatten() {
                    if let Some(profile_name) = entry.file_name().to_str() {
                        let cache = local.join("Mozilla/Firefox/Profiles").join(profile_name);
                        dirs.push((cache.join("cache2"), "Firefox cache"));
                        dirs.push((cache.join("startupCache"), "Firefox cache"));
                    }
                }
            }
            for (relative, label) in [("Opera Software/Opera Stable", "Opera cache"), ("Opera Software/Opera GX Stable", "Opera GX cache")] {
                let profile = roaming.join(relative);
                for cache_name in ["Cache", "Code Cache", "GPUCache"] { dirs.push((profile.join(cache_name), label)); }
            }
        }
    }
    dirs
}

fn app_user_cache_dirs() -> Vec<(PathBuf, &'static str)> {
    let mut dirs = Vec::new();
    let local = std::env::var_os("LOCALAPPDATA").map(PathBuf::from);
    let roaming = std::env::var_os("APPDATA").map(PathBuf::from);
    let mut add = |base: &Option<PathBuf>, relative: &str, label| {
        if let Some(base) = base { dirs.push((base.join(relative), label)); }
    };
    // Limit this list to clearly disposable web/render caches inside user profiles.
    for (base, app, label) in [
        (&roaming, "Discord", "Discord cache"),
        (&roaming, "Slack", "Slack cache"),
        (&roaming, "Microsoft/Teams", "Teams cache"),
        (&roaming, "Code", "VS Code cache"),
    ] {
        for cache in ["Cache", "Code Cache", "GPUCache", "DawnCache", "CachedData"] {
            add(base, &format!("{app}/{cache}"), label);
        }
    }
    // Also catch newer Teams cache kept in its per-user LocalAppData package folder,
    // but only the known WebView cache subdirectories, never the whole package data.
    if let Some(local) = &local {
        let packages = local.join("Packages");
        if let Ok(entries) = fs::read_dir(packages) {
            for entry in entries.flatten() {
                if entry.file_name().to_string_lossy().to_ascii_lowercase().starts_with("msteams_") {
                    for relative in ["LocalCache/Microsoft/MSTeams/EBWebView/Default/Cache",
                        "LocalCache/Microsoft/MSTeams/EBWebView/Default/Code Cache",
                        "LocalCache/Microsoft/MSTeams/EBWebView/Default/GPUCache"] {
                        dirs.push((entry.path().join(relative), "Teams cache"));
                    }
                }
            }
        }
    }
    dirs
}

fn developer_cache_dirs() -> Vec<(PathBuf, &'static str)> {
    let mut dirs = Vec::new();
    let local = std::env::var_os("LOCALAPPDATA").map(PathBuf::from);
    let roaming = std::env::var_os("APPDATA").map(PathBuf::from);
    let profile = std::env::var_os("USERPROFILE").map(PathBuf::from);
    for (base, relative, label) in [
        (&local, "npm-cache", "npm cache"),
        (&roaming, "npm-cache", "npm cache"),
        (&local, "Yarn/Cache", "Yarn cache"),
        (&local, "pip/Cache", "Python pip cache"),
        (&local, "NuGet/v3-cache", ".NET NuGet HTTP cache"),
    ] {
        if let Some(base) = base { dirs.push((base.join(relative), label)); }
    }
    if let Some(profile) = profile { dirs.push((profile.join(".cache/pip"), "Python pip cache")); }
    dirs
}

fn shader_cache_dirs() -> Vec<(PathBuf, &'static str)> {
    let Some(local) = std::env::var_os("LOCALAPPDATA").map(PathBuf::from) else { return Vec::new() };
    [
        ("D3DSCache", "DirectX shader cache"),
        ("NVIDIA/GLCache", "NVIDIA shader cache"),
        ("NVIDIA/DXCache", "NVIDIA shader cache"),
        ("AMD/DxCache", "AMD shader cache"),
    ].into_iter().map(|(relative, label)| (local.join(relative), label)).collect()
}

fn thumbnail_cache_files() -> Vec<Item> {
    let Some(local) = std::env::var_os("LOCALAPPDATA").map(PathBuf::from) else { return Vec::new() };
    let root = local.join("Microsoft/Windows/Explorer");
    let mut items = Vec::new();
    if let Ok(entries) = fs::read_dir(root) {
        for entry in entries.flatten() {
            let path = entry.path();
            let name = path.file_name().unwrap_or_default().to_string_lossy().to_ascii_lowercase();
            let Ok(meta) = fs::symlink_metadata(&path) else { continue };
            if meta.is_file() && !meta.file_type().is_symlink() && path.extension().is_some_and(|ext| ext.eq_ignore_ascii_case("db"))
                && (name.starts_with("thumbcache_") || name.starts_with("iconcache_")) {
                items.push(Item { path, size: meta.len(), group: "Windows thumbnail cache".into(), risk: Risk::Normal });
            }
        }
    }
    items
}

fn old_user_app_logs() -> Vec<Item> {
    let Some(roaming) = std::env::var_os("APPDATA").map(PathBuf::from) else { return Vec::new() };
    let cutoff = std::time::SystemTime::now() - std::time::Duration::from_secs(30 * 24 * 60 * 60);
    let roots = ["Discord/logs", "Slack/logs", "Code/logs", "Microsoft/Teams/logs"];
    let mut items = Vec::new();
    for relative in roots {
        let root = roaming.join(relative);
        if !root.is_dir() { continue; }
        for entry in WalkDir::new(root).follow_links(false).into_iter().filter_map(Result::ok) {
            if !entry.file_type().is_file() || !entry.path().extension().is_some_and(|ext| ext.eq_ignore_ascii_case("log")) { continue; }
            let Ok(meta) = fs::symlink_metadata(entry.path()) else { continue };
            if meta.file_type().is_symlink() || !meta.modified().is_ok_and(|modified| modified < cutoff) { continue; }
            items.push(Item { path: entry.path().to_path_buf(), size: meta.len(), group: "Old user app log".into(), risk: Risk::Warning });
        }
    }
    items
}

fn protected_folder_size_report(english: bool) -> String {
    let Some(windows_dir) = std::env::var_os("WINDIR").map(PathBuf::from) else {
        return if english { "Windows directory was not found.".into() } else { "Không tìm thấy thư mục Windows.".into() };
    };
    let old_windows = windows_dir.parent().unwrap_or(&windows_dir).join("Windows.old");
    let folders = [
        (old_windows, "Windows.old"),
        (windows_dir.join("WinSxS"), "WinSxS"),
        (windows_dir.join("Installer"), "Installer"),
    ];
    let mut lines = Vec::new();
    for (root, label) in folders {
        let mut bytes = 0_u64;
        let mut found = false;
        if root.is_dir() {
            found = true;
            for entry in WalkDir::new(&root).follow_links(false).into_iter().filter_map(Result::ok) {
                if entry.file_type().is_file() {
                    if let Ok(meta) = entry.metadata() { bytes = bytes.saturating_add(meta.len()); }
                }
            }
        }
        lines.push(if found { format!("{label}: {}", format_size(bytes)) }
            else if english { format!("{label}: not present") } else { format!("{label}: không tồn tại") });
    }
    lines.join("  •  ")
}

fn old_user_crash_dumps() -> Vec<Item> {
    let Some(local) = std::env::var_os("LOCALAPPDATA").map(PathBuf::from) else { return Vec::new() };
    let root = local.join("CrashDumps");
    let cutoff = std::time::SystemTime::now() - std::time::Duration::from_secs(30 * 24 * 60 * 60);
    let mut items = Vec::new();
    if let Ok(entries) = fs::read_dir(root) {
        for entry in entries.flatten() {
            let path = entry.path();
            let Ok(meta) = fs::symlink_metadata(&path) else { continue };
            if meta.is_file() && !meta.file_type().is_symlink()
                && path.extension().is_some_and(|ext| ext.eq_ignore_ascii_case("dmp"))
                && meta.modified().is_ok_and(|modified| modified < cutoff) {
                items.push(Item { path, size: meta.len(), group: "Old app crash dump".into(), risk: Risk::Warning });
            }
        }
    }
    items
}

fn is_protected_system_path(path: &Path) -> bool {
    let candidate = path.to_string_lossy().replace('/', "\\").trim_end_matches('\\').to_ascii_lowercase();
    let components: Vec<String> = path.components().map(|component| component.as_os_str().to_string_lossy().to_ascii_lowercase()).collect();
    let protected_component = path.components().any(|component| {
        let component = component.as_os_str().to_string_lossy();
        ["Windows", "Program Files", "Program Files (x86)", "ProgramData", "System Volume Information", "$Recycle.Bin", "Recovery", "WindowsApps"]
            .iter().any(|name| component.eq_ignore_ascii_case(name))
    }) || components.iter().any(|component| component == "windows.old")
        || components.windows(2).any(|pair| pair[0] == "windows" && (pair[1] == "winsxs" || pair[1] == "installer"));
    protected_component || ["WINDIR", "SystemRoot", "ProgramFiles", "ProgramFiles(x86)", "ProgramW6432", "ProgramData"]
        .iter()
        .filter_map(|name| std::env::var_os(name))
        .map(PathBuf::from)
        .any(|root| {
            let root = root.to_string_lossy().replace('/', "\\").trim_end_matches('\\').to_ascii_lowercase();
            candidate == root || candidate.starts_with(&(root + "\\"))
        })
}

fn is_system_file(path: &Path) -> bool {
    path.extension().is_some_and(|extension| extension.eq_ignore_ascii_case("sys"))
}

fn collect_files(root: &Path, label: &str, out: &mut Vec<Item>, min_size: u64, cancel: &AtomicBool) {
    if is_protected_system_path(root) || !root.is_dir() { return; }
    for entry in WalkDir::new(root).follow_links(false).into_iter()
        .filter_entry(|entry| !is_protected_system_path(entry.path())).filter_map(Result::ok) {
        if cancel.load(Ordering::Relaxed) { break; }
        if !entry.file_type().is_file() || is_system_file(entry.path()) { continue; }
        let Ok(meta) = entry.metadata() else { continue };
        if meta.len() >= min_size {
            let lower = label.to_ascii_lowercase();
            let risk = if lower.contains("large") || lower.contains("tệp lớn") { Risk::Dangerous }
                else if lower.contains("temporary") || lower.contains("tệp tạm") { Risk::Warning }
                else { Risk::Normal };
            out.push(Item { path: entry.path().to_path_buf(), size: meta.len(), group: label.to_string(), risk });
        }
    }
}

impl CleanerApp {
    fn quick_select_risk(&mut self, risk: Risk) {
        let indices: Vec<usize> = self.items.iter().enumerate().filter_map(|(i,item)| (item.risk == risk).then_some(i)).collect();
        if indices.is_empty() { return; }
        let all_selected = indices.iter().all(|i| self.selected.contains(i));
        for i in indices { if all_selected { self.selected.remove(&i); } else { self.selected.insert(i); } }
    }
    fn navigate(&mut self, page: Page) {
        if self.page != page { self.back_stack.push(self.page); self.page = page; self.forward_stack.clear(); }
    }
    fn go_back(&mut self) {
        if let Some(page) = self.back_stack.pop() { self.forward_stack.push(self.page); self.page = page; }
    }
    fn go_forward(&mut self) {
        if let Some(page) = self.forward_stack.pop() { self.back_stack.push(self.page); self.page = page; }
    }
    fn start_scan(&mut self, include_large: bool) {
        if self.busy { return; }
        self.busy = true; self.scanning = true; self.cancel_scan.store(false, Ordering::Relaxed);
        self.status = if self.english { "Scanning…" } else { "Đang quét…" }.into();
        let tx = self.tx.clone(); let folder = self.folder.clone(); let english = self.english;
        let scan_app_caches = self.scan_app_caches; let scan_dev_caches = self.scan_dev_caches;
        let scan_old_dumps = self.scan_old_dumps;
        let scan_thumbnail_cache = self.scan_thumbnail_cache; let scan_shader_cache = self.scan_shader_cache;
        let scan_old_app_logs = self.scan_old_app_logs;
        let cancel = self.cancel_scan.clone();
        thread::spawn(move || {
            let mut result = Vec::new();
            if let Some(temp) = std::env::var_os("TEMP").map(PathBuf::from) { collect_files(&temp, if english { "Temporary files" } else { "Tệp tạm" }, &mut result, 0, &cancel); }
            for (path, label) in browser_cache_dirs() {
                if cancel.load(Ordering::Relaxed) { break; }
                let localized = if english { label } else { match label {
                    "Chrome cache" => "Cache Chrome", "Edge cache" => "Cache Edge", "Brave cache" => "Cache Brave",
                    "Vivaldi cache" => "Cache Vivaldi", "Opera cache" => "Cache Opera", "Opera GX cache" => "Cache Opera GX",
                    _ => "Cache Firefox",
                } };
                collect_files(&path, localized, &mut result, 0, &cancel);
            }
            if scan_app_caches {
                for (path, label) in app_user_cache_dirs() {
                    if cancel.load(Ordering::Relaxed) { break; }
                    let localized = if english { label } else { match label {
                        "Discord cache" => "Cache Discord", "Slack cache" => "Cache Slack",
                        "Teams cache" => "Cache Teams", _ => "Cache VS Code",
                    } };
                    collect_files(&path, localized, &mut result, 0, &cancel);
                }
            }
            if scan_dev_caches {
                for (path, label) in developer_cache_dirs() {
                    if cancel.load(Ordering::Relaxed) { break; }
                    let localized = if english { label } else { match label {
                        "npm cache" => "Cache npm", "Yarn cache" => "Cache Yarn",
                        "Python pip cache" => "Cache Python pip", _ => "Cache HTTP NuGet (.NET)",
                    } };
                    collect_files(&path, localized, &mut result, 0, &cancel);
                }
            }
            if scan_old_dumps && !cancel.load(Ordering::Relaxed) {
                result.extend(old_user_crash_dumps());
                if !english { for item in result.iter_mut().filter(|item| item.group == "Old app crash dump") { item.group = "Tệp dump ứng dụng cũ".into(); } }
            }
            if scan_thumbnail_cache && !cancel.load(Ordering::Relaxed) {
                result.extend(thumbnail_cache_files());
                if !english { for item in result.iter_mut().filter(|item| item.group == "Windows thumbnail cache") { item.group = "Cache ảnh thu nhỏ Windows".into(); } }
            }
            if scan_shader_cache {
                for (path, label) in shader_cache_dirs() {
                    if cancel.load(Ordering::Relaxed) { break; }
                    collect_files(&path, if english { label } else { match label { "DirectX shader cache" => "Cache shader DirectX", "NVIDIA shader cache" => "Cache shader NVIDIA", _ => "Cache shader AMD" } }, &mut result, 0, &cancel);
                }
            }
            if scan_old_app_logs && !cancel.load(Ordering::Relaxed) {
                result.extend(old_user_app_logs());
                if !english { for item in result.iter_mut().filter(|item| item.group == "Old user app log") { item.group = "Log ứng dụng cũ".into(); } }
            }
            if include_large && !cancel.load(Ordering::Relaxed) { if let Some(path) = folder { collect_files(&path, if english { "Large files" } else { "Tệp lớn" }, &mut result, LARGE_FILE_MIN, &cancel); } }
            let mut seen = HashSet::new();
            result.retain(|item| seen.insert(item.path.clone()));
            result.sort_by(|a,b| b.size.cmp(&a.size));
            let summary = if cancel.load(Ordering::Relaxed) {
                if english { format!("Scan stopped. Found {} files so far.", result.len()) } else { format!("Đã dừng quét. Tìm thấy {} tệp trước khi dừng.", result.len()) }
            } else if english { format!("Found {} files, total {}.", result.len(), format_size(result.iter().map(|i| i.size).sum())) }
                else { format!("Tìm thấy {} tệp, tổng {}.", result.len(), format_size(result.iter().map(|i| i.size).sum())) };
            let _ = tx.send(WorkerMsg::Scan(result, summary));
        });
    }
    fn delete_selected(&mut self) {
        let chosen: Vec<PathBuf> = self.selected.iter().filter_map(|i| self.items.get(*i).map(|x| x.path.clone())).collect();
        let tx = self.tx.clone(); self.busy = true; self.confirm_delete = false; let english = self.english;
        thread::spawn(move || {
            let mut deleted = 0; let mut failed = 0;
            for path in chosen {
                // Recheck the object immediately before deletion; never follow or delete directories/links.
                if let Ok(meta) = fs::symlink_metadata(&path) {
                    if meta.is_file() && !meta.file_type().is_symlink() && !is_protected_system_path(&path)
                        && !is_system_file(&path) && fs::remove_file(&path).is_ok() { deleted += 1; } else { failed += 1; }
                }
            }
            let status = if english { format!("Permanently deleted {deleted} files; skipped {failed} unavailable files.") }
                else { format!("Đã xóa vĩnh viễn {deleted} tệp; bỏ qua {failed} tệp không còn khả dụng.") };
            let _ = tx.send(WorkerMsg::Deleted(deleted, status));
        });
    }
    fn empty_recycle_bin(&mut self) {
        let tx = self.tx.clone(); self.busy = true; self.confirm_recycle = false; let english = self.english;
        thread::spawn(move || {
            #[cfg(windows)] let msg = unsafe {
                use windows_sys::Win32::UI::Shell::{SHEmptyRecycleBinW, SHERB_NOCONFIRMATION, SHERB_NOPROGRESSUI, SHERB_NOSOUND};
                let hr = SHEmptyRecycleBinW(std::ptr::null_mut(), std::ptr::null(), SHERB_NOCONFIRMATION | SHERB_NOPROGRESSUI | SHERB_NOSOUND);
                if hr >= 0 { if english { "Recycle Bin emptied." } else { "Đã làm trống Thùng rác." }.to_string() }
                else if english { format!("Could not empty Recycle Bin (code {hr}).") } else { format!("Không thể làm trống Thùng rác (mã {hr}).") }
            };
            #[cfg(not(windows))] let msg = if english { "Recycle Bin is only available on Windows." } else { "Chức năng Thùng rác chỉ hoạt động trên Windows." }.to_string();
            let _ = tx.send(WorkerMsg::Emptied(msg));
        });
    }

    fn inspect_protected_folders(&mut self) {
        if self.busy { return; }
        self.busy = true;
        self.status = if self.english { "Checking protected folder sizes…" } else { "Đang kiểm tra dung lượng thư mục được bảo vệ…" }.into();
        let tx = self.tx.clone();
        let english = self.english;
        thread::spawn(move || { let _ = tx.send(WorkerMsg::Inspected(protected_folder_size_report(english))); });
    }
}

fn format_size(n: u64) -> String {
    const U: [&str; 5] = ["B", "KB", "MB", "GB", "TB"];
    let mut v = n as f64; let mut i = 0;
    while v >= 1024.0 && i < U.len()-1 { v /= 1024.0; i += 1; }
    format!("{v:.1} {}", U[i])
}

fn risk_label(risk: Risk, english: bool) -> &'static str {
    match (risk, english) {
        (Risk::Normal, true) => "Normal", (Risk::Warning, true) => "Warning", (Risk::Dangerous, true) => "Dangerous",
        (Risk::Normal, false) => "Bình thường", (Risk::Warning, false) => "Cần xem lại", (Risk::Dangerous, false) => "Rủi ro cao",
    }
}

fn risk_color(risk: Risk) -> egui::Color32 {
    match risk {
        Risk::Normal => egui::Color32::from_rgb(36, 139, 91),
        Risk::Warning => egui::Color32::from_rgb(168, 115, 16),
        Risk::Dangerous => egui::Color32::from_rgb(190, 58, 65),
    }
}

fn risk_fill(risk: Risk) -> egui::Color32 {
    match risk {
        Risk::Normal => egui::Color32::from_rgb(229, 246, 237),
        Risk::Warning => egui::Color32::from_rgb(255, 245, 218),
        Risk::Dangerous => egui::Color32::from_rgb(253, 232, 233),
    }
}

impl eframe::App for CleanerApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        if !self.font_loaded {
            let mut fonts = egui::FontDefinitions::default();
            fonts.font_data.insert("noto_sans".to_owned(), egui::FontData::from_static(include_bytes!("../assets/NotoSans.ttf")).into());
            fonts.families.entry(egui::FontFamily::Proportional).or_default().insert(0, "noto_sans".to_owned());
            fonts.families.entry(egui::FontFamily::Monospace).or_default().push("noto_sans".to_owned());
            ctx.set_fonts(fonts);
            let mut style = (*ctx.style()).clone();
            style.visuals = egui::Visuals::light();
            style.visuals.panel_fill = egui::Color32::from_rgb(246, 248, 252);
            style.visuals.window_fill = egui::Color32::WHITE;
            style.visuals.extreme_bg_color = egui::Color32::from_rgb(250, 251, 253);
            style.visuals.selection.bg_fill = egui::Color32::from_rgb(70, 111, 235);
            style.visuals.widgets.inactive.bg_fill = egui::Color32::from_rgb(236, 241, 250);
            style.visuals.widgets.hovered.bg_fill = egui::Color32::from_rgb(222, 232, 250);
            style.visuals.widgets.active.bg_fill = egui::Color32::from_rgb(70, 111, 235);
            style.visuals.widgets.noninteractive.bg_fill = egui::Color32::WHITE;
            style.spacing.item_spacing = egui::vec2(12.0, 10.0);
            ctx.set_style(style);
            self.font_loaded = true;
        }
        while let Ok(msg) = self.rx.try_recv() {
            self.busy = false;
            match msg { WorkerMsg::Scan(items, status) => { self.scanning = false; self.items = items; self.selected.clear(); self.status = status; self.navigate(Page::Results); },
                WorkerMsg::Deleted(n, status) => { self.status = status; if n > 0 { self.start_scan(false); } },
                WorkerMsg::Emptied(status) => self.status = status,
                WorkerMsg::Inspected(report) => { self.protected_report = report; self.status = if self.english { "Protected folder size check complete." } else { "Đã kiểm tra dung lượng thư mục được bảo vệ." }.into(); }
            }
        }
        egui::SidePanel::left("app-sidebar").resizable(false).exact_width(205.0)
            .frame(egui::Frame::new().fill(egui::Color32::from_rgb(26, 36, 56)).inner_margin(egui::Margin::same(16)))
            .show(ctx, |ui| {
                ui.visuals_mut().override_text_color = Some(egui::Color32::from_rgb(229, 235, 245));
                ui.visuals_mut().widgets.inactive.bg_fill = egui::Color32::TRANSPARENT;
                ui.visuals_mut().widgets.hovered.bg_fill = egui::Color32::from_rgb(46, 61, 88);
                ui.visuals_mut().selection.bg_fill = egui::Color32::from_rgb(65, 102, 200);
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    ui.label(egui::RichText::new("CN").size(15.0).strong().color(egui::Color32::WHITE)
                        .background_color(egui::Color32::from_rgb(83, 122, 245)));
                    ui.vertical(|ui| {
                        ui.label(egui::RichText::new("ClearNest").size(19.0).strong().color(egui::Color32::WHITE));
                        ui.label(egui::RichText::new(if self.english { "WINDOWS CLEANER" } else { "DỌN DẸP WINDOWS" }).size(9.0).color(egui::Color32::from_rgb(166, 179, 203)));
                    });
                });
                ui.add_space(26.0);
                ui.label(egui::RichText::new(if self.english { "WORKSPACE" } else { "KHÔNG GIAN" }).size(10.0).strong().color(egui::Color32::from_rgb(150, 164, 189)));
                ui.add_space(8.0);
                for (page, vi, en) in [(Page::Home, "01   Tổng quan", "01   Overview"), (Page::Options, "02   Tùy chọn", "02   Options"), (Page::Results, "03   Kết quả", "03   Results")] {
                    if ui.selectable_label(self.page == page, if self.english { en } else { vi }).clicked() { self.navigate(page); }
                }
                ui.with_layout(egui::Layout::bottom_up(egui::Align::LEFT), |ui| {
                    ui.label(egui::RichText::new(if self.english { "Local-only • No telemetry" } else { "Xử lý trên máy • Không telemetry" }).size(10.0).color(egui::Color32::from_rgb(150, 164, 189)));
                    ui.add_space(6.0);
                    if ui.button(if self.english { "English / Tiếng Việt" } else { "Tiếng Việt / English" }).clicked() {
                        self.english = !self.english;
                        if self.items.is_empty() && !self.busy {
                            self.status = if self.english { "Choose what to scan. Files are deleted only after you select and confirm." } else { "Chọn mục cần quét. Tệp sẽ chỉ bị xóa sau khi bạn chọn và xác nhận." }.into();
                        }
                    }
                });
            });
        egui::CentralPanel::default().show(ctx, |ui| {
            ui.horizontal(|ui| {
                if ui.add_enabled(!self.back_stack.is_empty(), egui::Button::new(if self.english { "← Back" } else { "← Quay lại" })).clicked() { self.go_back(); }
                if ui.add_enabled(!self.forward_stack.is_empty(), egui::Button::new(if self.english { "Forward →" } else { "Tiến tới →" })).clicked() { self.go_forward(); }
                if ui.add_enabled(self.scanning, egui::Button::new(if self.english { "■ Stop" } else { "■ Dừng" })).clicked() {
                    self.cancel_scan.store(true, Ordering::Relaxed);
                    self.status = if self.english { "Stopping scan…" } else { "Đang dừng quét…" }.into();
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.label(egui::RichText::new(if self.english { "Ready to scan" } else { "Sẵn sàng quét" }).color(egui::Color32::from_rgb(90, 105, 128)));
                });
            });
            ui.separator();
            ui.add_space(12.0);
            match self.page {
                Page::Home => {
                    ui.heading(egui::RichText::new(if self.english { "Clean up your PC" } else { "Dọn dẹp máy tính" }).size(27.0).strong());
                    ui.label(if self.english { "Choose what to scan. Nothing is removed until you review and confirm." } else { "Chọn nội dung cần quét. Ứng dụng chỉ xóa sau khi bạn xem lại và xác nhận." });
                    ui.add_space(12.0);
                    let card_style = ui.style().clone();
                    ui.columns(2, |columns| {
                        egui::Frame::group(&card_style).show(&mut columns[0], |ui| {
                            ui.heading(if self.english { "Cache cleanup" } else { "Dọn cache" });
                            ui.label(if self.english { "Temporary files and browser caches" } else { "Tệp tạm và cache trình duyệt" });
                            ui.label(if self.english { "Optional user app and developer caches can be selected in Options." } else { "Có thể bật thêm cache ứng dụng và công cụ lập trình trong Tùy chọn." });
                            if ui.add_enabled(!self.busy, egui::Button::new(if self.english { "Scan selected caches" } else { "Quét các cache đã chọn" })).clicked() { self.start_scan(false); }
                        });
                        egui::Frame::group(&card_style).show(&mut columns[1], |ui| {
                            ui.heading(if self.english { "Large files" } else { "Tệp dung lượng lớn" });
                            ui.label(if self.english { "Choose a folder. Files larger than 500 MB are listed." } else { "Chọn thư mục để tìm tệp từ 500 MB trở lên." });
                            if let Some(folder) = &self.folder { ui.small(folder.display().to_string()); }
                            if ui.add_enabled(!self.busy, egui::Button::new(if self.english { "Choose folder and scan" } else { "Chọn thư mục và quét" })).clicked() {
                                if let Some(p) = rfd::FileDialog::new().pick_folder() { self.folder = Some(p); self.start_scan(true); }
                            }
                        });
                    });
                    ui.add_space(8.0);
                    egui::Frame::group(ui.style()).show(ui, |ui| {
                        ui.horizontal(|ui| {
                            ui.vertical(|ui| {
                                ui.strong(if self.english { "Recycle Bin" } else { "Thùng rác" });
                                ui.label(if self.english { "Permanently remove all items currently in the Recycle Bin." } else { "Xóa vĩnh viễn toàn bộ nội dung hiện có trong Thùng rác." });
                            });
                            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                if ui.button(if self.english { "Empty…" } else { "Làm trống…" }).clicked() { self.confirm_recycle = true; }
                            });
                        });
                    });
                    ui.add_space(8.0);
                    ui.label(&self.status);
                }
                Page::Options => {
                    ui.heading(egui::RichText::new(if self.english { "User data cleanup" } else { "Dọn dữ liệu người dùng" }).size(27.0).strong());
                    ui.label(if self.english { "Scan focuses on caches and files stored in your Windows user profile." } else { "Quét tập trung vào cache và tệp nằm trong hồ sơ người dùng Windows." });
                    ui.add_space(10.0);
                    egui::Frame::group(ui.style()).show(ui, |ui| {
                        ui.horizontal(|ui| {
                            ui.checkbox(&mut self.scan_app_caches, if self.english { "Include user app caches" } else { "Quét cache ứng dụng người dùng" });
                        });
                        ui.label(if self.english { "Discord, Slack, Microsoft Teams and Visual Studio Code: Cache, Code Cache, GPUCache and other known disposable render caches." } else { "Discord, Slack, Microsoft Teams và Visual Studio Code: Cache, Code Cache, GPUCache cùng một số cache hiển thị có thể tạo lại." });
                    });
                    ui.add_space(8.0);
                    egui::Frame::group(ui.style()).show(ui, |ui| {
                        ui.checkbox(&mut self.scan_dev_caches, if self.english { "Include developer and package-manager caches" } else { "Quét cache công cụ lập trình và quản lý gói" });
                        ui.label(if self.english { "npm cache, Yarn cache, Python pip cache and the .NET NuGet HTTP cache." } else { "Cache npm, Yarn, Python pip và cache HTTP NuGet của .NET." });
                        ui.label(if self.english { "Installed global packages and NuGet's global package store are not scanned." } else { "Không quét package npm global đã cài hoặc kho package NuGet toàn cục." });
                    });
                    ui.add_space(8.0);
                    egui::ComboBox::from_label(if self.english { "Additional cleanup folders (optional)" } else { "Thư mục dọn dẹp bổ sung (tùy chọn)" })
                        .selected_text(if self.english { "Choose extra cache and log groups" } else { "Chọn thêm nhóm cache và log" })
                        .show_ui(ui, |ui| {
                            ui.checkbox(&mut self.scan_thumbnail_cache, if self.english { "Windows thumbnail and icon cache" } else { "Cache ảnh thu nhỏ và biểu tượng Windows" });
                            ui.checkbox(&mut self.scan_shader_cache, if self.english { "DirectX / NVIDIA / AMD shader caches" } else { "Cache shader DirectX / NVIDIA / AMD" });
                            ui.checkbox(&mut self.scan_old_app_logs, if self.english { "Known app logs older than 30 days" } else { "Log ứng dụng đã biết, cũ hơn 30 ngày" });
                            ui.checkbox(&mut self.scan_old_dumps, if self.english { "App crash dumps older than 30 days" } else { "Tệp dump ứng dụng cũ hơn 30 ngày" });
                        });
                    ui.label(if self.english { "Caches can be rebuilt. Old logs and crash dumps may contain useful troubleshooting details." } else { "Cache có thể được tạo lại. Log và dump cũ có thể chứa thông tin hữu ích để tìm lỗi." });
                    ui.add_space(8.0);
                    egui::Frame::group(ui.style()).show(ui, |ui| {
                        ui.strong(if self.english { "Always included" } else { "Luôn được quét" });
                        ui.label(if self.english { "User TEMP and browser profile caches. Windows, Program Files, ProgramData and .sys files are excluded." } else { "TEMP của người dùng và cache hồ sơ trình duyệt. Loại trừ Windows, Program Files, ProgramData và tệp .sys." });
                    });
                    ui.add_space(8.0);
                    egui::Frame::group(ui.style()).show(ui, |ui| {
                        let mut inspect = self.inspect_protected_folders;
                        if ui.checkbox(&mut inspect, if self.english { "Inspect protected Windows folder sizes (read-only)" } else { "Kiểm tra dung lượng thư mục Windows được bảo vệ (chỉ đọc)" }).changed() {
                            if inspect { self.confirm_protected_inspection = true; }
                            else { self.inspect_protected_folders = false; self.protected_report.clear(); }
                        }
                        ui.colored_label(egui::Color32::from_rgb(190, 70, 45), egui::RichText::new(if self.english { "Warning: these folders cannot be cleaned by this app" } else { "Cảnh báo: ứng dụng không xóa các thư mục này" }).strong());
                        ui.label(if self.english { "Windows.old, Windows\\WinSxS, and Windows\\Installer contain rollback, servicing, and installer data. This option only calculates their sizes; it never adds their files to scan results or deletion." } else { "Windows.old, Windows\\WinSxS và Windows\\Installer chứa dữ liệu khôi phục, bảo trì và cài đặt. Tùy chọn này chỉ tính dung lượng; không đưa tệp vào kết quả quét hoặc danh sách xóa." });
                        if !self.protected_report.is_empty() { ui.small(&self.protected_report); }
                        if self.inspect_protected_folders && ui.add_enabled(!self.busy, egui::Button::new(if self.english { "Check sizes now" } else { "Kiểm tra dung lượng" })).clicked() { self.inspect_protected_folders(); }
                    });
                    ui.add_space(12.0);
                    ui.horizontal(|ui| {
                        if ui.add_enabled(!self.busy, egui::Button::new(if self.english { "Scan selected locations" } else { "Quét vị trí đã chọn" })).clicked() { self.start_scan(false); }
                        if ui.button(if self.english { "Back to cleanup" } else { "Về trang dọn dẹp" }).clicked() { self.navigate(Page::Home); }
                    });
                    ui.label(&self.status);
                }
                Page::Results => {
                    ui.heading(egui::RichText::new(if self.english { "Scan results" } else { "Kết quả quét" }).size(27.0).strong());
                    ui.label(&self.status);
                    ui.add_space(6.0);
                    ui.horizontal_wrapped(|ui| {
                        ui.label(if self.english { "Quick select by review level:" } else { "Chọn nhanh theo mức đánh giá:" });
                        for risk in [Risk::Normal, Risk::Warning, Risk::Dangerous] {
                            let count = self.items.iter().filter(|item| item.risk == risk).count();
                            let selected = self.items.iter().enumerate().filter(|(i,item)| item.risk == risk && self.selected.contains(i)).count();
                            let title = format!("{}  {selected}/{count}", risk_label(risk, self.english));
                            if ui.add(egui::Button::new(egui::RichText::new(title).color(risk_color(risk))).fill(risk_fill(risk))).clicked() {
                                self.quick_select_risk(risk);
                            }
                        }
                    });
                    ui.small(if self.english { "Normal = recognized cache • Warning = temp or old crash report • Dangerous = large user files that may contain personal data." } else { "Bình thường = cache đã nhận diện • Cần xem lại = tệp tạm hoặc dump cũ • Rủi ro cao = tệp lớn có thể chứa dữ liệu cá nhân." });
                    ui.horizontal(|ui| {
                        if ui.button(if self.english { "Select all" } else { "Chọn tất cả" }).clicked() { self.selected = (0..self.items.len()).collect(); }
                        if ui.button(if self.english { "Clear selection" } else { "Bỏ chọn" }).clicked() { self.selected.clear(); }
                        let size: u64 = self.selected.iter().filter_map(|i| self.items.get(*i)).map(|i| i.size).sum();
                        ui.label(if self.english { format!("{} files selected • {}", self.selected.len(), format_size(size)) } else { format!("Đã chọn {} tệp • {}", self.selected.len(), format_size(size)) });
                        if ui.add_enabled(!self.busy && !self.selected.is_empty(), egui::Button::new(if self.english { "Delete permanently…" } else { "Xóa vĩnh viễn…" })).clicked() { self.confirm_delete = true; }
                    });
                    egui::ScrollArea::vertical().auto_shrink([false; 2]).show(ui, |ui| {
                        egui::Grid::new("files").striped(true).num_columns(4).show(ui, |ui| {
                            ui.strong(if self.english { "Select" } else { "Chọn" }); ui.strong(if self.english { "Size" } else { "Dung lượng" });
                            ui.strong(if self.english { "Review" } else { "Đánh giá" }); ui.strong(if self.english { "Location" } else { "Vị trí" }); ui.end_row();
                            for (i, item) in self.items.iter().enumerate() {
                                let mut checked = self.selected.contains(&i);
                                if ui.checkbox(&mut checked, "").changed() { if checked { self.selected.insert(i); } else { self.selected.remove(&i); } }
                                ui.label(format_size(item.size));
                                ui.colored_label(risk_color(item.risk), risk_label(item.risk, self.english));
                                ui.label(format!("{}  [{}]", item.path.display(), item.group)); ui.end_row();
                            }
                        });
                    });
                }
            }
        });
        if self.confirm_delete { egui::Window::new(if self.english { "Confirm permanent deletion" } else { "Xác nhận xóa vĩnh viễn" }).collapsible(false).resizable(false).show(ctx, |ui| {
            let bytes: u64 = self.selected.iter().filter_map(|i| self.items.get(*i)).map(|x| x.size).sum();
            ui.label(if self.english { format!("You are about to permanently delete {} files ({}). They cannot be restored from the Recycle Bin.", self.selected.len(), format_size(bytes)) } else { format!("Bạn sắp xóa vĩnh viễn {} tệp ({}). Không thể khôi phục qua Thùng rác.", self.selected.len(), format_size(bytes)) });
            ui.horizontal(|ui| { if ui.button(if self.english { "Cancel" } else { "Hủy" }).clicked() { self.confirm_delete = false; } if ui.button(if self.english { "Delete permanently" } else { "Xóa vĩnh viễn" }).clicked() { self.delete_selected(); } });
        }); }
        if self.confirm_recycle { egui::Window::new(if self.english { "Empty Recycle Bin" } else { "Làm trống Thùng rác" }).collapsible(false).resizable(false).show(ctx, |ui| {
            ui.label(if self.english { "This permanently deletes everything currently in the Windows Recycle Bin." } else { "Thao tác này xóa vĩnh viễn toàn bộ nội dung Thùng rác của Windows." });
            ui.horizontal(|ui| { if ui.button(if self.english { "Cancel" } else { "Hủy" }).clicked() { self.confirm_recycle = false; } if ui.button(if self.english { "Empty permanently" } else { "Làm trống vĩnh viễn" }).clicked() { self.empty_recycle_bin(); } });
        }); }
        if self.confirm_protected_inspection { egui::Window::new(if self.english { "Protected folders warning" } else { "Cảnh báo thư mục được bảo vệ" }).collapsible(false).resizable(false).show(ctx, |ui| {
            ui.colored_label(egui::Color32::from_rgb(190, 70, 45), egui::RichText::new(if self.english { "Windows.old, WinSxS, and Installer contain critical system data." } else { "Windows.old, WinSxS và Installer chứa dữ liệu hệ thống quan trọng." }).strong());
            ui.label(if self.english { "The app will only calculate folder sizes. It will not scan files into cleanup results or delete anything. Use Windows Storage settings or supported servicing tools to manage these folders." } else { "Ứng dụng chỉ tính dung lượng thư mục. Không đưa tệp vào kết quả dọn dẹp và không xóa dữ liệu. Hãy dùng Cài đặt Bộ nhớ Windows hoặc công cụ bảo trì được hỗ trợ để quản lý các thư mục này." });
            ui.horizontal(|ui| {
                if ui.button(if self.english { "Cancel" } else { "Hủy" }).clicked() { self.confirm_protected_inspection = false; }
                if ui.button(if self.english { "Continue with size check" } else { "Tiếp tục kiểm tra dung lượng" }).clicked() { self.confirm_protected_inspection = false; self.inspect_protected_folders = true; self.inspect_protected_folders(); }
            });
        }); }
        if self.busy { ctx.request_repaint_after(std::time::Duration::from_millis(150)); }
    }
}

fn app_icon() -> egui::IconData {
    const SIZE: usize = 64;
    let mut rgba = vec![0_u8; SIZE * SIZE * 4];
    for y in 0..SIZE { for x in 0..SIZE {
        let cx = x.clamp(11, 53) as f32;
        let cy = y.clamp(11, 53) as f32;
        let dx = x as f32 - cx;
        let dy = y as f32 - cy;
        if dx * dx + dy * dy <= 11.0 * 11.0 {
            let i = (y * SIZE + x) * 4;
            let t = (x + y) as f32 / 126.0;
            rgba[i] = (62.0 + 24.0 * t) as u8;
            rgba[i + 1] = (99.0 + 23.0 * t) as u8;
            rgba[i + 2] = 220;
            rgba[i + 3] = 255;
        }
    }}
    let mut paint_line = |x0: f32, y0: f32, x1: f32, y1: f32, thickness: f32, color: [u8; 4]| {
        let vx = x1 - x0; let vy = y1 - y0; let len2 = vx * vx + vy * vy;
        for y in 0..SIZE { for x in 0..SIZE {
            let px = x as f32 - x0; let py = y as f32 - y0;
            let t = ((px * vx + py * vy) / len2).clamp(0.0, 1.0);
            let dx = x0 + t * vx - x as f32; let dy = y0 + t * vy - y as f32;
            if dx * dx + dy * dy <= thickness * thickness {
                let i = (y * SIZE + x) * 4; rgba[i..i+4].copy_from_slice(&color);
            }
        }}
    };
    // Mint check mark and a small sparkle on the blue rounded tile.
    paint_line(17.0, 33.0, 27.0, 43.0, 3.8, [201, 255, 232, 255]);
    paint_line(27.0, 43.0, 47.0, 21.0, 3.8, [201, 255, 232, 255]);
    for y in 0..SIZE { for x in 0..SIZE {
        let d = (x as f32 - 47.0).abs() + (y as f32 - 15.0).abs();
        if d <= 5.0 {
            let i = (y * SIZE + x) * 4; rgba[i..i+4].copy_from_slice(&[255, 255, 255, 255]);
        }
    }}
    egui::IconData { rgba, width: SIZE as u32, height: SIZE as u32 }
}

fn main() -> eframe::Result {
    let options = eframe::NativeOptions { viewport: egui::ViewportBuilder::default().with_inner_size([1000.0, 700.0]).with_min_inner_size([760.0, 520.0]).with_icon(app_icon()), ..Default::default() };
    eframe::run_native("Windows Cleaner / Dọn dẹp Windows", options, Box::new(|_| Ok(Box::<CleanerApp>::default())))
}
