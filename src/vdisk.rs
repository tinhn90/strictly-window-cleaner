//! Shrinking WSL and Docker Desktop `.vhdx` files.
//!
//! A virtual disk grows when Linux writes to it but never shrinks by itself. Here:
//! 1. (normal user) optionally run `fstrim` in each WSL distribution, so Linux tells the
//!    disk which blocks are free, then `wsl --shutdown` so the disks are released;
//! 2. (administrator, after a UAC prompt) run Windows' own `diskpart` on each chosen
//!    disk: attach read-only, `compact vdisk`, detach.
//!
//! Nothing inside the disks is deleted. The elevated copy only accepts disks it finds
//! itself in the usual WSL and Docker locations.

use crate::admin::{self, RunError};
use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
    time::SystemTime,
};

pub const ARG_COMPACT: &str = "--compact-vhdx";
pub const ARG_DISK: &str = "--disk";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CompactResult {
    pub path: PathBuf,
    pub before: u64,
    pub after: u64,
    pub error: Option<String>,
}

impl CompactResult {
    pub fn freed(&self) -> u64 {
        self.before.saturating_sub(self.after)
    }
}

fn size_of(path: &Path) -> u64 {
    fs::metadata(path).map(|meta| meta.len()).unwrap_or(0)
}

/// True when another program (WSL, Docker Desktop, Hyper-V) has the disk open.
#[cfg(windows)]
pub fn in_use(path: &Path) -> bool {
    use std::os::windows::fs::OpenOptionsExt;
    const ERROR_SHARING_VIOLATION: i32 = 32;
    // Sharing mode 0: the open fails if anyone else has the file open.
    match fs::OpenOptions::new().read(true).share_mode(0).open(path) {
        Ok(_) => false,
        Err(error) => error.raw_os_error() == Some(ERROR_SHARING_VIOLATION),
    }
}

#[cfg(not(windows))]
pub fn in_use(_path: &Path) -> bool {
    false
}

/// `wsl.exe` writes UTF-16 unless WSL_UTF8 is set, and older versions ignore that.
fn decode_wsl_output(bytes: &[u8]) -> String {
    if bytes.len() >= 2 && bytes.iter().skip(1).step_by(2).take(8).all(|&b| b == 0) {
        let units: Vec<u16> = bytes.chunks_exact(2).map(|pair| u16::from_le_bytes([pair[0], pair[1]])).collect();
        String::from_utf16_lossy(&units)
    } else {
        String::from_utf8_lossy(bytes).into_owned()
    }
}

fn wsl() -> Command {
    let mut command = Command::new(admin::system32("wsl.exe"));
    command.env("WSL_UTF8", "1");
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    command
}

fn parse_distros(text: &str) -> Vec<String> {
    text.lines()
        .map(|line| line.trim_matches(|c: char| c.is_whitespace() || c == '\u{feff}' || c == '\0').to_string())
        .filter(|name| !name.is_empty())
        .collect()
}

/// Installed WSL distributions, without Docker Desktop's own.
pub fn wsl_distros() -> Vec<String> {
    let Ok(output) = wsl().args(["--list", "--quiet"]).output() else { return Vec::new() };
    parse_distros(&decode_wsl_output(&output.stdout)).into_iter().filter(|name| !name.starts_with("docker-desktop")).collect()
}

/// Runs as the normal user before compacting. Returns a note for each step that failed.
pub fn prepare(fstrim: bool) -> Vec<String> {
    let mut notes = Vec::new();
    if fstrim {
        for distro in wsl_distros() {
            let ok = wsl()
                .args(["--distribution", &distro, "--user", "root", "--exec", "fstrim", "--all"])
                .output()
                .is_ok_and(|o| o.status.success());
            if !ok {
                notes.push(format!("fstrim: {distro}"));
            }
        }
    }
    if !wsl().arg("--shutdown").output().is_ok_and(|o| o.status.success()) {
        notes.push("wsl --shutdown".to_string());
    }
    notes
}

/// Where the elevated copy writes diskpart scripts. Normal users can add files to
/// C:\Windows\Temp but cannot change or delete a file the administrator created there,
/// so the script cannot be swapped before diskpart reads it.
fn script_dir() -> PathBuf {
    if cfg!(windows) {
        std::env::var_os("SystemRoot").map(PathBuf::from).unwrap_or_else(|| PathBuf::from(r"C:\Windows")).join("Temp")
    } else {
        std::env::temp_dir()
    }
}

fn run_diskpart(script: &str) -> Result<(), String> {
    let stamp = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0);
    let path = script_dir().join(format!("swc-diskpart-{}-{stamp}.txt", std::process::id()));
    let mut file = fs::OpenOptions::new().write(true).create_new(true).open(&path).map_err(|error| error.to_string())?;
    std::io::Write::write_all(&mut file, script.as_bytes()).map_err(|error| error.to_string())?;
    drop(file);
    let path_text = path.to_string_lossy().into_owned();
    let result = admin::run_hidden(&admin::system32("diskpart.exe"), &["/s", &path_text]);
    let _ = fs::remove_file(&path);
    result
}

/// Disks the elevated copy agrees to touch: the ones it finds itself.
fn allowed(path: &Path) -> bool {
    let Ok(real) = fs::canonicalize(path) else { return false };
    let is_vhdx = real.extension().is_some_and(|ext| ext.eq_ignore_ascii_case("vhdx"));
    let plain_file = fs::symlink_metadata(path).is_ok_and(|meta| meta.is_file());
    is_vhdx && plain_file && crate::scan::virtual_disks().iter().any(|(known, _)| fs::canonicalize(known).is_ok_and(|known| known == real))
}

/// Compacts one disk. Called only in the elevated copy.
fn compact(path: &Path) -> CompactResult {
    let before = size_of(path);
    let mut result = CompactResult { path: path.to_path_buf(), before, after: before, error: None };
    if !allowed(path) {
        result.error = Some("not a known WSL/Docker disk".into());
        return result;
    }
    // Windows paths cannot contain quotes or line breaks, so this cannot inject commands.
    let disk = path.display();
    let compacted = run_diskpart(&format!("select vdisk file=\"{disk}\"\nattach vdisk readonly\ncompact vdisk\ndetach vdisk\nexit\n"));
    if let Err(error) = compacted {
        // diskpart stops at the first failing command; make sure the disk is not left attached.
        let _ = run_diskpart(&format!("select vdisk file=\"{disk}\"\ndetach vdisk\nexit\n"));
        result.error = Some(format!("{error} (in use? close Docker Desktop and try again)"));
    }
    result.after = size_of(path);
    result
}

fn encode(results: &[CompactResult]) -> String {
    results
        .iter()
        .map(|r| {
            format!("{}\t{}\t{}\t{}\n", r.path.display(), r.before, r.after, r.error.as_deref().unwrap_or("").replace(['\t', '\n'], " "))
        })
        .collect()
}

fn decode(text: &str) -> Vec<CompactResult> {
    text.lines()
        .filter_map(|line| {
            let mut parts = line.splitn(4, '\t');
            let path = PathBuf::from(parts.next()?);
            let before = parts.next()?.parse().ok()?;
            let after = parts.next()?.parse().ok()?;
            let error = parts.next().map(str::trim).filter(|text| !text.is_empty()).map(str::to_string);
            Some(CompactResult { path, before, after, error })
        })
        .collect()
}

fn disks_from_args(args: &[String]) -> Vec<PathBuf> {
    args.windows(2).filter(|pair| pair[0] == ARG_DISK).map(|pair| PathBuf::from(&pair[1])).collect()
}

/// Entry point of the elevated copy for `--compact-vhdx`.
pub fn run_from_args(args: &[String]) -> Option<i32> {
    args.iter().any(|arg| arg == ARG_COMPACT).then_some(())?;
    let file = match admin::open_result_file(args) {
        Ok(file) => file,
        Err(code) => return Some(code),
    };
    let results: Vec<CompactResult> = disks_from_args(args).iter().map(|disk| compact(disk)).collect();
    Some(admin::write_result(file, &encode(&results)))
}

/// Compacts the disks in an elevated copy of the app. Disks still in use are skipped
/// and reported without asking for administrator rights.
pub fn compact_elevated(disks: &[PathBuf]) -> Result<Vec<CompactResult>, RunError> {
    let (busy, free): (Vec<&PathBuf>, Vec<&PathBuf>) = disks.iter().partition(|disk| in_use(disk));
    let mut results: Vec<CompactResult> = busy
        .into_iter()
        .map(|disk| {
            let size = size_of(disk);
            CompactResult { path: disk.clone(), before: size, after: size, error: Some("in use".into()) }
        })
        .collect();
    if !free.is_empty() {
        let mut arguments = ARG_COMPACT.to_string();
        for disk in free {
            arguments.push_str(&format!(" {ARG_DISK} \"{}\"", disk.display()));
        }
        results.extend(decode(&admin::launch_elevated(&arguments)?));
    }
    Ok(results)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decodes_utf16_and_utf8_distro_lists() {
        let utf16: Vec<u8> = "Ubuntu\r\ndocker-desktop\r\n".encode_utf16().flat_map(u16::to_le_bytes).collect();
        assert_eq!(parse_distros(&decode_wsl_output(&utf16)), vec!["Ubuntu", "docker-desktop"]);
        assert_eq!(parse_distros(&decode_wsl_output(b"Debian\n\n")), vec!["Debian"]);
    }

    #[test]
    fn results_round_trip() {
        let results = vec![
            CompactResult { path: PathBuf::from(r"C:\a\ext4.vhdx"), before: 10, after: 4, error: None },
            CompactResult { path: PathBuf::from(r"C:\b\disk.vhdx"), before: 5, after: 5, error: Some("in\tuse".into()) },
        ];
        let decoded = decode(&encode(&results));
        assert_eq!(decoded[0], results[0]);
        assert_eq!(decoded[0].freed(), 6);
        assert_eq!(decoded[1].error.as_deref(), Some("in use"));
    }

    #[test]
    fn reads_disks_and_refuses_unknown_ones() {
        let args: Vec<String> =
            ["app", ARG_COMPACT, ARG_DISK, "C:\\x.vhdx", "--result", "r", ARG_DISK, "D:\\y.vhdx"].iter().map(|s| s.to_string()).collect();
        assert_eq!(disks_from_args(&args), vec![PathBuf::from("C:\\x.vhdx"), PathBuf::from("D:\\y.vhdx")]);
        let file = std::env::temp_dir().join(format!("swc-vdisk-{}.vhdx", std::process::id()));
        fs::write(&file, b"x").unwrap();
        let result = compact(&file);
        assert!(result.error.is_some(), "a disk outside the WSL/Docker folders must be refused");
        fs::remove_file(file).unwrap();
        assert_eq!(run_from_args(&["app".to_string()]), None);
    }
}
