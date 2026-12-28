# Màn hình

[← README](../README.md)

## Đổi chế độ hiển thị

Như System Settings → Display của KDE, không cần đăng xuất: trang Display trong trung tâm điều khiển, hoặc
từ terminal:

```sh
tre --output                                         # các màn hình: chế độ đang dùng, mọi chế độ nhận
                                                     # (* là chế độ màn hình đề nghị, [ ] là đang dùng)
tre --output HDMI-A-1 --mode 3840x2160@30 --scale 2  # đổi; chỉ cắm một màn hình thì bỏ tên được
tre --output --scale 150%                            # chỉ đổi tỉ lệ
tre --output --mode auto --scale auto                # về tự chọn, bỏ thiết lập riêng
```

Đổi chế độ thì bấm Keep (trên trang Display) hay Enter (trong terminal) trong 15 giây để giữ (`--yes`: giữ
luôn); không bấm thì màn hình tự quay lại chế độ cũ, phòng khi TV báo "no signal". Giữ rồi thì TRE nhớ cho
**màn hình đó** (theo EDID, ở `~/.config/tre/outputs.json`; ghi không được thì báo trong session.log), không theo cổng: TV 4K và màn 2K cắm cùng cổng
HDMI vẫn giữ chế độ, tỉ lệ riêng. Chỉ đổi tỉ lệ thì nhớ luôn. Lúc cắm màn hình vào, chế độ lấy theo thứ tự:
`mode` trong file cấu hình, TRE đã nhớ, KDE đã lưu, chế độ để TV không cắt mép, tự chọn; tỉ lệ cũng vậy (trừ
TV).

## Tần số quét

Nhiều màn hình 75/100/144 Hz vẫn đề nghị chế độ 60 Hz, nên compositor tự chọn tần số cao nhất ở độ phân giải
đề nghị (ví dụ 2560×1440: 100 Hz thay vì 59,95 Hz). Chế độ đang dùng và các tần số có sẵn ghi trong
session.log. Card không bật được chế độ đó thì tự lùi về chế độ màn hình đề nghị; màn hình báo "out of range"
hay nháy thì đặt `mode = preferred` hoặc một tần số thấp hơn.

## Màn hình tỉ lệ cao (HiDPI)

Lúc cắm màn hình, compositor tính mật độ điểm ảnh từ cỡ (mm) và độ phân giải rồi chọn tỉ lệ theo bậc 0,25 (ví
dụ laptop 14" 2880×1800 → 1,75; 13,3" Full HD → 1,25; màn 27" 2K → 1). Tỉ lệ đã chọn ghi trong session.log;
chưa vừa mắt thì thử bằng phím `Super+Ctrl+=`/`-` (tạm thời, tới lúc cắm lại), rồi nhớ bằng `tre --output
--scale …`. App mới (GTK4, Qt6, Firefox, Chromium, foot) vẽ sắc nét ở cả tỉ lệ lẻ; app cũ vẽ ở tỉ lệ nguyên
lớn hơn rồi được thu nhỏ. Thanh bar và màn khoá luôn nét.

## Màn hình đã chỉnh bên KDE

Màn hình (hay TV) đã chỉnh độ phân giải, tỉ lệ trong System Settings → Display của Plasma thì cắm vào phiên
này cũng ra như vậy: compositor nhận ra màn hình theo EDID như KWin và đọc `~/.config/kwinoutputconfig.json`
(cả chế độ KDE ghi dạng thông số quét `cvt`). `mode` hay `scale` đặt trong [file cấu hình](config.md) vẫn được
ưu tiên. Rút màn hình thì thanh bar chuyển sang màn hình còn lại, hoặc chờ màn hình cắm vào sau. Cổng báo rút
rồi cắm lại đúng màn hình đó trong 1,5 giây (màn hình mini, TV hay tự ngắt tín hiệu cắm một lần sau khi nhận
hình) thì coi như chưa rút: không tắt, không đặt lại chế độ, app không thấy gì.

## TV cắt mép hình (overscan)

Nhiều TV phóng to hình vào từ HDMI vài phần trăm khi nhận chế độ video chuẩn (720p, 1080p): mất một phần thanh
bar, mép cửa sổ. TV nào ghi trong EDID là luôn hiện đủ chế độ kiểu máy tính (như 1366×768) mà có thể cắt chế
độ video, thì compositor dùng chế độ máy tính cùng khuôn hình đó, thường cũng là độ phân giải thật của tấm nền
(TV "HD ready" 32" đề nghị 720p nhưng tấm nền 1366×768): hình vừa khít, chữ nét hơn. session.log ghi "TV không
cắt mép". Chỉ áp dụng khi chưa đặt `mode` trong cấu hình, chưa chọn trên trang Display (hay `tre --output`) và
chưa chọn độ phân giải khác trong KDE (KDE tự lưu chế độ TV đề nghị cho mọi màn hình nó từng thấy: cái đó
không tính). Vẫn bị cắt thì tắt trong menu hình ảnh của TV (Panasonic: "16:9 Overscan" → Off; hãng khác: "Just
Scan", "Screen Fit", "Full Pixel").
