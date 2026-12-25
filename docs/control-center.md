# Trung tâm điều khiển

[← README](../README.md)

<img src="images/control-center.png" alt="Trung tâm điều khiển" width="300">

Bấm nhóm biểu tượng trạng thái hoặc đồng hồ ở góc phải thanh bar. Nhóm này có một biểu tượng mạng: đang cắm
dây mạng thì là biểu tượng mạng dây (kể cả khi Wi-Fi cũng đang kết nối), không thì là Wi-Fi và vạch sóng.

- ô Wi-Fi và Bluetooth: bấm vòng tròn để bật/tắt, bấm phần còn lại để mở danh sách. Trang Wi-Fi:
  bấm mạng để kết nối (mạng có khoá thì gõ mật khẩu ngay dưới, Enter), bấm mạng đang dùng để ngắt.
  Trang Bluetooth: kính lúp để tìm, bấm thiết bị để kết nối/ngắt, thiết bị mới thì ghép đôi;
- ô Night Light (vòng tròn để bật/tắt, phần còn lại mở trang của nó) và ô Clipboard (mở lịch sử
  clipboard), xem hai mục bên dưới;
- ô Display (ghi độ phân giải · tần số · tỉ lệ đang dùng): trang của nó chỉnh tỉ lệ (− / +), tần số
  quét và độ phân giải của từng màn hình ngay lúc đang chạy, như System Settings → Display của KDE
  (xem [Đổi chế độ hiển thị](display.md#đổi-chế-độ-hiển-thị)). Độ phân giải lớn hơn hẳn độ phân giải màn hình đề nghị ghi
  "Scaled by display": màn hình nhận rồi tự thu nhỏ, không nét hơn (TV 1080p nhận 4K);
- nút Accent cạnh ô Display (vòng tròn tô màu nhấn đang dùng): trang của nó chọn màu nhấn của theme (desktop đang xem,
  công tắc đang bật, thanh trượt, viền cửa sổ đang chọn, vạch chia ô, màn khoá…) trong bảng 10 màu,
  hoặc gõ mã màu vào ô Custom color (gõ chữ số là bắt đầu gõ, Ctrl+V dán mã vừa chép, Enter áp dụng,
  Esc thôi). Đổi là thấy ngay ở mọi phần, TRE nhớ vào file cấu hình (`accent = …`). Chữ, biểu tượng
  trên nền màu nhấn tự chọn tối hay sáng cho dễ đọc. Cuối trang, mục Desktop tabs chọn kiểu ba tab
  desktop ở đầu thanh bar (từ 0.65.0), mỗi ô vẽ sẵn kiểu đó ở cỡ thật: Classic (mặc định, ba nút rời,
  biểu tượng nét viền), và ba kiểu biểu tượng đặc với mép chéo `/ / /`: Strip (dính thành một dải),
  Slices (ba mảnh rời), Edge (cao hết thanh bar, sát góc màn hình: đẩy chuột vào góc là trúng Desktop 1).
  Chỗ bấm nghiêng theo đúng mép vẽ. Chọn là đổi ngay, nhớ vào `desktop-tabs = …`;
- thanh trượt âm lượng (bấm biểu tượng loa để tắt tiếng) và độ sáng màn hình; tình trạng pin.
  Kéo thanh trượt chỉ vẽ lại đúng thanh đó (mỗi thanh là một thành phần có state riêng, như
  composable của Compose), một lần mỗi loạt sự kiện chuột, không vẽ lại cả bảng: trên máy yếu
  (i5-2450M) một thanh mất 1,6 ms, cả bảng ~35 ms. Mức đọc lại từ máy giữa lúc kéo không kéo thanh lùi;
- ô "đang phát" khi có trình phát nhạc mở: ảnh bìa, tên bài, ca sĩ · app, nút bài trước / phát-dừng /
  bài sau (trình phát nào thì xem mục [Phím phát nhạc](#phím-phát-nhạc));
- lịch tháng (‹ › để xem tháng khác, bấm tên tháng để về tháng này);
- khoá, đăng xuất, ngủ, khởi động lại, tắt máy (ba nút sau phải bấm hai lần);
- `Esc` để lùi một trang hay đóng bảng, bấm ra ngoài bảng cũng đóng;
- đi bằng bàn phím: `Tab`, mũi tên, `Enter`, `Space` ([bảng phím](bar.md#chế-độ-không-thanh-bar)).

Bảng dùng công cụ có sẵn trên CachyOS: `nmcli` (NetworkManager), `bluetoothctl` (bluez-utils), `wpctl`
(wireplumber), logind. Máy thiếu thứ gì thì ô đó ghi "Unavailable".

## Lịch sử clipboard

Như Klipper của KDE. `Super+V`, nút clipboard trên thanh bar (bên trái nút `+`, như biểu tượng Klipper trong
khay của KDE; bấm lần nữa để đóng) hoặc ô Clipboard trong trung tâm điều khiển: 20 thứ chép gần nhất (chữ, tệp
đã chép, ảnh PNG), mới nhất trên cùng, có dấu ✓ là thứ đang trong clipboard.

- gõ để tìm (không cần dấu: "tieng" ra "tiếng"; tệp tìm theo đường dẫn), mũi tên lên xuống để chọn,
  `Enter` hoặc bấm vào một mục để đặt lại nó vào clipboard (rồi `Ctrl+V` trong app), `Delete` hoặc
  nút × để xoá một mục, "Clear history" (bấm hai lần) để xoá hết trừ mục đã ghim; `Esc` xoá chữ đang
  tìm, bấm lần nữa để đóng;
- giữ đủ các định dạng app đưa ra lúc chép (như Klipper): HTML (dán vẫn còn chữ đậm, link), danh sách
  tệp (chép tệp trong Dolphin, chọn lại trong lịch sử rồi dán vào Dolphin vẫn ra tệp; mục hiện tên tệp
  và thư mục), RTF, JSON, XML…, mỗi định dạng tối đa 1 MB;
- rê chuột lên một mục (hay chọn bằng phím, rồi `→` để vào các nút) hiện các nút: ☆ ghim (mục đã ghim có sao vàng, không bị
  đẩy ra khi lịch sử đầy và không tính vào số mục, "Clear history" không xoá; có lọc All / Starred
  khi có mục đã ghim), mã QR (mục chữ: quét bằng điện thoại để chuyển chữ, link sang máy khác; nút
  "Copy as image" hoặc `Ctrl+C` chép mã ra ảnh), ✎ sửa chữ của mục (`Enter` hoặc `Ctrl+S` lưu,
  `Shift+Enter` xuống dòng, `Esc` huỷ; sửa mục đang trong clipboard thì clipboard đổi theo), × xoá;
- số mục giữ: `clipboard-history = 50` trong file cấu hình (1 tới 2048, mặc định 20), áp dụng khi thanh
  bar mở lại;
- app vừa chép rồi đóng vẫn dán được: clipboard trống thì bar đặt lại thứ mới nhất (Klipper cũng
  vậy). Đăng nhập lại, clipboard có sẵn thứ chép cuối của lần trước;
- tệp chép bằng app KDE dùng KSystemClipboard (nút "Copy to Clipboard" của Spectacle sau khi lưu ảnh):
  app chỉ có danh sách tệp mà vẫn báo có chữ và gửi chữ rỗng. Bar lấy đường dẫn tệp làm chữ của mục, và
  giữ clipboard thay app, nên dán vào terminal, ô chữ ra đường dẫn, dán vào Dolphin vẫn ra tệp;
- thứ chép từ trình quản lý mật khẩu (KeePassXC… đánh dấu bằng `x-kde-passwordManagerHint`) không
  bao giờ được lưu; chữ dài quá 512 KB, ảnh quá 24 MB cũng không lưu;
- lưu ở `~/.local/state/tre/clipboard/` (chỉ chủ máy đọc được), xoá thư mục này là mất hết.

Compositor có giao thức data-control (ext và wlr), nên `wl-copy`, `wl-paste`, cliphist… dùng được; và có vùng
chọn để dán bằng nút giữa chuột (primary selection) như KDE.

## Night Light

Như KDE: ban đêm màn hình ngả vàng cho đỡ chói. Ô Night Light trong trung tâm điều khiển để bật/tắt (màu
chuyển dần trong hơn một giây); trang của nó có thanh trượt nhiệt độ màu (1000 K vàng đậm tới 6500 K không đổi
màu, mặc định 4500 K) và lịch đang dùng.

- Lịch lấy từ Night Light của KDE (System Settings, file `~/.config/kwinrc`): luôn bật, giờ cố định,
  hoặc từ lúc mặt trời lặn tới lúc mọc ở vị trí KDE đã biết; lúc chuyển giữa ngày và đêm màu đổi dần
  trong 30 phút (hoặc thời gian đặt trong KDE). Chưa từng đặt trong KDE thì bật lên là ngả vàng luôn.
  Đặt lịch riêng cho phiên này bằng dòng `night-light = …` trong [file cấu hình](config.md).
- Bật/tắt và nhiệt độ chọn ở đây được nhớ (`~/.local/state/tre/night-light`), không đổi
  thiết lập của KDE.
- Đổi màu bằng bảng gamma của card màn hình (như KDE), nên ảnh chụp màn hình không bị ngả vàng. Chỉ
  có khi chạy thẳng trên phần cứng; chuyển sang TTY khác hay thoát phiên thì màu trở lại như cũ.

## Phím âm lượng và độ sáng

Các phím trên bàn phím (loa to/nhỏ, tắt tiếng, tắt micro, độ sáng màn hình) dùng được ngay, kể cả lúc đang
khoá màn hình. Mỗi lần bấm hiện một bảng mức nhỏ ở giữa, phía dưới màn hình, tự ẩn sau chưa đầy 2 giây; thanh
trượt trong trung tâm điều khiển đổi theo. Cách tính theo KDE (plasma-pa, PowerDevil), giữ phím thì lặp như
niri:

- âm lượng: mỗi lần 5%, giữ `Shift` thì 1%; không vượt 100%. Còn tiếng thì bật tiếng, về 0% thì
  tắt tiếng. Phím tắt tiếng / tắt micro bật tắt loa / micro mặc định;
- độ sáng: 20 nấc, mỗi nấc 5% (37% → 40%), `Shift` thì 1%; màn hình chỉ có ít mức thì mỗi lần một
  mức; thấp nhất vẫn giữ đèn nền sáng một mức, không tắt hẳn;
- giữ phím tăng/giảm thì lặp lại theo nhịp lặp phím; máy không có loa hay màn hình không chỉnh được
  độ sáng thì bảng mức báo như vậy.

## Phím phát nhạc

Phát/tạm dừng, dừng, bài tiếp, bài trước, tua tới/lui 5 giây điều khiển trình phát nhạc đang mở (Spotify,
Firefox, Chromium, mpv có mpv-mpris, VLC… mọi app có MPRIS), kể cả lúc khoá màn hình. Bảng mức hiện tên bài,
ca sĩ và tên app; bấm bài tiếp thì bảng đổi theo tên bài mới. Có nhiều trình phát thì chọn như KDE: trình đang
phát giữ quyền; trình đó dừng thì chuyển sang trình khác đang phát; không ai phát thì giữ trình vừa dùng. Giữ
phím tua thì tua liên tục; giữ phím bài tiếp không nhảy liền nhiều bài. Ảnh bìa: ảnh trong máy (`file://`,
Firefox, Chromium, mpv) đọc thẳng, ảnh trên mạng (`https://`, Spotify) tải bằng `curl`; đọc được PNG và JPEG.
