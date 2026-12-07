//! Installed desktop programs, read from the same registry keys that Windows'
//! "Installed apps" list uses. Uninstalling always runs the program's own uninstaller,
//! so the user sees and confirms every step in it.

use std::path::PathBuf;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InstalledApp {
    pub name: String,
    pub publisher: String,
    pub version: String,
    /// Bytes: the size the installer reported, or the measured install folder.
    pub size: u64,
    /// True when the size was measured from the install folder.
    pub measured: bool,
    pub location: Option<PathBuf>,
    pub uninstall: Option<String>,
    /// Installed for the current user only (HKCU).
    pub per_user: bool,
}

/// Raw values of one Uninstall registry key.
#[derive(Default, Debug)]
pub struct RawEntry {
    pub display_name: Option<String>,
    pub publisher: Option<String>,
    pub version: Option<String>,
    /// Kilobytes, as Windows stores it.
    pub estimated_size_kb: Option<u32>,
    pub install_location: Option<String>,
    pub uninstall_string: Option<String>,
    pub system_component: bool,
    pub parent_key: bool,
    pub release_type: Option<String>,
}

/// Turns registry entries into the list shown to the user: no hidden components,
/// no updates of other programs, no duplicates (the same program is often listed in
/// both the 32-bit and 64-bit views), biggest first.
pub fn build_list(entries: Vec<(RawEntry, bool)>, measure: impl Fn(&std::path::Path) -> u64) -> Vec<InstalledApp> {
    let mut apps: Vec<InstalledApp> = Vec::new();
    for (entry, per_user) in entries {
        let Some(name) = entry.display_name.map(|name| name.trim().to_string()).filter(|name| !name.is_empty()) else { continue };
        let is_update = entry
            .release_type
            .as_deref()
            .is_some_and(|kind| ["update", "hotfix", "security update", "service pack"].contains(&kind.to_ascii_lowercase().as_str()));
        if entry.system_component || entry.parent_key || is_update {
            continue;
        }
        let version = entry.version.unwrap_or_default();
        if apps.iter().any(|app| app.name == name && app.version == version) {
            continue;
        }
        let location = entry
            .install_location
            .map(|text| text.trim().trim_matches('"').to_string())
            .filter(|text| !text.is_empty())
            .map(PathBuf::from)
            .filter(|path| path.is_dir());
        let reported = u64::from(entry.estimated_size_kb.unwrap_or(0)) * 1024;
        let (size, measured) = match (&location, reported) {
            (Some(location), 0) => (measure(location), true),
            _ => (reported, false),
        };
        apps.push(InstalledApp {
            name,
            publisher: entry.publisher.unwrap_or_default().trim().to_string(),
            version,
            size,
            measured,
            location,
            uninstall: entry.uninstall_string.map(|text| text.trim().to_string()).filter(|text| !text.is_empty()),
            per_user,
        });
    }
    apps.sort_by(|a, b| b.size.cmp(&a.size).then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase())));
    apps
}

/// Splits an UninstallString into the program and its arguments, the way Windows'
/// own "Programs and Features" does: a quoted program path, `MsiExec.exe …`, or an
/// unquoted path that may contain spaces and ends in `.exe`.
pub fn split_command(command: &str) -> (String, String) {
    let command = command.trim();
    if let Some(rest) = command.strip_prefix('"') {
        if let Some(end) = rest.find('"') {
            return (rest[..end].to_string(), rest[end + 1..].trim().to_string());
        }
        return (rest.to_string(), String::new());
    }
    let lower = command.to_ascii_lowercase();
    // The shortest prefix that ends in ".exe" followed by a space or the end.
    let mut search = 0;
    while let Some(found) = lower[search..].find(".exe") {
        let end = search + found + 4;
        if end == command.len() || command[end..].starts_with(' ') {
            return (command[..end].to_string(), command[end..].trim().to_string());
        }
        search = end;
    }
    match command.split_once(' ') {
        Some((program, arguments)) => (program.to_string(), arguments.trim().to_string()),
        None => (command.to_string(), String::new()),
    }
}

/// Starts the program's own uninstaller. Windows shows a UAC prompt if it needs one.
pub fn uninstall(app: &InstalledApp) -> Result<(), i32> {
    let command = app.uninstall.as_deref().ok_or(-1)?;
    let (program, arguments) = split_command(command);
    crate::platform::shell_execute(&program, &arguments)
}

/// Reads every installed program. Slow when a program reports no size, because its
/// install folder is then measured; run it on a worker thread.
pub fn installed_apps() -> Vec<InstalledApp> {
    build_list(registry::read_all(), crate::scan::dir_size)
}

#[cfg(windows)]
mod registry {
    use super::RawEntry;
    use windows_sys::Win32::{
        Foundation::ERROR_SUCCESS,
        System::Registry::{
            RegCloseKey, RegEnumKeyExW, RegGetValueW, RegOpenKeyExW, HKEY, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, KEY_READ,
            KEY_WOW64_32KEY, KEY_WOW64_64KEY, RRF_RT_REG_DWORD, RRF_RT_REG_EXPAND_SZ, RRF_RT_REG_SZ,
        },
    };

    const UNINSTALL: &str = r"Software\Microsoft\Windows\CurrentVersion\Uninstall";

    fn wide(text: &str) -> Vec<u16> {
        text.encode_utf16().chain(std::iter::once(0)).collect()
    }

    fn string(key: HKEY, name: &str) -> Option<String> {
        let name = wide(name);
        let mut size = 0u32;
        let flags = RRF_RT_REG_SZ | RRF_RT_REG_EXPAND_SZ;
        // SAFETY: valid key and NUL-terminated name; a null buffer asks for the size.
        let status =
            unsafe { RegGetValueW(key, std::ptr::null(), name.as_ptr(), flags, std::ptr::null_mut(), std::ptr::null_mut(), &mut size) };
        if status != ERROR_SUCCESS || size == 0 {
            return None;
        }
        let mut buffer = vec![0u16; (size as usize).div_ceil(2)];
        // SAFETY: the buffer holds `size` bytes.
        let status = unsafe {
            RegGetValueW(key, std::ptr::null(), name.as_ptr(), flags, std::ptr::null_mut(), buffer.as_mut_ptr().cast(), &mut size)
        };
        if status != ERROR_SUCCESS {
            return None;
        }
        let end = buffer.iter().position(|&unit| unit == 0).unwrap_or(buffer.len());
        Some(String::from_utf16_lossy(&buffer[..end]))
    }

    fn dword(key: HKEY, name: &str) -> Option<u32> {
        let name = wide(name);
        let mut value = 0u32;
        let mut size = 4u32;
        // SAFETY: `value` is a 4-byte buffer.
        let status = unsafe {
            RegGetValueW(
                key,
                std::ptr::null(),
                name.as_ptr(),
                RRF_RT_REG_DWORD,
                std::ptr::null_mut(),
                (&mut value as *mut u32).cast(),
                &mut size,
            )
        };
        (status == ERROR_SUCCESS).then_some(value)
    }

    fn open(root: HKEY, path: &str, view: u32) -> Option<HKEY> {
        let path = wide(path);
        let mut key: HKEY = std::ptr::null_mut();
        // SAFETY: valid root, NUL-terminated path and out pointer.
        let status = unsafe { RegOpenKeyExW(root, path.as_ptr(), 0, KEY_READ | view, &mut key) };
        (status == ERROR_SUCCESS).then_some(key)
    }

    fn read_view(root: HKEY, view: u32, per_user: bool, out: &mut Vec<(RawEntry, bool)>) {
        let Some(uninstall) = open(root, UNINSTALL, view) else { return };
        let mut index = 0;
        loop {
            let mut name = [0u16; 256];
            let mut length = name.len() as u32;
            // SAFETY: `name` holds `length` characters.
            let status = unsafe {
                RegEnumKeyExW(
                    uninstall,
                    index,
                    name.as_mut_ptr(),
                    &mut length,
                    std::ptr::null(),
                    std::ptr::null_mut(),
                    std::ptr::null_mut(),
                    std::ptr::null_mut(),
                )
            };
            if status != ERROR_SUCCESS {
                break;
            }
            index += 1;
            let subkey = String::from_utf16_lossy(&name[..length as usize]);
            let Some(key) = open(root, &format!(r"{UNINSTALL}\{subkey}"), view) else { continue };
            out.push((
                RawEntry {
                    display_name: string(key, "DisplayName"),
                    publisher: string(key, "Publisher"),
                    version: string(key, "DisplayVersion"),
                    estimated_size_kb: dword(key, "EstimatedSize"),
                    install_location: string(key, "InstallLocation"),
                    uninstall_string: string(key, "UninstallString"),
                    system_component: dword(key, "SystemComponent") == Some(1),
                    parent_key: string(key, "ParentKeyName").is_some(),
                    release_type: string(key, "ReleaseType"),
                },
                per_user,
            ));
            // SAFETY: `key` was opened above.
            unsafe { RegCloseKey(key) };
        }
        // SAFETY: `uninstall` was opened above.
        unsafe { RegCloseKey(uninstall) };
    }

    pub fn read_all() -> Vec<(RawEntry, bool)> {
        let mut out = Vec::new();
        read_view(HKEY_LOCAL_MACHINE, KEY_WOW64_64KEY, false, &mut out);
        read_view(HKEY_LOCAL_MACHINE, KEY_WOW64_32KEY, false, &mut out);
        read_view(HKEY_CURRENT_USER, 0, true, &mut out);
        out
    }
}

#[cfg(not(windows))]
mod registry {
    pub fn read_all() -> Vec<(super::RawEntry, bool)> {
        Vec::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn splits_uninstall_commands() {
        assert_eq!(
            split_command(r#""C:\Program Files\App\uninst.exe" /S"#),
            (r"C:\Program Files\App\uninst.exe".to_string(), "/S".to_string())
        );
        assert_eq!(split_command("MsiExec.exe /X{1234}"), ("MsiExec.exe".to_string(), "/X{1234}".to_string()));
        assert_eq!(
            split_command(r"C:\Program Files (x86)\Some App\unins000.exe /SILENT"),
            (r"C:\Program Files (x86)\Some App\unins000.exe".to_string(), "/SILENT".to_string())
        );
        assert_eq!(split_command(r"C:\a.exe.bak\u.exe"), (r"C:\a.exe.bak\u.exe".to_string(), String::new()));
    }

    #[test]
    fn hides_components_updates_and_duplicates() {
        let entry = |name: &str, kb: u32| RawEntry { display_name: Some(name.into()), estimated_size_kb: Some(kb), ..RawEntry::default() };
        let entries = vec![
            (entry("Small", 10), false),
            (entry("Big", 5000), false),
            (entry("Big", 5000), false),
            (RawEntry { system_component: true, ..entry("Hidden", 99_999) }, false),
            (RawEntry { parent_key: true, ..entry("Patch", 99_999) }, false),
            (RawEntry { release_type: Some("Security Update".into()), ..entry("KB1", 99_999) }, false),
            (RawEntry { display_name: None, ..RawEntry::default() }, true),
        ];
        let apps = build_list(entries, |_| 0);
        let names: Vec<&str> = apps.iter().map(|app| app.name.as_str()).collect();
        assert_eq!(names, vec!["Big", "Small"]);
        assert_eq!(apps[0].size, 5000 * 1024);
    }
}
