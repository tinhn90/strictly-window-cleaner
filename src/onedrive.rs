//! OneDrive "Free up space": turns downloaded OneDrive files back into online-only
//! placeholders. The files stay in OneDrive and download again when opened.
//! Uses the documented attributes through Windows' own `attrib.exe`:
//! `+U` (unpinned, online-only) and `-P` (not "Always keep on this device").

use crate::{admin, platform};
use std::path::{Path, PathBuf};
use walkdir::WalkDir;

/// The OneDrive folders of the current user (personal and work or school).
pub fn roots() -> Vec<PathBuf> {
    let mut roots: Vec<PathBuf> = Vec::new();
    for name in ["OneDrive", "OneDriveConsumer", "OneDriveCommercial"] {
        if let Some(path) = std::env::var_os(name).filter(|value| !value.is_empty()).map(PathBuf::from) {
            if path.is_dir() && !roots.contains(&path) {
                roots.push(path);
            }
        }
    }
    roots
}

fn normalize(path: &Path) -> String {
    path.to_string_lossy().replace('/', "\\").trim_end_matches('\\').to_lowercase()
}

/// True when `folder` is a OneDrive folder or inside one.
pub fn is_inside_onedrive(folder: &Path, roots: &[PathBuf]) -> bool {
    let path = normalize(folder);
    roots.iter().map(|root| normalize(root)).any(|root| !root.is_empty() && (path == root || path.starts_with(&(root + "\\"))))
}

/// Bytes of OneDrive files that are stored on this PC (not online-only), and how many.
pub fn local_size(folder: &Path) -> (u64, u64) {
    let (mut bytes, mut files) = (0, 0);
    for entry in WalkDir::new(folder).follow_links(false).into_iter().filter_map(Result::ok) {
        if !entry.file_type().is_file() {
            continue;
        }
        let Ok(meta) = entry.metadata() else { continue };
        if !platform::is_cloud_placeholder(&meta) {
            bytes += platform::size_on_disk(entry.path(), &meta);
            files += 1;
        }
    }
    (bytes, files)
}

/// Marks every file in `folder` as online-only. OneDrive then removes the local
/// copies in the background, which can take a few minutes.
pub fn free_up(folder: &Path) -> Result<(), String> {
    if !is_inside_onedrive(folder, &roots()) {
        return Err("not a OneDrive folder".into());
    }
    let pattern = folder.join("*");
    let pattern = pattern.to_string_lossy();
    admin::run_hidden(&admin::system32("attrib.exe"), &["+U", "-P", &pattern, "/S", "/D"])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_folders_inside_onedrive_are_accepted() {
        let roots = vec![PathBuf::from(r"C:\Users\me\OneDrive"), PathBuf::from(r"C:\Users\me\OneDrive - Contoso")];
        assert!(is_inside_onedrive(Path::new(r"C:\Users\me\OneDrive"), &roots));
        assert!(is_inside_onedrive(Path::new(r"c:\users\me\onedrive\Pictures\2020"), &roots));
        assert!(is_inside_onedrive(Path::new(r"C:\Users\me\OneDrive - Contoso\Docs"), &roots));
        assert!(!is_inside_onedrive(Path::new(r"C:\Users\me\OneDriveBackup"), &roots));
        assert!(!is_inside_onedrive(Path::new(r"C:\Users\me\Documents"), &roots));
        assert!(free_up(Path::new(r"C:\Users\me\Documents")).is_err());
    }
}
