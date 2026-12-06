# Dọn dẹp Windows

Ứng dụng desktop portable viết bằng Rust cho Windows 10/11.

## Hiện có

- Quét `%TEMP%` và cache các hồ sơ Chrome, Edge, Brave, Vivaldi, Opera, Opera GX và Firefox.
- Tùy chọn quét cache người dùng cho Discord, Slack, Teams và VS Code.
- Tùy chọn quét cache npm, Yarn, Python pip và HTTP NuGet của .NET.
- Tùy chọn quét dump sự cố ứng dụng trong hồ sơ người dùng nếu cũ hơn 30 ngày; nhóm này có thể bị tắt.
- Không quét npm global modules, kho package NuGet toàn cục, cache uv, cookie, mật khẩu, tệp `.sys` hoặc thư mục hệ thống.
- Đánh giá kết quả theo màu: cache đã nhận diện là Bình thường; TEMP/dump cũ là Cần xem lại; tệp lớn do người dùng chọn là Rủi ro cao. Có nút chọn nhanh theo từng mức.
- Chọn thư mục để tìm tệp từ 500 MB trở lên.
- Chọn tệp rồi xác nhận để xóa vĩnh viễn.
- Làm trống Thùng rác qua hộp thoại xác nhận riêng.
- Không quét/xóa cookie, mật khẩu hay lịch sử trình duyệt.
- Tác vụ quét và xóa chạy nền; bỏ qua thư mục và liên kết tượng trưng khi xóa.
- Giao diện Tiếng Việt / English; nhúng Noto Sans để hiển thị đầy đủ dấu tiếng Việt mà không phụ thuộc font hệ thống.

## Biên dịch portable

Trên Windows, chạy:

```powershell
cargo build --release
```

Chương trình nằm tại `target/release/windows-cleaner.exe`; bản cập nhật mới nhất được đặt trong `dist/windows-cleaner-userdata.exe`. Không cần cài đặt; có thể chép tệp `.exe` sang vị trí khác để chạy. Lần biên dịch đầu cần tải các crate từ crates.io.

## Phát hành trên GitHub

GitHub Actions tự biên dịch bản portable và đính kèm `windows-cleaner.exe` vào GitHub Release mỗi khi đẩy một tag phiên bản dạng `v*`, ví dụ:

```powershell
git tag v0.1.0
git push origin v0.1.0
```

Workflow chạy trên Windows và dùng `Cargo.lock` để khóa phiên bản thư viện.

## Giới hạn hiện tại

- Cache quét theo đường dẫn hồ sơ mặc định của Chrome/Edge và các hồ sơ Firefox; hồ sơ Chromium tùy chỉnh chưa tự phát hiện.
- Dung lượng tệp lớn mặc định từ 500 MB; chỉ dựa vào kích thước, không suy đoán lần sử dụng gần nhất.
- Một số tệp cache đang được trình duyệt sử dụng sẽ không xóa được và được báo là đã bỏ qua.
- Cache ứng dụng chỉ gồm các đường dẫn cụ thể đã biết; cache ứng dụng tùy chỉnh không tự phát hiện.
- Dump sự cố chứa thông tin chẩn đoán; chỉ bật nhóm này nếu không cần giữ lại các báo cáo lỗi cũ.
