# Strictly Window Cleaner

A lightweight, portable Windows cleanup utility built with Rust. Strictly Window Cleaner helps you review temporary data and locate large files without scanning or modifying protected Windows system files.

![Illustrative English interface preview of Strictly Window Cleaner](assets/readme-preview.svg)

> The app permanently deletes selected files. Review the scan results carefully before confirming a cleanup.

## Features

- Scan the current user's temporary folder (`%TEMP%`) and supported browser caches for Chrome, Edge, Brave, Vivaldi, Opera, Opera GX, and Firefox.
- Optionally scan known user-data caches for Discord, Slack, Microsoft Teams, and Visual Studio Code.
- Optionally scan selected developer caches, including npm, Yarn, Python pip, and the .NET HTTP cache.
- Optionally scan Windows thumbnail and icon caches, DirectX/NVIDIA/AMD shader caches, and known user app logs older than 30 days.
- Find files of 500 MB or larger in folders you choose.
- Filter scan results by risk level and select items for review.
- Empty the Windows Recycle Bin through a separate confirmation.
- Optionally inspect the total sizes of `Windows.old`, `Windows\WinSxS`, and `Windows\Installer` after a warning. This is a read-only size check; their files are never offered for deletion.
- Use the interface in English or Vietnamese, with a bundled font for Vietnamese text rendering.

## Safety and scope

- The app scans and recommends items; you choose what to delete and confirm before deletion.
- Selected files are permanently deleted. They are not moved to the Recycle Bin.
- Browser cookies, passwords, and browsing history are not scanned or deleted.
- Windows system locations and `.sys` files are excluded.
- `Windows.old`, `Windows\WinSxS`, and `Windows\Installer` are protected from cleanup scans and deletion. Do not delete their contents manually; use Windows Storage settings or supported servicing tools where applicable.
- Large-file search only checks folders selected by the user. It sorts by size and does not infer whether a file is unused.
- Known application cache paths are checked; custom cache locations may not be detected.
- Files locked by a running application may be skipped and reported.
- Optional user application crash dumps are limited to files older than 30 days. Crash dumps can contain diagnostic information.
- Optional app logs are limited to known user-profile log folders and files older than 30 days. Logs can contain useful diagnostic details.
- npm global modules, the global NuGet package store, and the `uv` cache are excluded.

## Run the portable app

Download `windows-cleaner.exe` from the [latest GitHub Release](https://github.com/tinhn90/strictly-window-cleaner/releases/latest) and run it. No installation is required. Keep the executable in a folder you can write to if you want to replace it with a newer version later.

## Build from source

Requirements: Windows and the stable Rust toolchain.

```powershell
cargo build --locked --release
```

The executable is created at `target/release/windows-cleaner.exe`. The first build downloads dependencies from crates.io.

## Publish a GitHub Release

GitHub Actions builds the portable executable on a Windows runner and attaches it to a release whenever a version tag matching `v*` is pushed. For example:

```powershell
git tag v0.1.0
git push origin v0.1.0
```

The workflow uses `Cargo.lock` to build with the project's locked dependency versions and generates release notes automatically.

## Current limitations

- Browser cache discovery uses known default profile locations. Custom Chromium profile locations are not detected automatically.
- The large-file threshold is 500 MB. The app does not determine when a file was last used.
- Cache discovery is limited to the application paths listed above; custom application cache paths are not detected.
