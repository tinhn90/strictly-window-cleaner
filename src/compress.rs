//! Transparent folder compression with Windows' own `compact.exe /exe:lzx`.
//!
//! Files stay where they are and open as usual; Windows decompresses them on the fly.
//! Good for programs and games that are read often and rarely changed. A file that is
//! later rewritten is stored uncompressed again, so busy folders gain nothing.
//! Folders under Program Files need administrator rights; the app then runs the same
//! command in an elevated copy of itself (`--compress-folder`).

use crate::{
    admin::{self, RunError},
    platform, scan,
};
use std::{
    path::{Path, PathBuf},
    process::Command,
};
use walkdir::WalkDir;

pub const ARG_COMPRESS: &str = "--compress-folder";
pub const ARG_FOLDER: &str = "--folder";
pub const ARG_MODE: &str = "--mode";

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct FolderStats {
    pub files: u64,
    /// Sum of file sizes.
    pub logical: u64,
    /// Space the files really take on disk.
    pub on_disk: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Compress,
    Decompress,
}

impl Mode {
    fn id(self) -> &'static str {
        match self {
            Mode::Compress => "lzx",
            Mode::Decompress => "none",
        }
    }

    fn from_id(id: &str) -> Option<Self> {
        [Mode::Compress, Mode::Decompress].into_iter().find(|mode| mode.id() == id)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CompressResult {
    pub before: FolderStats,
    pub after: FolderStats,
    pub error: Option<String>,
}

/// Why a folder may not be compressed. `None` means it may.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Blocked {
    /// Windows itself, ProgramData, recovery and other system folders.
    System,
    /// A whole drive, the user profile or AppData: far too broad, full of files in use.
    TooBroad,
    /// Temp folders and the like: rewritten constantly, so compression is wasted.
    Busy,
}

fn env_path(name: &str) -> Option<PathBuf> {
    std::env::var_os(name).filter(|value| !value.is_empty()).map(PathBuf::from)
}

fn normalize(path: &Path) -> String {
    path.to_string_lossy().replace('/', "\\").trim_end_matches('\\').to_lowercase()
}

fn is_inside(path: &str, root: &Path) -> bool {
    let root = normalize(root);
    !root.is_empty() && (path == root || path.starts_with(&(root + "\\")))
}

fn program_files_roots() -> Vec<PathBuf> {
    ["ProgramFiles", "ProgramFiles(x86)", "ProgramW6432"].iter().filter_map(|name| env_path(name)).collect()
}

/// Checks a folder before compressing or decompressing it.
pub fn blocked(folder: &Path) -> Option<Blocked> {
    let path = normalize(folder);
    // A drive root such as "c:" or a bare network share.
    if path.len() <= 2 || !path.contains('\\') {
        return Some(Blocked::TooBroad);
    }
    let system = ["WINDIR", "SystemRoot", "ProgramData"].iter().filter_map(|name| env_path(name)).any(|root| is_inside(&path, &root));
    let system_name = path
        .split('\\')
        .any(|part| ["windows", "windows.old", "system volume information", "$recycle.bin", "recovery", "windowsapps"].contains(&part));
    if system || system_name {
        return Some(Blocked::System);
    }
    let broad = ["USERPROFILE", "APPDATA", "LOCALAPPDATA", "HOME"]
        .iter()
        .filter_map(|name| env_path(name))
        .chain(env_path("USERPROFILE").and_then(|profile| profile.parent().map(Path::to_path_buf)))
        .chain(program_files_roots())
        .any(|root| normalize(&root) == path);
    if broad {
        return Some(Blocked::TooBroad);
    }
    let busy = scan::temp_dir().is_some_and(|temp| is_inside(&path, &temp))
        || path.split('\\').any(|part| [".git", "temp", "tmp", "cache", "onedrive"].contains(&part));
    busy.then_some(Blocked::Busy)
}

/// Folders under Program Files can only be changed by an administrator.
pub fn needs_admin(folder: &Path) -> bool {
    let path = normalize(folder);
    program_files_roots().iter().any(|root| is_inside(&path, root))
}

/// Counts files and their size before and after compression. Links are not followed.
pub fn measure(folder: &Path, progress: &scan::Progress) -> FolderStats {
    let mut stats = FolderStats::default();
    for entry in WalkDir::new(folder).follow_links(false).into_iter().filter_map(Result::ok) {
        if progress.cancelled() {
            break;
        }
        if !entry.file_type().is_file() {
            continue;
        }
        let Ok(meta) = entry.metadata() else { continue };
        stats.files += 1;
        stats.logical += meta.len();
        stats.on_disk += platform::size_on_disk(entry.path(), &meta);
        progress.files.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        progress.bytes.fetch_add(meta.len(), std::sync::atomic::Ordering::Relaxed);
    }
    stats
}

/// The path without a trailing backslash, which would escape the closing quote.
fn trimmed(folder: &Path) -> String {
    folder.display().to_string().trim_end_matches('\\').to_string()
}

/// Runs `compact.exe` on every file in the folder and its subfolders. `/i` keeps going
/// past files that are in use; those are simply left as they were.
fn run_compact(folder: &Path, mode: Mode) -> Result<(), String> {
    let compact = admin::system32("compact.exe");
    let passes: &[&[&str]] = match mode {
        Mode::Compress => &[&["/c", "/i", "/q", "/exe:lzx"]],
        // `/u /exe` undoes Windows (LZX) compression, plain `/u` undoes NTFS compression.
        Mode::Decompress => &[&["/u", "/i", "/q", "/exe"], &["/u", "/i", "/q"]],
    };
    for args in passes {
        let mut command = Command::new(&compact);
        command.args(*args);
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            // compact.exe wants `/s:"C:\folder"`; Windows paths cannot contain quotes.
            command.raw_arg(format!("/s:\"{}\"", trimmed(folder))).creation_flags(CREATE_NO_WINDOW);
        }
        #[cfg(not(windows))]
        command.arg(format!("/s:{}", folder.display()));
        // compact.exe exits with an error when some files were skipped (in use), which
        // is expected; only a failure to start it counts.
        command.output().map_err(|error| format!("compact.exe: {error}"))?;
    }
    Ok(())
}

/// Compresses or decompresses as the current user. Use `run_elevated` for folders
/// that `needs_admin`.
pub fn run(folder: &Path, mode: Mode) -> CompressResult {
    let progress = scan::Progress::default();
    let before = measure(folder, &progress);
    if let Some(reason) = blocked(folder) {
        return CompressResult { before, after: before, error: Some(format!("refused: {reason:?}")) };
    }
    let error = run_compact(folder, mode).err();
    let after = measure(folder, &progress);
    CompressResult { before, after, error }
}

fn encode_stats(stats: FolderStats) -> String {
    format!("{}\t{}\t{}", stats.files, stats.logical, stats.on_disk)
}

fn encode(result: &CompressResult) -> String {
    format!(
        "{}\t{}\t{}\n",
        encode_stats(result.before),
        encode_stats(result.after),
        result.error.as_deref().unwrap_or("").replace(['\t', '\n'], " ")
    )
}

fn decode(text: &str) -> Option<CompressResult> {
    let mut parts = text.lines().next()?.splitn(7, '\t');
    let mut number = || parts.next()?.parse::<u64>().ok();
    let before = FolderStats { files: number()?, logical: number()?, on_disk: number()? };
    let after = FolderStats { files: number()?, logical: number()?, on_disk: number()? };
    let error = parts.next().map(str::trim).filter(|text| !text.is_empty()).map(str::to_string);
    Some(CompressResult { before, after, error })
}

fn arg_after<'a>(args: &'a [String], name: &str) -> Option<&'a str> {
    args.iter().position(|arg| arg == name).and_then(|index| args.get(index + 1)).map(String::as_str)
}

/// Entry point of the elevated copy for `--compress-folder`. The folder is checked
/// again here, so the copy never compresses a system folder whatever it is told.
pub fn run_from_args(args: &[String]) -> Option<i32> {
    args.iter().any(|arg| arg == ARG_COMPRESS).then_some(())?;
    let file = match admin::open_result_file(args) {
        Ok(file) => file,
        Err(code) => return Some(code),
    };
    let folder = arg_after(args, ARG_FOLDER).map(PathBuf::from);
    let mode = arg_after(args, ARG_MODE).and_then(Mode::from_id);
    let result = match (folder, mode) {
        (Some(folder), Some(mode)) if folder.is_dir() => run(&folder, mode),
        _ => CompressResult { before: FolderStats::default(), after: FolderStats::default(), error: Some("bad arguments".into()) },
    };
    Some(admin::write_result(file, &encode(&result)))
}

/// Runs `run` in an elevated copy of the app (UAC prompt) and waits for it.
pub fn run_elevated(folder: &Path, mode: Mode) -> Result<CompressResult, RunError> {
    let arguments = format!("{ARG_COMPRESS} {ARG_FOLDER} \"{}\" {ARG_MODE} {}", trimmed(folder), mode.id());
    let text = admin::launch_elevated(&arguments)?;
    decode(&text).ok_or_else(|| RunError::Failed("no result".into()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn refuses_system_broad_and_busy_folders() {
        assert_eq!(blocked(Path::new(r"C:\")), Some(Blocked::TooBroad));
        assert_eq!(blocked(Path::new("D:")), Some(Blocked::TooBroad));
        assert_eq!(blocked(Path::new(r"C:\Windows\System32")), Some(Blocked::System));
        assert_eq!(blocked(Path::new(r"D:\Recovery\x")), Some(Blocked::System));
        assert_eq!(blocked(Path::new(r"C:\Users\me\project\.git")), Some(Blocked::Busy));
        assert_eq!(blocked(Path::new(r"D:\Games\Some Game")), None);
        assert_eq!(blocked(Path::new(r"C:\Program Files\Big App")), None);
    }

    #[test]
    fn results_round_trip() {
        let result = CompressResult {
            before: FolderStats { files: 3, logical: 300, on_disk: 300 },
            after: FolderStats { files: 3, logical: 300, on_disk: 120 },
            error: Some("a\tb".into()),
        };
        let decoded = decode(&encode(&result)).unwrap();
        assert_eq!(decoded.before, result.before);
        assert_eq!(decoded.after, result.after);
        assert_eq!(decoded.error.as_deref(), Some("a b"));
        assert_eq!(Mode::from_id(Mode::Compress.id()), Some(Mode::Compress));
        assert_eq!(run_from_args(&["app".to_string()]), None);
    }

    #[test]
    fn measures_files() {
        let dir = std::env::temp_dir().join(format!("swc-compress-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("sub")).unwrap();
        std::fs::write(dir.join("a.bin"), vec![1u8; 5000]).unwrap();
        std::fs::write(dir.join("sub/b.bin"), vec![2u8; 100]).unwrap();
        let stats = measure(&dir, &scan::Progress::default());
        assert_eq!((stats.files, stats.logical), (2, 5100));
        std::fs::remove_dir_all(dir).unwrap();
    }
}
