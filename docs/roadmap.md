# Hạn chế và việc tiếp theo

[← README](../README.md)

## Hạn chế hiện tại

Chỉ dùng GPU chính; ba desktop chỉ nằm trên màn hình chính, mỗi màn hình khác là một vùng cửa sổ tự do riêng;
chưa tự khoá trước khi máy ngủ (gập máy); chưa có chia sẻ màn hình.

Khay: chưa hiện chú thích khi rê chuột lên biểu tượng, chưa vẽ biểu tượng nhỏ cạnh mục menu, không hỗ trợ khay
kiểu X11 cũ (XEmbed). Phím bàn phím: chưa có đèn bàn phím; chỉnh độ sáng một màn hình (đèn nền laptop), chưa
chỉnh màn hình rời qua DDC. Ô "đang phát": chưa có thanh thời gian (đang ở phút nào, kéo để tua), chưa bấm vào
để mở cửa sổ trình phát. Lịch sử clipboard: không lưu vùng chọn để dán bằng nút giữa chuột. Night Light: chưa
tự dò vị trí (dùng vị trí KDE đã lưu), chưa chỉnh lịch ngay trong trung tâm điều khiển.

## Đã làm

- Thanh bar thật (layer-shell) và kênh IPC compositor ↔ bar.
- Kéo khe chỉnh tỉ lệ, popup grab, xdg-decoration.
- Chạy thẳng trên phần cứng, gõ tiếng Việt, app X11, đóng gói.
- HiDPI, khoá màn hình.
- Desktop 3 (cửa sổ tự do): kéo thả, thanh tiêu đề do compositor vẽ, xếp nửa / một phần tư
  màn hình, mép dính, đặt chỗ thông minh.

## Việc tiếp theo

1. Khoá trước khi máy ngủ (logind), chia sẻ màn hình (portal).
2. **Thanh bar**: thông báo (notification).
3. **Cho app GTK/Qt khớp kiểu chữ.** Giao diện của distro đã dùng kiểu 9 (như Zed, thêm hinting dọc); app ngoài đã cùng
   kiểu khử răng cưa và cùng độ đậm (thiết lập chữ chung, FreeType làm dày nét), nhưng vẫn nắn nét và
   trộn màu theo cách của FreeType, Qt.
4. **Đóng gói**: repo pacman riêng, ISO dựa trên CachyOS.
