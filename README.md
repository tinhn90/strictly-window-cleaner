# Strictly Window Cleaner

A lightweight, portable Windows cleanup utility built with Rust. Strictly Window Cleaner helps you review temporary data and locate large files without scanning or modifying protected Windows system files.

![Strictly Window Cleaner cleanup wizard](assets/screenshots/overview.png)

> The app can permanently delete files, change where Windows keeps your personal folders, and run Windows cleanup tasks with administrator rights. Review every scan result before confirming, keep a backup of important data, and read the [Disclaimer](#disclaimer) before use.

## Features

### Cleanup wizard

The main screen is a step-by-step wizard. It scans, shows what it found one step at a time, cleans everything you chose in one go, and ends with a report.

1. **Drives.** The system drive (`C:`) is always scanned. Tick other drives (`D:`, `E:`, …) to also look for build folders of old projects there. Choose the sections to include: **Temporary files & caches** (always on), **For developers**, and **Windows cleanup (administrator)**. Advanced options set the minimum age of temporary files (1, 3, 7, or 30 days) and of old projects (30, 90, 180, or 365 days).
2. **Temporary files & caches.** `%TEMP%`, browser caches (Chrome, Edge, Brave, Vivaldi, Opera, Opera GX, Firefox), Discord, Slack, Teams and VS Code caches, Windows thumbnail and icon caches, DirectX/NVIDIA/AMD shader caches, app logs and crash dumps older than 30 days, installers in Downloads (`.exe`, `.msi`, `.msix`, `.appx`, `.iso`) unchanged for 30 days, and the Recycle Bin.
3. **For developers** (if chosen). Build folders of old projects, global tool caches, downloaded AI models, and Docker (see below).
4. **Windows cleanup** (if chosen). Windows' own caches, with administrator rights (see below).
5. **Confirm.** A summary of everything chosen and the space it should free.
6. **Report.** Files and folders deleted, space freed per section, free space on the system drive before and after, anything that failed, and links to the other tools.

On every review step, items are grouped by kind (for example "Chrome cache" or "node_modules"). Groups marked **Safe** (recognized caches that are rebuilt automatically) are ticked by default. Groups marked **Review** (temporary files, logs, crash dumps, old installers, AI models, Python environments, the Maven repository, NuGet packages, the Recycle Bin, Docker images and volumes, and Windows tasks that turn off a feature or run for a long time) start unticked: tick them one by one, or tick **Clean this whole group**. Expand a group to see its largest items and open their location in File Explorer. Files chosen in the wizard are deleted permanently; files in use are skipped.

The other features need you to decide item by item, so they stay out of the wizard and are listed under **Tools** in the sidebar and on the report.

### Large and duplicate files

- Find large files (100 MB, 250 MB, 500 MB, 1 GB, or 5 GB and up) in a folder you choose.
- Find duplicate files (1 MB, 10 MB, 100 MB, or 1 GB and up) in a folder you choose. Files are grouped by size, then by a hash of their first 64 KB, and finally compared byte by byte, so only truly identical files are reported. In each group the oldest copy is kept and only the extra copies are listed, marked "Careful". Before deleting a copy, the app checks again that the kept copy still exists. Folders managed by tools or apps (`node_modules`, `AppData`, and folders whose name starts with a dot, such as `.git`) are skipped.
- Watch scan progress live and stop a scan at any time. Search the results by name, folder, or group, show or hide each review level, and open a file's location in File Explorer.
- Nothing is selected for you. Choose, for each deletion, between deleting permanently and moving to the Recycle Bin; large files and duplicate copies go to the Recycle Bin by default.

### Other

- Optionally inspect the total sizes of `Windows.old`, `Windows\WinSxS`, and `Windows\Installer` from the wizard report, after a warning. This is read-only; files in these folders are never offered for deletion.
- Keep a cleanup history: every deletion, Windows cleanup, Docker cleanup, and folder move is logged to `%LOCALAPPDATA%\StrictlyWindowCleaner\history.csv`, which opens in Excel.

### Disk usage

- See free space on every drive.
- Analyze a drive or folder and drill down through folders sorted by size, with size bars and percentages. This page only reads and never deletes.
- Start a large-file search from any folder in the tree.

### For developers

These are part of the wizard's developer step. Docker cleanup and virtual disk compaction are also on the **WSL & Docker** tool page.

- Build output and dependencies in projects not changed for a chosen time (30, 90, 180, or 365 days). The wizard searches the system drive and any other drive you tick, but skips folders where apps and games keep their own files (`AppData`, Steam, Epic, GOG, Riot and Xbox game libraries) and hidden folders such as `.vscode`. A folder is only recognized next to its project file: `node_modules` and `.next` (package.json), `target` (Cargo.toml), `bin` and `obj` (.csproj, .fsproj, .vbproj), `build` and `.gradle` (Gradle), Python virtual environments (pyvenv.cfg), and `__pycache__`. The scan never looks inside these folders or inside `.git`.
- Global caches, one row each: npm, Yarn, pip, NuGet HTTP cache and global packages, Gradle, Maven, Cargo downloads (installed tools in `.cargo\bin` are kept), and the Go build cache. Custom locations set through each tool's environment variable are honored.
- Downloaded AI models in the same list: Ollama (`~\.ollama\models` or `OLLAMA_MODELS`), Hugging Face (`~\.cache\huggingface\hub`, `HF_HOME` or `HF_HUB_CACHE`), and LM Studio (`~\.lmstudio\models`). They are marked "Review", because a deleted model must be downloaded again.
- Docker cleanup with Docker's own `prune` commands, after a `docker system df` overview: stopped containers, dangling images, and build cache are selected by default; all unused images and unused volumes must be chosen explicitly, and volumes come with a data-loss warning. Docker Desktop (or Docker Engine) must be running.
- On the **WSL & Docker** page: compact WSL and Docker Desktop `.vhdx` disks, which grow but never shrink by themselves. The app can first run `fstrim` in each WSL distribution, then runs `wsl --shutdown`, skips disks still in use, and asks for administrator rights only for the compaction itself. An elevated copy of the app attaches each disk read-only with Windows' `diskpart`, runs `compact vdisk`, and detaches it. It only accepts disks it finds itself in the WSL and Docker folders. Nothing inside the disks is deleted.

### Move data to another drive

- Move Desktop, Documents, Downloads, Pictures, Music, and Videos through the Windows Known Folder API, the same mechanism as Properties › Location. The app checks free space, copies everything, switches the folder in Windows, and only then removes the old copy. If any step fails, nothing changes and the partial copy is removed. Folders backed up by OneDrive must have OneDrive folder backup turned off first. Moved folders can be restored to their default location.
- Change where the npm, Yarn, pip, and NuGet caches are kept by setting the user environment variable each tool supports (`npm_config_cache`, `YARN_CACHE_FOLDER`, `PIP_CACHE_DIR`, `NUGET_PACKAGES`). You can choose to delete the old cache. **Move all caches** moves every one at once, each into its own subfolder of the folder you pick (for example `D:\DevCache\npm-cache`).
- OneDrive "keep online only": turns downloaded files in your OneDrive folder, or a subfolder you pick, back into online-only files with Windows' `attrib +U -P`, like OneDrive's own "Free up space". Nothing is deleted from OneDrive; files download again when opened. Files marked "Always keep on this device" lose that mark.
- The whole `AppData` folder is never moved. Windows does not support moving it, and doing so breaks apps, Windows updates, and Store apps.

### Compress folders

- Transparent compression with Windows' own `compact /exe:lzx`. Files stay where they are and open as usual; programs and games often shrink by 30–60%.
- Pick a folder (or a suggested one such as the Steam library or `%LOCALAPPDATA%\Programs`) to see its file count, size, and size on disk, then compress or decompress it.
- Windows and system folders, whole drives, the user profile, `AppData`, Temp, caches, `.git`, and OneDrive are refused. Folders under Program Files ask for administrator rights, and the elevated copy checks the folder again.

### Installed apps

- Desktop programs from the registry (`Uninstall` keys in HKLM, including 32-bit programs, and HKCU), sorted by size. System components and updates are hidden. When a program reports no size, its install folder is measured (marked `*`).
- **Uninstall…** starts the program's own uninstaller after a confirmation. Windows shows a UAC prompt if the uninstaller needs one.
- A button opens Windows Settings › Apps for Microsoft Store apps.

### Windows cleanup (administrator)

This is the wizard's Windows step. The first four items are marked Safe and ticked by default; the rest are marked Review. The app always runs as a normal user. When the wizard cleans these items, Windows shows one UAC prompt, and the app starts a second copy of itself with administrator rights that runs only the tasks you selected and then exits.

- Windows Update download cache. Windows Update and BITS are stopped while cleaning, then restarted.
- Delivery Optimization cache, cleaned with the official `Delete-DeliveryOptimizationCache` command.
- `C:\Windows\Temp` files older than 7 days.
- Windows Error Reporting archives and queues.
- Component store cleanup with `Dism.exe /Online /Cleanup-Image /StartComponentCleanup`. This can take 5–20 minutes, and installed updates can no longer be uninstalled afterwards. It is not selected by default.
- Turn off hibernation with `powercfg /hibernate off`, which deletes `hiberfil.sys` (usually 40–75% of the RAM size) and also turns off Fast Startup. The page shows the file size beforehand, or "Already off". It is not selected by default and can be undone with `powercfg /h on`.
- Shrink the hibernation file instead with `powercfg /h /type reduced`: Fast Startup keeps working, Hibernate is turned off, and the file drops to about 20% of RAM. It cannot be selected together with turning hibernation off.
- Extracted NVIDIA and AMD driver installers in `C:\NVIDIA` and `C:\AMD` (not `C:\Intel`).
- Limit restore points to 5% of the system drive with `vssadmin resize shadowstorage /maxsize=5%`. Windows deletes the oldest restore points if they use more.
- Turn off Reserved Storage (about 7 GB) with `DISM /Online /Set-ReservedStorageState /State:Disabled`.
- Compress Windows itself with `compact /compactos:always` (usually 2–5 GB). Undo with `compact /compactos:never`.
- Everything from the driver installers down is not selected by default.
- The wizard report shows the size of `pagefile.sys` and opens Windows' virtual memory settings. The app never changes the page file itself.
- If `Windows.old` exists, the report links to Windows Settings › Storage to remove it.

System tools are started by their full path in `System32`. While running as administrator, the app re-checks that each path still lies inside the folder being cleaned before deleting, so a folder swapped for a junction is never followed.

### Language

- Use the interface in English or Vietnamese. The app follows the Windows display language at startup, and a bundled font renders Vietnamese text.

## Screenshots

Taken from a test run with sample data, in English. The interface is also available in Vietnamese. Some screenshots of the tool pages and of the wizard report were taken before the Windows 11 redesign and show the earlier look.

<table>
<tr><td width="50%"><img src="assets/screenshots/wizard-review.png" alt="Wizard: safe groups are ticked, groups to review are not"><br><sub><b>Wizard: safe groups are ticked, groups to review are not</b></sub></td><td width="50%"><img src="assets/screenshots/wizard-windows.png" alt="Wizard: Windows cleanup with administrator rights"><br><sub><b>Wizard: Windows cleanup with administrator rights</b></sub></td></tr>
<tr><td width="50%"><img src="assets/screenshots/wizard-confirm.png" alt="Wizard: confirm before cleaning"><br><sub><b>Wizard: confirm before cleaning</b></sub></td><td width="50%"><img src="assets/screenshots/wizard-report.png" alt="Wizard report: space freed, with links to the other tools"><br><sub><b>Wizard report: space freed, with links to the other tools</b></sub></td></tr>
<tr><td width="50%"><img src="assets/screenshots/scan-results.png" alt="Large files: review level, group and location of each item"><br><sub><b>Large files: review level, group and location of each item</b></sub></td><td width="50%"><img src="assets/screenshots/duplicates.png" alt="Duplicate files: extra copies of identical files"><br><sub><b>Duplicate files: extra copies of identical files</b></sub></td></tr>
<tr><td width="50%"><img src="assets/screenshots/disk-usage.png" alt="Disk usage: folders sorted by size"><br><sub><b>Disk usage: folders sorted by size</b></sub></td><td width="50%"><img src="assets/screenshots/history.png" alt="Cleanup history, also saved as CSV"><br><sub><b>Cleanup history, also saved as CSV</b></sub></td></tr>
<tr><td width="50%"><img src="assets/screenshots/docker-cleanup.png" alt="Docker cleanup with docker … prune"><br><sub><b>Docker cleanup with docker … prune</b></sub></td><td width="50%"><img src="assets/screenshots/virtual-disks.png" alt="Compact WSL and Docker virtual disks"><br><sub><b>Compact WSL and Docker virtual disks</b></sub></td></tr>
<tr><td width="50%"><img src="assets/screenshots/move-folders.png" alt="Move personal folders to another drive"><br><sub><b>Move personal folders to another drive</b></sub></td><td width="50%"><img src="assets/screenshots/move-caches.png" alt="Move developer caches, one by one or all at once"><br><sub><b>Move developer caches, one by one or all at once</b></sub></td></tr>
<tr><td width="50%"><img src="assets/screenshots/compress-folders.png" alt="Compress folders with Windows' LZX compression"><br><sub><b>Compress folders with Windows' LZX compression</b></sub></td><td></td></tr>
</table>

## Safety and scope

- The app scans and recommends items; you choose what to delete and confirm before deletion. The wizard only ticks Safe groups for you.
- Files chosen in the wizard are permanently deleted. They are not moved to the Recycle Bin.
- Large files and duplicate copies are never part of the wizard. On their own page, "Select shown" never selects them. Each must be ticked one by one, and the confirmation asks you to state that you checked them.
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
- npm global modules and the `uv` cache are excluded. The global NuGet package store is marked Review in the wizard, so it is only cleaned if you tick it.
- The registry is never cleaned. Registry cleaners give no measurable benefit and can break apps or Windows.

## Run the portable app

Download `windows-cleaner.exe` from the [latest GitHub Release](https://github.com/tinhn90/strictly-window-cleaner/releases/latest) and run it. No installation is required. Keep the executable in a folder you can write to if you want to replace it with a newer version later.

### VirusTotal scan

| Release | SHA-256 | Result | Scanned (UTC) |
| --- | --- | --- | --- |
| v1.3.0 `windows-cleaner.exe` | `9125d1fd33098dea7b28837a08c8a9a5a5c99068f47003194e1975949aea6e29` | [1 / 69 engines](https://www.virustotal.com/gui/file/9125d1fd33098dea7b28837a08c8a9a5a5c99068f47003194e1975949aea6e29) | 2026-12-08 04:53 |
| v1.2.0 `windows-cleaner.exe` | `09bbaa83570b9d1e6711a95d48bb4dff16d960a972bd8cda7f8d57576ef0630e` | [1 / 69 engines](https://www.virustotal.com/gui/file/09bbaa83570b9d1e6711a95d48bb4dff16d960a972bd8cda7f8d57576ef0630e) | 2026-12-07 07:46 |

For both releases, 68 engines found nothing. One engine, Bkav, reported a generic detection (`W32.Malware.C08142` for v1.3.0, `W32.Malware.783D2D5A` for v1.2.0). 4 more engines do not support this file type. Generic detections on new, unsigned Rust executables that delete files and request administrator rights are a common false positive. The app is built from the source in this repository by GitHub Actions, and you can build it yourself to compare. Always check that the SHA-256 of your download matches the release checksum.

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

Source layout:

| File | Contents |
|---|---|
| `src/scan.rs` | Cleanup and developer scans, deletion |
| `src/analyzer.rs` | Disk usage analysis |
| `src/relocate.rs` | Moving user folders and caches |
| `src/admin.rs` | Windows cleanup tasks and the elevated helper |
| `src/docker.rs` | Docker cleanup through `docker … prune` |
| `src/vdisk.rs` | Compacting WSL/Docker virtual disks (elevated `diskpart`) |
| `src/compress.rs` | LZX folder compression with `compact.exe` |
| `src/apps.rs` | Installed programs from the registry, uninstalling |
| `src/duplicates.rs` | Duplicate file finder |
| `src/onedrive.rs` | OneDrive "keep online only" |
| `src/history.rs` | Cleanup history (CSV) |
| `src/platform.rs` | Windows API calls |
| `src/app.rs`, `src/app/*.rs` | User interface, one file per page |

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

## Disclaimer

This software is provided "as is", without warranty of any kind, express or implied, including but not limited to the warranties of merchantability, fitness for a particular purpose, and non-infringement. You use it at your own risk.

- **You decide what is removed.** The app only lists items and suggests a review level. Nothing is deleted, moved, or changed until you select it and confirm. Review levels such as "Safe" are guidance, not a guarantee that an item is unneeded.
- **Deleted data may be unrecoverable.** Permanently deleted files do not go to the Recycle Bin. Back up important data before cleaning, moving folders, or running Windows cleanup.
- **Clearing caches has side effects.** Apps and tools may run slower the first time afterwards and download data again. Deleting build folders means projects must be rebuilt, and deleting virtual environments or global packages means they must be reinstalled.
- **Docker and virtual disks.** Removing Docker volumes deletes the data in them, such as databases, for good. Compacting a virtual disk shuts down WSL and needs the disk to be closed. Interrupting it (power loss, forced shutdown) can damage the disk, so back up important WSL data first (`wsl --export`).
- **Windows cleanup runs with administrator rights.** Component store cleanup (DISM) makes installed updates impossible to uninstall. Turning off hibernation also turns off Fast Startup, and laptops no longer hibernate when the battery runs low. Limiting restore points can delete your oldest restore points. Without Reserved Storage, Windows updates may fail when the drive is nearly full. Compact OS can make very slow PCs slightly slower. Changes to system folders cannot be undone by this app.
- **Duplicates are only identical in content.** Two identical files may still both be needed, for example when two programs each expect their own copy. Check where a copy lives before deleting it.
- **Compression and OneDrive.** Compressed files use a little CPU when read, and some games with anti-cheat software may not accept them; decompress if a program misbehaves. Online-only OneDrive files need an internet connection to open.
- **Uninstalling apps** runs each program's own uninstaller, which may also remove its data and settings. Read its steps carefully.
- **Moving user folders changes Windows settings.** Some apps may keep old paths until they are restarted or until you sign out and back in. If the destination drive is removed or its letter changes, the moved folders become unavailable until the drive is back.
- **No affiliation.** This is an independent project. It is not affiliated with, endorsed by, or supported by Microsoft or by the makers of any app or tool it mentions. All product names are trademarks of their owners.
- **Liability.** To the extent permitted by law, the authors are not liable for any data loss, damage, or other claim arising from the use of this software.

### Tuyên bố miễn trừ trách nhiệm (tiếng Việt)

Phần mềm được cung cấp "nguyên trạng", không kèm bất kỳ bảo đảm nào, dù rõ ràng hay ngụ ý. Bạn tự chịu rủi ro khi sử dụng.

- **Bạn là người quyết định.** Ứng dụng chỉ liệt kê và gợi ý mức đánh giá. Không có gì bị xóa, chuyển hoặc thay đổi cho đến khi bạn chọn và xác nhận. Nhãn như "An toàn" chỉ là gợi ý, không phải cam kết rằng mục đó không còn cần thiết.
- **Dữ liệu đã xóa có thể không khôi phục được.** Tệp bị xóa vĩnh viễn không vào Thùng rác. Hãy sao lưu dữ liệu quan trọng trước khi dọn, chuyển thư mục hoặc dọn Windows.
- **Xóa cache có tác dụng phụ.** Ứng dụng có thể chạy chậm hơn ở lần đầu và phải tải lại dữ liệu. Xóa thư mục build thì phải build lại dự án; xóa môi trường ảo hoặc gói toàn cục thì phải cài lại.
- **Docker và ổ đĩa ảo.** Xóa volume Docker là mất vĩnh viễn dữ liệu bên trong, ví dụ cơ sở dữ liệu. Thu nhỏ ổ ảo sẽ tắt WSL và cần ổ không được ứng dụng nào mở. Nếu bị gián đoạn (mất điện, tắt máy đột ngột) ổ có thể hỏng, nên hãy sao lưu dữ liệu WSL quan trọng trước (`wsl --export`).
- **Dọn Windows chạy với quyền quản trị.** Dọn kho thành phần (DISM) khiến không gỡ được các bản cập nhật đã cài. Tắt ngủ đông cũng tắt Khởi động nhanh, và laptop sẽ không tự ngủ đông khi gần hết pin. Giới hạn điểm khôi phục có thể xóa các điểm khôi phục cũ nhất. Khi tắt Bộ nhớ dự trữ, cập nhật Windows có thể thất bại nếu ổ gần đầy. Nén Windows (Compact OS) có thể làm máy rất yếu chậm đi chút ít. Ứng dụng không thể hoàn tác các thay đổi trong thư mục hệ thống.
- **Tệp trùng lặp chỉ giống nhau về nội dung.** Hai tệp giống hệt nhau vẫn có thể đều cần thiết, ví dụ khi hai chương trình cần bản riêng. Hãy xem vị trí của bản sao trước khi xóa.
- **Nén thư mục và OneDrive.** Tệp đã nén tốn một chút CPU khi đọc, và một số game có phần mềm chống gian lận có thể không chấp nhận; hãy giải nén nếu chương trình lỗi. Tệp OneDrive "chỉ trên mạng" cần Internet để mở.
- **Gỡ cài đặt ứng dụng** chạy trình gỡ của chính chương trình đó, có thể xóa luôn dữ liệu và cài đặt của nó. Hãy đọc kỹ các bước.
- **Chuyển thư mục cá nhân sẽ thay đổi cài đặt Windows.** Một số ứng dụng có thể vẫn dùng đường dẫn cũ cho tới khi khởi động lại hoặc đăng xuất/đăng nhập lại. Nếu ổ đích bị rút ra hoặc đổi ký tự ổ, các thư mục đã chuyển sẽ không dùng được cho tới khi ổ được gắn lại.
- **Không liên kết.** Đây là dự án độc lập, không liên kết, không được Microsoft hay nhà phát triển của bất kỳ ứng dụng, công cụ nào được nhắc tới bảo trợ hoặc hỗ trợ. Mọi tên sản phẩm là nhãn hiệu của chủ sở hữu tương ứng.
- **Trách nhiệm pháp lý.** Trong phạm vi pháp luật cho phép, tác giả không chịu trách nhiệm về mất mát dữ liệu, hư hỏng hoặc bất kỳ khiếu nại nào phát sinh từ việc sử dụng phần mềm này.
