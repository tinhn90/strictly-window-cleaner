# Strictly Window Cleaner

A lightweight, portable Windows cleanup utility built with Rust. Strictly Window Cleaner helps you review temporary data and locate large files without scanning or modifying protected Windows system files.

![Illustrative English interface preview of Strictly Window Cleaner](assets/readme-preview.svg)

> The app permanently deletes selected files. Review the scan results carefully before confirming a cleanup.

## Features

- Scan the current user's temporary folder (`%TEMP%`) and supported browser caches for Chrome, Edge, Brave, Vivaldi, Opera, Opera GX, and Firefox. Only temporary files left unchanged for at least 1 day (adjustable to 3, 7, or 30 days) are offered, so files an installer or running app still needs are left alone.
- Optionally scan known user-data caches for Discord, Slack, Microsoft Teams, and Visual Studio Code.
- Optionally scan selected developer caches, including npm, Yarn, Python pip, and the .NET HTTP cache.
- Optionally scan Windows thumbnail/icon caches, DirectX/NVIDIA/AMD shader caches, known user app logs older than 30 days, and old app crash dumps.
- Find large files (100 MB, 250 MB, 500 MB, 1 GB, or 5 GB and up) in a folder you choose. This search is separate from the cache cleanup.
- Watch scan progress live and stop a scan at any time.
- Search the results by name, folder, or group, show or hide each review level, and open a file's location in File Explorer.
- See how much the Recycle Bin holds before you empty it, after a separate confirmation.
- Optionally inspect the total sizes of `Windows.old`, `Windows\WinSxS`, and `Windows\Installer` after a warning. This is read-only; files in these folders are never offered for deletion.
- Use the interface in English or Vietnamese. The app follows the Windows display language at startup, and a bundled font renders Vietnamese text.

## Safety and scope

- The app scans and recommends items; you choose what to delete and confirm before deletion.
- Selected files are permanently deleted. They are not moved to the Recycle Bin.
- "Select shown" never selects large files. Each large file must be ticked one by one, and the confirmation asks you to state that you checked them.
- Cloud-only OneDrive files (Files On-Demand) and files with the System attribute are never listed, because deleting a cloud-only file would also delete it from OneDrive.
- Each file is checked again right before deletion. Folders, links, and protected locations are never deleted. Empty folders left behind in `%TEMP%` are removed.
- Browser cookies, passwords, and browsing history are not scanned or deleted.
- Windows system locations and `.sys` files are excluded.
- `Windows.old`, `Windows\WinSxS`, and `Windows\Installer` are protected from cleanup scans and deletion. Their optional size check is informational only. Use Windows Storage settings or supported servicing tools to manage them.
- Large-file search only checks folders selected by the user. It sorts by size and does not infer whether a file is unused.
- Known application cache paths are checked; custom cache locations may not be detected.
- Files locked by a running application are skipped and reported separately from files that no longer exist. Close browsers and chat apps before cleaning to free more space.
- Optional user application crash dumps are limited to files older than 30 days. Crash dumps can contain diagnostic information.
- Optional app logs are limited to known user-profile log folders and files older than 30 days. Logs can contain useful diagnostic details.
- npm global modules, the global NuGet package store, and the `uv` cache are excluded.

## Run the portable app

Download `windows-cleaner.exe` from the [latest GitHub Release](https://github.com/tinhn90/strictly-window-cleaner/releases/latest) and run it. No installation is required. Keep the executable in a folder you can write to if you want to replace it with a newer version later.

## Build from source

Requirements: Windows and the stable Rust toolchain (1.95 or newer).

```powershell
cargo build --locked --release
```

The executable is created at `target/release/windows-cleaner.exe`. The first build downloads dependencies from crates.io.

Run the checks that CI runs on every push and pull request:

```powershell
cargo fmt --check
cargo clippy --locked --all-targets -- -D warnings
cargo test --locked
```

The code is split into `src/scan.rs` (scanning and deletion, with unit tests), `src/platform.rs` (Windows API calls), and `src/app.rs` (user interface).

## Publish a GitHub Release

GitHub Actions builds the portable executable on a Windows runner and attaches it to a release whenever a version tag matching `v*` is pushed. For example:

```powershell
git tag v1.0.0
git push origin v1.0.0
```

The workflow runs the tests, builds with the locked dependency versions from `Cargo.lock`, attaches a `windows-cleaner.exe.sha256` checksum, and generates release notes automatically. To verify a download:

```powershell
Get-FileHash .\windows-cleaner.exe -Algorithm SHA256
```

The executable is not code-signed, so Windows SmartScreen may warn the first time it runs.

## Current limitations

- Browser cache discovery uses known default profile locations. Custom Chromium profile locations are not detected automatically.
- The app does not determine when a large file was last used.
- Cache discovery is limited to the application paths listed above; custom application cache paths are not detected.
