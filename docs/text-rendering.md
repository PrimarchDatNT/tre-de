# Bộ render chữ

[← README](../README.md)

`font-lab` xuất cho mỗi font ba ảnh: nền tối, nền sáng, và một từ phóng to 8 lần để soi từng điểm ảnh. Mỗi ảnh
so sánh 9 kiểu render:

| Kiểu | Hinting | Khử răng cưa | Vị trí | Trộn màu | Làm đậm |
|---|---|---|---|---|---|
| 1. Thô | không | xám | làm tròn | sRGB | không |
| 2. Kiểu Linux mặc định | đầy đủ | xám | làm tròn | sRGB | không |
| 3. Kiểu Windows (ClearType) | đầy đủ | điểm con RGB | làm tròn | sRGB | không |
| 4. Kiểu macOS | không | xám | lẻ 1/4 px | tuyến tính | 0.1 px |
| 5. Kiểu cũ của distro (tới 0.26) | nhẹ | xám | lẻ 1/4 px | tuyến tính | 0.08 px |
| 6. Điểm con RGB, trộn tuyến tính | nhẹ | điểm con RGB | lẻ 1/4 px | tuyến tính | không |
| 7. Như terminal Zed | của font, cho LCD | điểm con RGB | lẻ 1/4 px | DirectWrite | không |
| 8. Như Zed, xám | của font | xám | lẻ 1/4 px | DirectWrite | không |
| 9. Mặc định: như Zed, hinting dọc | dọc (tự động), mọi font | điểm con RGB | lẻ 1/4 px | DirectWrite | không |

Xem ảnh ở tỉ lệ 100% (Cmd+0 trong Preview); phóng to thu nhỏ sẽ làm mất khác biệt. Mọi thiết lập nằm trong
`textrender::Settings`, chỉnh rồi chạy lại `font-lab` để so sánh.

## Kiểu mặc định

**Kiểu mặc định của distro là kiểu 9** (`Settings::RECOMMENDED` = `Settings::UI_LCD`): thanh bar, trung tâm
điều khiển, menu ứng dụng, màn khoá, màn đăng nhập và thanh tiêu đề do compositor vẽ đều dùng thiết lập này
(qua `ui_kit::fonts`). Mỗi đoạn chữ được vẽ ở độ phân giải thật của màn hình (có tính tỉ lệ HiDPI), nên điểm
con không bị co giãn làm nhoè.

Kiểu 7 làm đúng như terminal của Zed trên Linux (đọc mã nguồn Zed 1.31, `gpui_wgpu`). Zed cũng dựng nét bằng
Skrifa (qua swash) và tô bằng zeno, nên dùng cùng tham số thì ra cùng điểm ảnh:

- Hinting: chỉ dẫn trong font (font không có thì bộ hinting tự động), nhắm màn LCD ngang, giữ nguyên
  khoảng tiến của chữ.
- Điểm con RGB: mỗi kênh R, G, B là độ phủ của nét dịch +0,3 / 0 / −0,3 px. Ảnh mỗi chữ chỉ rộng bằng
  khung nét (như zeno tự tính), nên mép nét trùng lưới điểm ảnh không có viền màu, chữ sắc.
- Vị trí lẻ 1/4 px theo chiều ngang, chiều dọc làm tròn.
- Trộn màu kiểu DirectWrite (chép từ Windows Terminal): trộn trên giá trị sRGB, độ phủ chỉnh theo gamma
  1.8 và độ sáng màu chữ; chữ tối được tăng tương phản 0.5. Chữ sáng trên nền tối nhờ vậy đầy đặn.

`crates/textrender/tests/zed_parity.rs` so với một đoạn ảnh chụp thật terminal Zed trên lapHP: lệch tối đa
2/255 mỗi kênh (Zed trộn bằng số thực trên GPU), kiểu cũ lệch tới 111/255.

Kiểu 9 là kiểu 7 với một khác biệt: hinting dọc cho mọi font (`Hinting::Light`: bộ hinting tự động của Skrifa,
chỉ nắn chiều dọc, như nguyên tắc 2 của Rougier, “Higher Quality 2D Text Rendering”, JCGT 2013). Google Sans
và RobotoMono Nerd Font Propo không có chỉ dẫn hinting, chỉ có bảng `prep` 7 byte do `gftools fix-unhinted`
thêm vào; Skrifa (như FreeType) thấy bảng đó thì coi font là có hinting và chạy bộ chỉ dẫn, mà bộ này không có
gì để chạy, nên ở kiểu 7 chữ ra y như không hinting: nét ngang (gạch ngang của H, e; đỉnh của T, x) vắt qua
hai hàng điểm ảnh xám. Với hinting dọc chúng gọn vào một hàng. Đo trên Google Sans 11–20 px, chữ sáng trên nền
tối: điểm ảnh xám ở mép nét ngang giảm 18–43%; bề rộng dòng không đổi (chiều ngang không nắn, khoảng tiến giữ
nguyên); Noto Sans (có chỉ dẫn ttfautohint) gần như không đổi. Đổi lại, lượng mực lệch theo cỡ chữ vài phần
trăm (nét bị kéo về lưới). Test `default_hints_fonts_without_instructions_vertically` kiểm cả ba điều (chạy
khi máy có font).

## Đổi kiểu

Đổi kiểu khi cần, bằng biến môi trường của phiên: `export` trong `~/.zprofile` (hoặc `~/.profile`; màn đăng
nhập TRE mở phiên qua shell đăng nhập), hoặc đặt trước lệnh `tre` khi chạy lồng:

- `TRE_TEXT_AA=rgb` (mặc định), `bgr` (màn có điểm con xếp B, G, R), `gray` (khử răng cưa xám như Zed,
  hợp màn xoay đứng hay TV tự co giãn hình), `classic` (kiểu 5, kiểu cũ). Chưa đặt thì compositor chọn
  theo màn hình đầu tiên, cùng kiểu với app ([Chữ của app](session.md#chữ-của-app)): màn báo B, G, R thì
  `bgr`, điểm con xếp dọc thì `gray`, còn lại giữ mặc định. Không theo thiết lập chữ của KDE, GNOME hay XFCE:
  cùng một màn hình thì chữ của TRE giống hệt nhau trên mọi máy.
- `TRE_TEXT_HINT=slight` (mặc định, hinting dọc), `full` (hinting của font, đúng như terminal Zed, kiểu 7),
  `none` (không hinting). Chưa đặt thì giữ mặc định.
- `TRE_TEXT_GAMMA` (1.0…2.2, mặc định 1.8) và `TRE_TEXT_CONTRAST` (từ 0, mặc định 0.5 với điểm con, 1.0
  với xám): như `ZED_FONTS_GAMMA`, `ZED_FONTS_SUBPIXEL_ENHANCED_CONTRAST` của Zed.

## Chọn font

Chữ giao diện luôn là Google Sans biến thiên của gói, đậm hơn một chút (`UI_WEIGHT_BOOST`); không theo font
đã chọn trong KDE hay desktop nào khác (trước đây TRE dùng font chung của KDE nếu có). Không có Google Sans
(máy dev chưa cài gói) thì RobotoMono Nerd Font Propo, không có nữa thì một font đơn cách thường gặp.

File font tìm theo tên (`textrender::Font::find`, không qua fontconfig nên không phụ thuộc `/etc/fonts` của
distro), thư mục của gói trước: `$TRE_FONT_DIR`, `/usr/share/fonts/truetype/tre` (gói Debian),
`/usr/share/fonts/TTF` (gói Arch), rồi thư mục font trong thư mục nhà, rồi thư mục font khác của hệ thống. Một
bản cùng tên khác phiên bản trong `~/.local/share/fonts` không thay được font của gói. Gói Debian và Arch cài
đúng cùng các file (Google Sans, Lucide, RobotoMono Nerd Font Propo 3.5.1), nên chữ của TRE ra giống nhau
từng điểm ảnh trên hai distro.

## Biểu tượng

Biểu tượng (Wi-Fi, loa, pin, nút nguồn, nút thanh tiêu đề…) là ký tự của font Lucide, vẽ như chữ bằng cùng bộ
render, làm font dự phòng sau font chữ (`textrender::IconFonts`). Mỗi biểu tượng Lucide là một ô vuông một cỡ
chữ đặt trên đường chân chữ, nên được hạ xuống cho tâm ô trùng tâm dòng chữ (`Renderer::with_icon_font`). Ký
tự vùng dùng riêng (U+E000…U+F8FF) lấy từ font biểu tượng trước font chữ, vì có font chữ cũng gán hình cho
vùng này. Biểu tượng dùng đặt tên trong `ui_kit::lucide`, mã ký tự theo `font/codepoints.json` của gói npm
`lucide-static` cùng phiên bản với font trong `PKGBUILD`; thêm biểu tượng mới thì tra tên ở
<https://lucide.dev/icons/> rồi lấy mã trong file đó. Biểu tượng Lucide không có thì vẫn lấy được từ
RobotoMono Nerd Font Propo (font dự phòng sau Lucide).
