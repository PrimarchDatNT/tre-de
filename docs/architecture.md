# Kiến trúc

[← README](../README.md)

Compositor `tre` là trung tâm: app, thanh bar và màn khoá đều là client Wayland của nó. Thanh bar còn nói
chuyện với compositor qua một kênh riêng (IPC), mỗi dòng một tin JSON.

![Các tiến trình của một phiên TRE](images/session.svg)

## Các crate

![Các crate xếp chồng, ô trên dùng ô dưới](images/crates.svg)

```
crates/
  layout/      Thư viện thuần Rust: Desktop 1 (Tabs), cây chia ô Desktop 2 (TileTree), cửa sổ tự do
               Desktop 3 (Floating), Alt+Tab (Switcher). Không phụ thuộc giao diện hay compositor, có test.
  textrender/  Bộ render chữ: ghép chữ HarfRust → dựng nét + hinting Skrifa → tô điểm ảnh zeno (xám
               hoặc điểm con RGB) → trộn màu sRGB, tuyến tính hoặc kiểu DirectWrite. Mặc định giống
               hệt terminal của Zed (có test so từng điểm ảnh với ảnh chụp Zed).
  platform/    Phần dùng chung không dính giao diện: thư mục XDG, đọc file `.desktop` / `kdeglobals`,
               tìm chương trình trong PATH, giờ và ngày, giữ mật khẩu và xoá trắng khi bỏ, giữ bộ nhớ
               của chương trình trong RAM.
  ui-kit/      Bộ phận giao diện dùng chung: bảng màu (một tên cho mỗi màu), `Painter` vẽ chữ và hình
               theo pixel logic, nạp font, biểu tượng, hình biểu tượng TRE (`logo`), bo góc,
               vùng bấm, ghi PNG; tính năng `wayland` thêm phần smithay-client-toolkit chung cho
               thanh bar và màn khoá.
  ipc/         Giao thức compositor ↔ bar: mỗi dòng một tin JSON qua Unix socket; tìm socket của phiên.
  compositor/  Compositor Wayland tự viết trên Smithay 0.7 (`tre`). Chỉ chạy trên Linux.
    domain/      luật thuần và dữ liệu: cấu hình, app tự khởi động, terminal, số liệu khung hình,
                 ảnh chụp, thiết lập chữ của phiên (mọi hệ điều hành, có test)
    ui/          vẽ thanh tiêu đề bằng CPU
    ports.rs     giao diện với bên ngoài: `ProcessLauncher` (mở chương trình con), có bản giả cho test
    state/       `Comp` (trạng thái compositor): ba desktop, xếp cửa sổ, hình học màn hình, khoá màn
                 hình, mở app, trang trí cửa sổ, tỉ lệ màn hình
    render/      cảnh vẽ lên màn hình, con trỏ, ảnh thanh tiêu đề; trait `Backend` (nơi vẽ ra)
    input/       phím tắt (`keys`), việc của phím tắt (`actions`), chuột, kéo thả, phím âm lượng
    wayland/     các giao thức Wayland: mỗi file một nhóm `*Handler` của Smithay và `delegate_*!`
    backend/     `udev/` (phần cứng: DRM/KMS, libinput, libseat; tách dò màn hình, nhịp vẽ, chụp ảnh,
                 luồng input)
                 và `winit` (chạy lồng), đều cài trait `Backend`
    services/    chương trình con (`Children`), IPC cho thanh bar, D-Bus chụp màn hình cho Spectacle,
                 tiến trình phụ `tre-gpu-hold` giữ buffer GPU của app và của TRE trong RAM
    app/         dựng tất cả lại: tham số dòng lệnh, chương trình của phiên, `--stats`
  bar/         Thanh bar (`tre-bar`): client layer-shell, tự vẽ bằng CPU.
    model/       dữ liệu và luật thuần: trạng thái máy, khay, trình phát nhạc, app, lịch, thiết bị
    ui/          vẽ và vùng bấm: thanh bar, trung tâm điều khiển, menu ứng dụng, bảng mức
    services/    luồng chạy nền: trạng thái máy (trait `SystemBackend`: máy thật / chế độ thử), khay
                 và trình phát nhạc (D-Bus), thiết bị cắm vào (udev), file .desktop, biểu tượng
    link.rs      nói chuyện với compositor (trait `CompositorLink`, bản thật qua socket IPC)
    app/         `Bar`: nối tất cả trên Wayland; xử lý bấm, phím; `wayland.rs` là phần sctk
  lock/        Màn hình khoá (`tre-lock`): client ext-session-lock, kiểm tra mật khẩu qua PAM,
               tự vẽ bằng ui-kit, chạy chờ trong RAM (`--standby`). Không dùng `ipc`: chạy được trên mọi
               compositor có ext-session-lock.
  greeter/     Màn hình đăng nhập (`tre-greeter`) cho greetd: client layer-shell trong `tre --greeter`,
               đăng nhập qua giao thức IPC của greetd, tự vẽ bằng ui-kit giống màn khoá.
  perf/        Theo dõi hiệu năng (`tre-perf`): cửa sổ xdg-shell nổi tự vẽ bằng ui-kit, hỏi
               compositor qua IPC (lệnh `trace`). `model` (dữ liệu, gộp theo cột, có test), `system`
               (số liệu cả máy: phân tích /proc, /sys, tính tốc độ, có test), `draw` (vẽ, mọi hệ điều
               hành, `--preview` ra PNG), `poll` (luồng hỏi), `sample` (đọc /proc, /sys), `app/` (sctk).
  taskman/     Quản lý tiến trình (`tre-taskman`, Ctrl+Shift+Esc): chạy chờ sẵn trong RAM nên mở được cả khi máy hết RAM.
               Máy đang chậm vì đâu (CPU, RAM, swap, ổ đĩa, GPU, PSI, biểu đồ 60 giây), dừng được Waydroid.
  prefetch/    Đọc trước file trên ổ cứng quay (`tre-prefetch`): lúc vào phiên và lúc mở app.
  portal/      Hộp chọn tệp của phiên (`tre-portal`, cổng FileChooser của xdg-desktop-portal): mở / lưu
               tệp bằng `tre-filemanager --file-dialog` nếu máy có, không thì chuyển sang cổng KDE.
               `spec` (lời gọi portal ↔ yêu cầu JSON), `mime` (kiểu MIME ra mẫu tên tệp), `picker`.
  font-lab/    Công cụ xuất ảnh so sánh các kiểu render với tiếng Việt.
```

## Tầng trong mỗi chương trình

Chiều phụ thuộc giữa các tầng (tầng trên chỉ dùng tầng dưới, không ngược lại):

- `domain` / `model`: không dùng Smithay, D-Bus hay Wayland; chạy và test được trên mọi hệ điều hành.
- `ui`: chỉ vẽ (ui-kit, textrender) từ dữ liệu được đưa vào, trả về ảnh và vùng bấm.
- `services`: luồng riêng nói chuyện với bên ngoài (D-Bus, udev, công cụ dòng lệnh, file); gửi kết
  quả về vòng sự kiện qua kênh. Không gọi lên `ui` hay `app`.
- Compositor: `state` giữ `Comp`; `render` không biết `Comp` (nhận `Scene`); `wayland/` là nơi duy
  nhất cài handler của Smithay; `backend/` cài trait `Backend` để `Comp` không biết đang chạy trên
  phần cứng hay lồng.
- Trait chỉ đặt ở ranh giới thật, nơi có hai bản (thật / giả để test, hay hai backend):
  `Backend`, `ProcessLauncher` (compositor), `CompositorLink`, `SystemBackend` (thanh bar).

## Đường đi của một khung hình

![Đường đi của một khung hình](images/frame.svg)

Chi tiết và số đo: [Hiệu năng, mục Nhịp vẽ](performance.md#nhịp-vẽ). Những gì compositor đã làm được:
[Compositor](compositor.md).
