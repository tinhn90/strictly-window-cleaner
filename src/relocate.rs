//! Moving user folders and developer caches to another drive, the supported way:
//! user folders through the Known Folder API, caches through each tool's own setting.

use crate::{
    platform::{self, KnownFolder},
    scan::{self, Progress},
};
use std::{
    fs,
    path::{Path, PathBuf},
    sync::atomic::Ordering,
};
use walkdir::WalkDir;

/// Space kept free on the target drive on top of the data being moved.
const FREE_SPACE_MARGIN: u64 = 512 * 1024 * 1024;

pub fn default_folder_path(folder: KnownFolder) -> Option<PathBuf> {
    std::env::var_os("USERPROFILE").or_else(|| std::env::var_os("HOME")).map(|home| PathBuf::from(home).join(folder.folder_name()))
}

/// True when the path is inside a OneDrive folder. OneDrive's own "back up folders"
/// feature must be turned off before such a folder can be moved.
pub fn is_onedrive_path(path: &Path) -> bool {
    let candidate = path.to_string_lossy().to_lowercase();
    ["OneDrive", "OneDriveConsumer", "OneDriveCommercial"].iter().filter_map(std::env::var_os).any(|root| {
        let root = root.to_string_lossy().to_lowercase();
        !root.is_empty() && candidate.starts_with(&root)
    })
}

/// Size and file count of a folder, without following links.
pub fn folder_size(path: &Path) -> (u64, u64) {
    WalkDir::new(path)
        .follow_links(false)
        .into_iter()
        .filter_map(Result::ok)
        .filter(|entry| entry.file_type().is_file())
        .filter_map(|entry| entry.metadata().ok())
        .fold((0, 0), |(bytes, files), meta| (bytes + meta.len(), files + 1))
}

#[derive(Debug, PartialEq, Eq)]
pub enum MoveError {
    SameFolder,
    InsideSource,
    TargetNotEmpty(PathBuf),
    Protected,
    OneDrive,
    NotEnoughSpace { needed: u64, free: u64 },
    Copy(PathBuf, String),
    Cancelled,
    Commit(i32),
}

impl MoveError {
    pub fn describe(&self, english: bool) -> String {
        match (self, english) {
            (MoveError::SameFolder, true) => "The folder is already there.".into(),
            (MoveError::SameFolder, false) => "Thư mục đã ở vị trí này rồi.".into(),
            (MoveError::InsideSource, true) => "The new location cannot be inside the folder itself.".into(),
            (MoveError::InsideSource, false) => "Vị trí mới không được nằm bên trong chính thư mục đó.".into(),
            (MoveError::TargetNotEmpty(path), true) => format!("{} already exists and is not empty.", path.display()),
            (MoveError::TargetNotEmpty(path), false) => format!("{} đã tồn tại và có dữ liệu.", path.display()),
            (MoveError::Protected, true) => "Windows system folders cannot be used as the new location.".into(),
            (MoveError::Protected, false) => "Không thể dùng thư mục hệ thống Windows làm vị trí mới.".into(),
            (MoveError::OneDrive, true) => {
                "This folder is backed up by OneDrive. Turn off folder backup in OneDrive settings first.".into()
            }
            (MoveError::OneDrive, false) => {
                "Thư mục này đang được OneDrive sao lưu. Hãy tắt sao lưu thư mục trong cài đặt OneDrive trước.".into()
            }
            (MoveError::NotEnoughSpace { needed, free }, true) => {
                format!("Not enough space: {} needed, {} free.", scan::format_size(*needed), scan::format_size(*free))
            }
            (MoveError::NotEnoughSpace { needed, free }, false) => {
                format!("Không đủ dung lượng: cần {}, còn trống {}.", scan::format_size(*needed), scan::format_size(*free))
            }
            (MoveError::Copy(path, error), true) => format!("Could not copy {}: {error}. Nothing was changed.", path.display()),
            (MoveError::Copy(path, error), false) => format!("Không sao chép được {}: {error}. Chưa có gì bị thay đổi.", path.display()),
            (MoveError::Cancelled, true) => "Move cancelled. Nothing was changed.".into(),
            (MoveError::Cancelled, false) => "Đã hủy chuyển. Chưa có gì bị thay đổi.".into(),
            (MoveError::Commit(code), true) => {
                format!("Windows refused the new location (error 0x{:08X}). Nothing was changed.", *code as u32)
            }
            (MoveError::Commit(code), false) => {
                format!("Windows không chấp nhận vị trí mới (mã lỗi 0x{:08X}). Chưa có gì bị thay đổi.", *code as u32)
            }
        }
    }
}

#[derive(Debug, Default, PartialEq, Eq)]
pub struct MoveReport {
    pub bytes: u64,
    pub files: u64,
    /// Files that were copied but could not be removed from the old location (in use).
    pub left_behind: u64,
}

fn is_empty_dir(path: &Path) -> bool {
    fs::read_dir(path).map(|mut entries| entries.next().is_none()).unwrap_or(false)
}

fn lower(path: &Path) -> String {
    path.to_string_lossy().replace('\\', "/").trim_end_matches('/').to_lowercase()
}

fn is_inside(child: &Path, parent: &Path) -> bool {
    let (child, parent) = (lower(child), lower(parent));
    child == parent || child.starts_with(&(parent + "/"))
}

/// Checks that `source` can be moved to `target`, before anything is touched.
pub fn validate_move(source: &Path, target: &Path) -> Result<(), MoveError> {
    if lower(source) == lower(target) {
        return Err(MoveError::SameFolder);
    }
    if is_inside(target, source) {
        return Err(MoveError::InsideSource);
    }
    if scan::is_protected_system_path(target) {
        return Err(MoveError::Protected);
    }
    if is_onedrive_path(source) {
        return Err(MoveError::OneDrive);
    }
    if target.exists() && !is_empty_dir(target) {
        return Err(MoveError::TargetNotEmpty(target.to_path_buf()));
    }
    Ok(())
}

/// Copies everything in `source` to `target`, calls `commit` (which switches the
/// folder over), then removes the old copies. Until `commit` succeeds the source is
/// never modified, and on any failure the partial copy is removed again.
pub fn move_folder(
    source: &Path,
    target: &Path,
    progress: &Progress,
    commit: impl FnOnce(&Path) -> Result<(), i32>,
) -> Result<MoveReport, MoveError> {
    validate_move(source, target)?;
    let (needed, _) = folder_size(source);
    if let Some(free) = target.ancestors().find(|path| path.exists()).and_then(platform::free_space) {
        if free < needed + FREE_SPACE_MARGIN {
            return Err(MoveError::NotEnoughSpace { needed, free });
        }
    }
    let created_target = !target.exists();
    let undo = |error: MoveError| {
        if created_target {
            let _ = fs::remove_dir_all(target);
        } else if let Ok(entries) = fs::read_dir(target) {
            for entry in entries.flatten() {
                let _ = if entry.path().is_dir() { fs::remove_dir_all(entry.path()) } else { fs::remove_file(entry.path()) };
            }
        }
        error
    };
    fs::create_dir_all(target).map_err(|error| MoveError::Copy(target.to_path_buf(), error.to_string()))?;
    let mut report = MoveReport::default();
    let mut copied_files = Vec::new();
    for entry in WalkDir::new(source).follow_links(false).min_depth(1) {
        if progress.cancelled() {
            return Err(undo(MoveError::Cancelled));
        }
        let entry = match entry {
            Ok(entry) => entry,
            Err(error) => {
                let path = error.path().map(Path::to_path_buf).unwrap_or_else(|| source.to_path_buf());
                return Err(undo(MoveError::Copy(path, error.to_string())));
            }
        };
        let relative = entry.path().strip_prefix(source).expect("walkdir yields paths under the root");
        let destination = target.join(relative);
        let kind = entry.file_type();
        let result = if kind.is_dir() {
            fs::create_dir_all(&destination).map(|_| 0)
        } else if kind.is_file() {
            if let Ok(mut current) = progress.current.lock() {
                *current = entry.path().display().to_string();
            }
            fs::copy(entry.path(), &destination)
        } else {
            // Links and junctions are left where they are.
            continue;
        };
        match result {
            Ok(bytes) if kind.is_file() => {
                report.bytes += bytes;
                report.files += 1;
                progress.files.fetch_add(1, Ordering::Relaxed);
                progress.bytes.fetch_add(bytes, Ordering::Relaxed);
                copied_files.push(entry.path().to_path_buf());
            }
            Ok(_) => {}
            Err(error) => return Err(undo(MoveError::Copy(entry.path().to_path_buf(), error.to_string()))),
        }
    }
    commit(target).map_err(|code| undo(MoveError::Commit(code)))?;
    // The folder now lives at `target`. Remove the old copies; anything locked stays.
    for file in &copied_files {
        if fs::remove_file(file).is_err() {
            report.left_behind += 1;
        }
    }
    let mut dirs: Vec<PathBuf> = WalkDir::new(source)
        .follow_links(false)
        .contents_first(true)
        .into_iter()
        .filter_map(Result::ok)
        .filter(|entry| entry.file_type().is_dir())
        .map(walkdir::DirEntry::into_path)
        .collect();
    dirs.retain(|dir| dir != source);
    for dir in dirs {
        let _ = fs::remove_dir(dir);
    }
    let _ = fs::remove_dir(source);
    Ok(report)
}

// ---------------------------------------------------------------- Dev caches

/// Package-manager caches whose location can be changed with a user environment variable.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DevCache {
    Npm,
    Yarn,
    Pip,
    NuGet,
}

impl DevCache {
    pub const ALL: [DevCache; 4] = [DevCache::Npm, DevCache::Yarn, DevCache::Pip, DevCache::NuGet];

    pub fn name(self) -> &'static str {
        match self {
            DevCache::Npm => "npm cache",
            DevCache::Yarn => "Yarn cache",
            DevCache::Pip => "Python pip cache",
            DevCache::NuGet => "NuGet packages",
        }
    }

    pub fn env_var(self) -> &'static str {
        match self {
            DevCache::Npm => "npm_config_cache",
            DevCache::Yarn => "YARN_CACHE_FOLDER",
            DevCache::Pip => "PIP_CACHE_DIR",
            DevCache::NuGet => "NUGET_PACKAGES",
        }
    }

    pub fn folder_name(self) -> &'static str {
        match self {
            DevCache::Npm => "npm-cache",
            DevCache::Yarn => "yarn-cache",
            DevCache::Pip => "pip-cache",
            DevCache::NuGet => "nuget-packages",
        }
    }

    pub fn default_path(self) -> Option<PathBuf> {
        let local = std::env::var_os("LOCALAPPDATA").map(PathBuf::from);
        let profile = std::env::var_os("USERPROFILE").or_else(|| std::env::var_os("HOME")).map(PathBuf::from);
        match self {
            DevCache::Npm => local.map(|base| base.join("npm-cache")),
            DevCache::Yarn => local.map(|base| base.join("Yarn").join("Cache")),
            DevCache::Pip => local.map(|base| base.join("pip").join("Cache")),
            DevCache::NuGet => profile.map(|base| base.join(".nuget").join("packages")),
        }
    }

    /// The custom location, when the user has set one.
    pub fn custom_path(self) -> Option<PathBuf> {
        platform::user_env(self.env_var()).map(PathBuf::from)
    }

    pub fn current_path(self) -> Option<PathBuf> {
        self.custom_path().or_else(|| self.default_path())
    }
}

/// Points a cache at `new_location` (or back to its default with `None`).
/// Caches rebuild themselves, so files are not copied. When `delete_old` is set the
/// old cache folder is deleted afterwards and the freed bytes are returned.
pub fn set_cache_location(cache: DevCache, new_location: Option<&Path>, delete_old: bool) -> Result<u64, i32> {
    let old = cache.current_path();
    if let Some(location) = new_location {
        if scan::is_protected_system_path(location) {
            return Err(-1);
        }
        let _ = fs::create_dir_all(location);
    }
    platform::set_user_env(cache.env_var(), new_location.map(|path| path.to_string_lossy()).as_deref())?;
    let mut freed = 0;
    if let Some(old) = old {
        let unchanged = new_location.is_some_and(|new| lower(new) == lower(&old));
        if delete_old && !unchanged && old.is_dir() && !scan::is_protected_system_path(&old) {
            freed = folder_size(&old).0;
            if fs::remove_dir_all(&old).is_err() {
                freed = freed.saturating_sub(folder_size(&old).0);
            }
        }
    }
    Ok(freed)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("swc-move-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn moves_files_and_cleans_up_source() {
        let root = scratch("ok");
        let source = root.join("Documents");
        fs::create_dir_all(source.join("sub/deeper")).unwrap();
        fs::write(source.join("a.txt"), b"hello").unwrap();
        fs::write(source.join("sub/deeper/b.txt"), b"world!").unwrap();
        let target = root.join("D").join("Documents");
        let mut committed = None;
        let report = move_folder(&source, &target, &Progress::default(), |path| {
            committed = Some(path.to_path_buf());
            Ok(())
        })
        .unwrap();
        assert_eq!(report, MoveReport { bytes: 11, files: 2, left_behind: 0 });
        assert_eq!(committed.as_deref(), Some(target.as_path()));
        assert_eq!(fs::read(target.join("sub/deeper/b.txt")).unwrap(), b"world!");
        assert!(!source.exists());
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn failed_commit_keeps_source_and_removes_copy() {
        let root = scratch("fail");
        let source = root.join("Pictures");
        fs::create_dir_all(&source).unwrap();
        fs::write(source.join("photo.jpg"), b"jpg").unwrap();
        let target = root.join("new").join("Pictures");
        let result = move_folder(&source, &target, &Progress::default(), |_| Err(5));
        assert_eq!(result, Err(MoveError::Commit(5)));
        assert_eq!(fs::read(source.join("photo.jpg")).unwrap(), b"jpg");
        assert!(!target.exists());
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn rejects_unsafe_targets() {
        let root = scratch("validate");
        let source = root.join("Videos");
        fs::create_dir_all(&source).unwrap();
        assert_eq!(validate_move(&source, &source), Err(MoveError::SameFolder));
        assert_eq!(validate_move(&source, &source.join("inner")), Err(MoveError::InsideSource));
        let busy = root.join("busy");
        fs::create_dir_all(&busy).unwrap();
        fs::write(busy.join("x"), b"x").unwrap();
        assert_eq!(validate_move(&source, &busy), Err(MoveError::TargetNotEmpty(busy.clone())));
        assert!(validate_move(&source, &root.join("fresh")).is_ok());
        fs::remove_dir_all(root).unwrap();
    }
}
