# Cấu hình

[← README](../README.md)

Không bắt buộc. File `~/.config/tre/config`, đọc lúc vào phiên (riêng các dòng `bind.` ăn ngay khi lưu):

```text
scale = 1.5              # tỉ lệ cho mọi màn hình; "auto" (mặc định) = tự đoán theo cỡ màn hình
scale.HDMI-A-1 = 1       # riêng một màn hình (tên màn hình có trong session.log)
lock-after = 10          # khoá sau chừng này phút không dùng; 0 = không tự khoá
lock-command = swaylock  # dùng chương trình khoá khác thay cho tre-lock (không chạy chờ sẵn)
terminal = foot          # terminal mở bằng Super+Enter / Ctrl+Alt+T (mặc định tre-term, rồi konsole), kèm tham số được
gaps = 4                 # khe giữa các ô ở Desktop 2 (px); mặc định 0 (các ô sát nhau)
mode = auto              # chế độ màn hình; "auto" (mặc định) = độ phân giải màn hình đề nghị, tần số
                         # quét cao nhất; "preferred" = đúng chế độ màn hình đề nghị (thường 60 Hz)
mode.HDMI-A-1 = 2560x1440@75   # riêng một màn hình: độ phân giải, tần số (Hz) gần nhất; bỏ "@…" = cao nhất
night-light = 19:00-06:00      # lịch Night Light: "always" (luôn bật), "sun" (mặt trời lặn tới mọc, cần
                               # vị trí trong Night Light của KDE) hoặc giờ; mặc định theo KDE
clipboard-history = 50         # số mục lịch sử clipboard giữ (1 tới 2048, mặc định 20; mục ghim không tính)
accent = 3daee9                # màu nhấn của theme (mã màu, không viết dấu # vì # mở đầu ghi chú);
                               # mặc định 41c77c (xanh lá). Trang Accent của trung tâm điều khiển ghi dòng này
desktop-tabs = strip           # kiểu ba tab chọn desktop: classic (mặc định), strip, slices, edge; cũng chọn
                               # được ở trang Accent
bar = hidden                   # chế độ không thanh bar; shown (mặc định) = có. Super+Shift+F ghi dòng này
autostart-allow = org.gnome.Evolution-alarm-notify.desktop
                               # mục tự khởi động TRE bỏ qua mặc định mà vẫn muốn chạy (cách nhau bằng dấu
                               # cách): lịch nhắc của Evolution, light-locker, xiccd, pulseaudio (xem Phiên TRE)
bind.Super+B = run brave       # phím tắt riêng, xem Đổi phím tắt
```

Phím tắt tự đặt (`bind.…`): [Đổi phím tắt](shortcuts.md#đổi-phím-tắt).

## Màu nhấn

Đổi được lúc đang chạy: trang Accent trong trung tâm điều khiển, hoặc từ terminal:

```sh
tre --accent             # màu đang dùng và bảng màu chọn sẵn
tre --accent blue        # chọn theo tên trong bảng
tre --accent 3daee9      # hay mã màu bất kỳ (#3daee9, #3ae cũng được)
```

Chế độ và tỉ lệ từng màn hình: [Màn hình](display.md). Kiểu chữ: [Bộ render chữ](text-rendering.md#đổi-kiểu).
