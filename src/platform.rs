//! Thin wrappers around Windows-only APIs, with harmless fallbacks elsewhere
//! so the crate still builds and its tests run on other platforms.

use std::{
    fs::Metadata,
    path::{Path, PathBuf},
};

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

/// True for OneDrive "online-only" placeholders, which take no space on the local disk.
#[cfg(windows)]
pub fn is_cloud_placeholder(meta: &Metadata) -> bool {
    use std::os::windows::fs::MetadataExt;
    const FILE_ATTRIBUTE_OFFLINE: u32 = 0x1000;
    const FILE_ATTRIBUTE_RECALL_ON_OPEN: u32 = 0x4_0000;
    const FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS: u32 = 0x40_0000;
    meta.file_attributes() & (FILE_ATTRIBUTE_OFFLINE | FILE_ATTRIBUTE_RECALL_ON_OPEN | FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS) != 0
}

#[cfg(not(windows))]
pub fn is_cloud_placeholder(_meta: &Metadata) -> bool {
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

#[cfg(windows)]
fn wide(text: impl AsRef<std::ffi::OsStr>) -> Vec<u16> {
    use std::os::windows::ffi::OsStrExt;
    text.as_ref().encode_wide().chain(std::iter::once(0)).collect()
}

/// Opens a folder (or a `ms-settings:` page) in File Explorer.
#[cfg(windows)]
pub fn open_in_explorer(target: &str) {
    use std::os::windows::process::CommandExt;
    let _ = std::process::Command::new("explorer.exe").raw_arg(format!("\"{target}\"")).spawn();
}

#[cfg(not(windows))]
pub fn open_in_explorer(_target: &str) {}

// ------------------------------------------------------------- Recycle Bin

/// Moves a file or folder to the Recycle Bin. If Windows cannot recycle it (for example
/// because it is larger than the Recycle Bin), Windows asks before deleting it for good.
#[cfg(windows)]
pub fn move_to_recycle_bin(path: &Path) -> Result<(), i32> {
    use windows_sys::Win32::UI::Shell::{
        SHFileOperationW, FOF_ALLOWUNDO, FOF_NOCONFIRMATION, FOF_NOERRORUI, FOF_SILENT, FOF_WANTNUKEWARNING, FO_DELETE, SHFILEOPSTRUCTW,
    };
    // pFrom is a list of paths ended by an extra NUL.
    let mut from = wide(path);
    from.push(0);
    let mut op = SHFILEOPSTRUCTW {
        hwnd: std::ptr::null_mut(),
        wFunc: FO_DELETE,
        pFrom: from.as_ptr(),
        pTo: std::ptr::null(),
        fFlags: (FOF_ALLOWUNDO | FOF_NOCONFIRMATION | FOF_WANTNUKEWARNING | FOF_SILENT | FOF_NOERRORUI) as u16,
        fAnyOperationsAborted: 0,
        hNameMappings: std::ptr::null_mut(),
        lpszProgressTitle: std::ptr::null(),
    };
    // SAFETY: `op` is fully initialized and `from` outlives the call.
    let result = unsafe { SHFileOperationW(&mut op) };
    if result == 0 && op.fAnyOperationsAborted == 0 {
        Ok(())
    } else {
        Err(if result == 0 { -1 } else { result })
    }
}

#[cfg(not(windows))]
pub fn move_to_recycle_bin(_path: &Path) -> Result<(), i32> {
    Err(-1)
}

// ------------------------------------------------------------------ Drives

#[derive(Clone, Debug)]
pub struct DriveInfo {
    pub root: PathBuf,
    pub total: u64,
    pub free: u64,
}

/// Free bytes available to the current user on the drive holding `path`.
#[cfg(windows)]
pub fn free_space(path: &Path) -> Option<u64> {
    use windows_sys::Win32::Storage::FileSystem::GetDiskFreeSpaceExW;
    let path = wide(path);
    let (mut free, mut total, mut total_free) = (0u64, 0u64, 0u64);
    // SAFETY: valid NUL-terminated path and out-pointers.
    let ok = unsafe { GetDiskFreeSpaceExW(path.as_ptr(), &mut free, &mut total, &mut total_free) };
    (ok != 0).then_some(free)
}

#[cfg(not(windows))]
pub fn free_space(_path: &Path) -> Option<u64> {
    None
}

/// Fixed and removable drives with their size and free space.
#[cfg(windows)]
pub fn drives() -> Vec<DriveInfo> {
    use windows_sys::Win32::Storage::FileSystem::{GetDiskFreeSpaceExW, GetDriveTypeW, GetLogicalDrives};
    const DRIVE_REMOVABLE: u32 = 2;
    const DRIVE_FIXED: u32 = 3;
    // SAFETY: no arguments.
    let mask = unsafe { GetLogicalDrives() };
    let mut drives = Vec::new();
    for index in 0..26u32 {
        if mask & (1 << index) == 0 {
            continue;
        }
        let root = format!("{}:\\", (b'A' + index as u8) as char);
        let root_wide = wide(&root);
        // SAFETY: valid NUL-terminated root path.
        let kind = unsafe { GetDriveTypeW(root_wide.as_ptr()) };
        if kind != DRIVE_FIXED && kind != DRIVE_REMOVABLE {
            continue;
        }
        let (mut free, mut total, mut total_free) = (0u64, 0u64, 0u64);
        // SAFETY: valid path and out-pointers.
        if unsafe { GetDiskFreeSpaceExW(root_wide.as_ptr(), &mut free, &mut total, &mut total_free) } != 0 {
            drives.push(DriveInfo { root: PathBuf::from(root), total, free });
        }
    }
    drives
}

#[cfg(not(windows))]
pub fn drives() -> Vec<DriveInfo> {
    Vec::new()
}

// ---------------------------------------------------------- Known folders

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum KnownFolder {
    Desktop,
    Documents,
    Downloads,
    Music,
    Pictures,
    Videos,
}

impl KnownFolder {
    pub const ALL: [KnownFolder; 6] = [
        KnownFolder::Desktop,
        KnownFolder::Documents,
        KnownFolder::Downloads,
        KnownFolder::Pictures,
        KnownFolder::Music,
        KnownFolder::Videos,
    ];

    /// Folder name inside the user profile, used for the default and new locations.
    pub fn folder_name(self) -> &'static str {
        match self {
            KnownFolder::Desktop => "Desktop",
            KnownFolder::Documents => "Documents",
            KnownFolder::Downloads => "Downloads",
            KnownFolder::Music => "Music",
            KnownFolder::Pictures => "Pictures",
            KnownFolder::Videos => "Videos",
        }
    }

    #[cfg(windows)]
    fn guid(self) -> windows_sys::core::GUID {
        use windows_sys::Win32::UI::Shell::*;
        match self {
            KnownFolder::Desktop => FOLDERID_Desktop,
            KnownFolder::Documents => FOLDERID_Documents,
            KnownFolder::Downloads => FOLDERID_Downloads,
            KnownFolder::Music => FOLDERID_Music,
            KnownFolder::Pictures => FOLDERID_Pictures,
            KnownFolder::Videos => FOLDERID_Videos,
        }
    }
}

#[cfg(windows)]
pub fn known_folder_path(folder: KnownFolder) -> Option<PathBuf> {
    use std::os::windows::ffi::OsStringExt;
    use windows_sys::Win32::{System::Com::CoTaskMemFree, UI::Shell::SHGetKnownFolderPath};
    const KF_FLAG_DONT_VERIFY: u32 = 0x4000;
    let guid = folder.guid();
    let mut raw: windows_sys::core::PWSTR = std::ptr::null_mut();
    // SAFETY: valid GUID pointer and out-pointer; the buffer is freed below.
    let hr = unsafe { SHGetKnownFolderPath(&guid, KF_FLAG_DONT_VERIFY, std::ptr::null_mut(), &mut raw) };
    let path = if hr >= 0 && !raw.is_null() {
        // SAFETY: Windows returns a NUL-terminated string.
        let len = (0..).take_while(|&i| unsafe { *raw.add(i) } != 0).count();
        // SAFETY: `len` characters were just read.
        let slice = unsafe { std::slice::from_raw_parts(raw, len) };
        Some(PathBuf::from(std::ffi::OsString::from_wide(slice)))
    } else {
        None
    };
    // SAFETY: CoTaskMemFree accepts null and memory allocated by SHGetKnownFolderPath.
    unsafe { CoTaskMemFree(raw as *const _) };
    path
}

#[cfg(not(windows))]
pub fn known_folder_path(folder: KnownFolder) -> Option<PathBuf> {
    std::env::var_os("HOME").map(|home| PathBuf::from(home).join(folder.folder_name()))
}

/// Points a user folder at a new location. Files are not moved by this call.
#[cfg(windows)]
pub fn set_known_folder_path(folder: KnownFolder, path: &Path) -> Result<(), i32> {
    use windows_sys::Win32::UI::Shell::SHSetKnownFolderPath;
    let guid = folder.guid();
    let path = wide(path);
    // SAFETY: valid GUID and NUL-terminated path; null token means the current user.
    let hr = unsafe { SHSetKnownFolderPath(&guid, 0, std::ptr::null_mut(), path.as_ptr()) };
    if hr >= 0 {
        Ok(())
    } else {
        Err(hr)
    }
}

#[cfg(not(windows))]
pub fn set_known_folder_path(_folder: KnownFolder, _path: &Path) -> Result<(), i32> {
    Err(-1)
}

// ------------------------------------------------- User environment variables

/// Reads a variable from the user's saved environment (HKCU\Environment).
#[cfg(windows)]
pub fn user_env(name: &str) -> Option<String> {
    use windows_sys::Win32::System::Registry::{RegGetValueW, HKEY_CURRENT_USER, RRF_NOEXPAND, RRF_RT_REG_EXPAND_SZ, RRF_RT_REG_SZ};
    let key = wide("Environment");
    let value = wide(name);
    let flags = RRF_RT_REG_SZ | RRF_RT_REG_EXPAND_SZ | RRF_NOEXPAND;
    let mut size = 0u32;
    // SAFETY: first call only asks for the size.
    let status = unsafe {
        RegGetValueW(HKEY_CURRENT_USER, key.as_ptr(), value.as_ptr(), flags, std::ptr::null_mut(), std::ptr::null_mut(), &mut size)
    };
    if status != 0 || size == 0 {
        return None;
    }
    let mut buffer = vec![0u16; (size as usize).div_ceil(2)];
    // SAFETY: the buffer holds `size` bytes.
    let status = unsafe {
        RegGetValueW(HKEY_CURRENT_USER, key.as_ptr(), value.as_ptr(), flags, std::ptr::null_mut(), buffer.as_mut_ptr().cast(), &mut size)
    };
    if status != 0 {
        return None;
    }
    let len = buffer.iter().position(|&c| c == 0).unwrap_or(buffer.len());
    let text = String::from_utf16_lossy(&buffer[..len]);
    (!text.trim().is_empty()).then_some(text)
}

#[cfg(not(windows))]
pub fn user_env(name: &str) -> Option<String> {
    std::env::var(name).ok().filter(|value| !value.is_empty())
}

/// Sets (or with `None`, removes) a user environment variable and tells running
/// programs that the environment changed. New terminals and apps see the change.
#[cfg(windows)]
pub fn set_user_env(name: &str, value: Option<&str>) -> Result<(), i32> {
    use windows_sys::Win32::{
        System::Registry::{RegDeleteKeyValueW, RegSetKeyValueW, HKEY_CURRENT_USER, REG_SZ},
        UI::WindowsAndMessaging::{SendMessageTimeoutW, HWND_BROADCAST, SMTO_ABORTIFHUNG, WM_SETTINGCHANGE},
    };
    const ERROR_FILE_NOT_FOUND: u32 = 2;
    let key = wide("Environment");
    let name = wide(name);
    // SAFETY: all pointers are valid NUL-terminated strings / sized buffers.
    let status = unsafe {
        match value {
            Some(value) => {
                let data = wide(value);
                RegSetKeyValueW(HKEY_CURRENT_USER, key.as_ptr(), name.as_ptr(), REG_SZ, data.as_ptr().cast(), (data.len() * 2) as u32)
            }
            None => RegDeleteKeyValueW(HKEY_CURRENT_USER, key.as_ptr(), name.as_ptr()),
        }
    };
    if status != 0 && !(value.is_none() && status == ERROR_FILE_NOT_FOUND) {
        return Err(status as i32);
    }
    let area = wide("Environment");
    let mut result = 0usize;
    // SAFETY: broadcast with a valid string; a 2 s timeout skips hung windows.
    unsafe {
        SendMessageTimeoutW(HWND_BROADCAST, WM_SETTINGCHANGE, 0, area.as_ptr() as isize, SMTO_ABORTIFHUNG, 2000, &mut result);
    }
    Ok(())
}

#[cfg(not(windows))]
pub fn set_user_env(_name: &str, _value: Option<&str>) -> Result<(), i32> {
    Err(-1)
}

// ------------------------------------------------------------- Elevation

#[derive(Debug)]
// Only Windows can report a cancelled UAC prompt.
#[allow(dead_code)]
pub enum RunAsError {
    /// The user said no at the UAC prompt.
    Cancelled,
    Failed(i32),
}

/// Starts this program again with administrator rights and waits for it to exit.
/// Returns its exit code. Windows shows the UAC prompt.
#[cfg(windows)]
pub fn run_self_as_admin(arguments: &str) -> Result<u32, RunAsError> {
    use windows_sys::Win32::{
        Foundation::{CloseHandle, GetLastError},
        System::Threading::{GetExitCodeProcess, WaitForSingleObject, INFINITE},
        UI::Shell::{ShellExecuteExW, SEE_MASK_NOASYNC, SEE_MASK_NOCLOSEPROCESS, SHELLEXECUTEINFOW},
    };
    const ERROR_CANCELLED: u32 = 1223;
    let exe = std::env::current_exe().map_err(|error| RunAsError::Failed(error.raw_os_error().unwrap_or(-1)))?;
    let exe = wide(exe);
    let verb = wide("runas");
    let params = wide(arguments);
    // SAFETY: zero is a valid initial state for this plain C struct.
    let mut info: SHELLEXECUTEINFOW = unsafe { std::mem::zeroed() };
    info.cbSize = std::mem::size_of::<SHELLEXECUTEINFOW>() as u32;
    info.fMask = SEE_MASK_NOCLOSEPROCESS | SEE_MASK_NOASYNC;
    info.lpVerb = verb.as_ptr();
    info.lpFile = exe.as_ptr();
    info.lpParameters = params.as_ptr();
    info.nShow = 0; // SW_HIDE
                    // SAFETY: `info` and the strings it points to stay alive for the call.
    if unsafe { ShellExecuteExW(&mut info) } == 0 {
        // SAFETY: no arguments.
        let error = unsafe { GetLastError() };
        return Err(if error == ERROR_CANCELLED { RunAsError::Cancelled } else { RunAsError::Failed(error as i32) });
    }
    if info.hProcess.is_null() {
        return Err(RunAsError::Failed(-1));
    }
    let mut code = 1u32;
    // SAFETY: hProcess is a valid process handle owned by us until CloseHandle.
    unsafe {
        WaitForSingleObject(info.hProcess, INFINITE);
        GetExitCodeProcess(info.hProcess, &mut code);
        CloseHandle(info.hProcess);
    }
    Ok(code)
}

#[cfg(not(windows))]
pub fn run_self_as_admin(_arguments: &str) -> Result<u32, RunAsError> {
    Err(RunAsError::Failed(-1))
}

/// Space a file really takes on disk, after NTFS or Windows (LZX) compression.
/// Sparse files and cloud placeholders count only their stored part.
#[cfg(windows)]
pub fn size_on_disk(path: &Path, meta: &Metadata) -> u64 {
    use windows_sys::Win32::Storage::FileSystem::{GetCompressedFileSizeW, INVALID_FILE_SIZE};
    let path = wide(path);
    let mut high = 0u32;
    // SAFETY: `path` is NUL-terminated and `high` is a valid out pointer.
    let low = unsafe { GetCompressedFileSizeW(path.as_ptr(), &mut high) };
    if low == INVALID_FILE_SIZE && std::io::Error::last_os_error().raw_os_error() != Some(0) {
        return meta.len();
    }
    (u64::from(high) << 32) | u64::from(low)
}

#[cfg(unix)]
pub fn size_on_disk(_path: &Path, meta: &Metadata) -> u64 {
    use std::os::unix::fs::MetadataExt;
    meta.blocks() * 512
}

#[cfg(not(any(windows, unix)))]
pub fn size_on_disk(_path: &Path, meta: &Metadata) -> u64 {
    meta.len()
}

/// Starts a program the way Explorer would (`ShellExecuteEx`), so programs that ask
/// for administrator rights in their manifest show the UAC prompt instead of failing.
/// Does not wait for the program to finish.
#[cfg(windows)]
pub fn shell_execute(file: &str, parameters: &str) -> Result<(), i32> {
    use windows_sys::Win32::UI::{
        Shell::{ShellExecuteExW, SHELLEXECUTEINFOW},
        WindowsAndMessaging::SW_SHOWNORMAL,
    };
    let file = wide(file);
    let parameters = wide(parameters);
    // SAFETY: an all-zero SHELLEXECUTEINFOW is a valid "no options" value.
    let mut info: SHELLEXECUTEINFOW = unsafe { std::mem::zeroed() };
    info.cbSize = std::mem::size_of::<SHELLEXECUTEINFOW>() as u32;
    info.lpFile = file.as_ptr();
    info.lpParameters = parameters.as_ptr();
    info.nShow = SW_SHOWNORMAL;
    // SAFETY: `info` is initialized and the strings it points to outlive the call.
    if unsafe { ShellExecuteExW(&mut info) } != 0 {
        Ok(())
    } else {
        Err(std::io::Error::last_os_error().raw_os_error().unwrap_or(-1))
    }
}

#[cfg(not(windows))]
pub fn shell_execute(_file: &str, _parameters: &str) -> Result<(), i32> {
    Err(-1)
}
