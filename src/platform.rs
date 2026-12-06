//! Thin wrappers around Windows-only APIs, with harmless fallbacks elsewhere
//! so the crate still builds and its tests run on other platforms.

use std::{fs::Metadata, path::Path};

/// Result of asking Windows how much is in the Recycle Bin.
#[derive(Clone, Copy, Debug)]
pub struct RecycleBinInfo {
    pub items: u64,
    pub bytes: u64,
}

#[derive(Clone, Copy, Debug)]
// Each platform constructs only some of these variants.
#[allow(dead_code)]
pub enum EmptyOutcome {
    Emptied,
    AlreadyEmpty,
    Failed(i32),
    Unsupported,
}

/// True for files that must never be listed: cloud-only placeholders (deleting them
/// would also delete the copy in OneDrive) and files with the System attribute.
#[cfg(windows)]
pub fn is_cloud_or_system_file(meta: &Metadata) -> bool {
    use std::os::windows::fs::MetadataExt;
    const FILE_ATTRIBUTE_SYSTEM: u32 = 0x4;
    const FILE_ATTRIBUTE_OFFLINE: u32 = 0x1000;
    const FILE_ATTRIBUTE_RECALL_ON_OPEN: u32 = 0x4_0000;
    const FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS: u32 = 0x40_0000;
    meta.file_attributes()
        & (FILE_ATTRIBUTE_SYSTEM | FILE_ATTRIBUTE_OFFLINE | FILE_ATTRIBUTE_RECALL_ON_OPEN | FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS)
        != 0
}

#[cfg(not(windows))]
pub fn is_cloud_or_system_file(_meta: &Metadata) -> bool {
    false
}

#[cfg(windows)]
pub fn query_recycle_bin() -> Option<RecycleBinInfo> {
    use windows_sys::Win32::UI::Shell::{SHQueryRecycleBinW, SHQUERYRBINFO};
    let mut info = SHQUERYRBINFO { cbSize: std::mem::size_of::<SHQUERYRBINFO>() as u32, i64Size: 0, i64NumItems: 0 };
    // SAFETY: `info` is a properly sized, initialized struct; a null root means all drives.
    let hr = unsafe { SHQueryRecycleBinW(std::ptr::null(), &mut info) };
    (hr >= 0).then(|| RecycleBinInfo { items: info.i64NumItems.max(0) as u64, bytes: info.i64Size.max(0) as u64 })
}

#[cfg(not(windows))]
pub fn query_recycle_bin() -> Option<RecycleBinInfo> {
    None
}

#[cfg(windows)]
pub fn empty_recycle_bin() -> EmptyOutcome {
    use windows_sys::Win32::{
        Foundation::E_UNEXPECTED,
        UI::Shell::{SHEmptyRecycleBinW, SHERB_NOCONFIRMATION, SHERB_NOPROGRESSUI, SHERB_NOSOUND},
    };
    // SAFETY: null window and root are documented as valid (no owner, all drives).
    let hr =
        unsafe { SHEmptyRecycleBinW(std::ptr::null_mut(), std::ptr::null(), SHERB_NOCONFIRMATION | SHERB_NOPROGRESSUI | SHERB_NOSOUND) };
    if hr >= 0 {
        EmptyOutcome::Emptied
    } else if hr == E_UNEXPECTED {
        // Windows returns E_UNEXPECTED when the Recycle Bin is already empty.
        EmptyOutcome::AlreadyEmpty
    } else {
        EmptyOutcome::Failed(hr)
    }
}

#[cfg(not(windows))]
pub fn empty_recycle_bin() -> EmptyOutcome {
    EmptyOutcome::Unsupported
}

/// Opens File Explorer with the file selected.
#[cfg(windows)]
pub fn reveal_in_explorer(path: &Path) {
    use std::os::windows::process::CommandExt;
    // Explorer parses its own command line, so the path is quoted by hand.
    let _ = std::process::Command::new("explorer.exe").raw_arg(format!("/select,\"{}\"", path.display())).spawn();
}

#[cfg(not(windows))]
pub fn reveal_in_explorer(_path: &Path) {}

pub const CAN_REVEAL: bool = cfg!(windows);

/// Picks Vietnamese when Windows' display language is Vietnamese, English otherwise.
#[cfg(windows)]
pub fn prefers_english() -> bool {
    const LANG_VIETNAMESE: u16 = 0x2A;
    // SAFETY: no arguments, no side effects.
    let lang = unsafe { windows_sys::Win32::Globalization::GetUserDefaultUILanguage() };
    lang & 0x3FF != LANG_VIETNAMESE
}

#[cfg(not(windows))]
pub fn prefers_english() -> bool {
    !std::env::var("LANG").unwrap_or_default().to_ascii_lowercase().starts_with("vi")
}
