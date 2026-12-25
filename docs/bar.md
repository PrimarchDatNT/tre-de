# Thanh bar, menu ứng dụng, bảng gộp

[← README](../README.md)

## Thanh bar

Bấm biểu tượng desktop (tab, chia ô, tự do: Desktop 1, 2, 3) để chuyển desktop, bấm tab để chọn cửa sổ (tab có
biểu tượng của app, tên app và PID, không ghi tiêu đề cửa sổ cho gọn), bấm biểu tượng đóng trên tab, bấm `+`
để mở menu ứng dụng. Nhiều cửa sổ quá, không đủ chỗ: tab bỏ PID và rút tên app ngắn lại, rồi chỉ còn biểu
tượng (như thanh tác vụ của KDE); vẫn không đủ thì dải tab cuộn được (như thanh tab của Firefox): hai đầu có
nút `‹ N` / `N ›` ghi số tab đang ẩn mỗi bên (mờ khi bên đó hết tab ẩn). Lăn chuột trên dải tab để trượt từng
tab, bấm nút để trượt một trang, bấm phải vào nút để xem mọi cửa sổ của desktop đang xem trong trung tâm điều
khiển (tên app, tiêu đề, PID; bấm để chuyển tới, × để đóng). Cửa sổ vừa được chọn (Alt+Tab, phím tắt) thì dải
tab tự trượt tới tab của nó. Tab của cửa sổ đang chọn luôn vẽ đủ (tên app, PID, nút đóng) dù các tab khác đã
thu gọn, như tab của Chrome.

Bấm chuột giữa vào một tab để đóng cửa sổ đó (như tab của trình duyệt); bấm phải vào một tab để mở menu của nó
ngay dưới tab: tên app, PID, tiêu đề cửa sổ, chuyển sang desktop khác, thu nhỏ (cửa sổ ở Desktop 3), đóng,
đóng mọi cửa sổ của app đó.

### Biểu tượng của app

Biểu tượng trên tab là hình chính app cài (theo `Icon=` trong file .desktop của app, tìm trong hicolor và
/usr/share/pixmaps trước), không có thì của Papirus, cuối cùng là biểu tượng chung `application-default-icon`;
`tre-bar --icon-for <app_id>` in ra file tab dùng. Menu ứng dụng tìm theme đang dùng trước (Papirus vẽ lại
biểu tượng của app). Biểu tượng app (tab, menu) không lấy từ thư mục `Context=Status` của theme: đó là biểu
tượng khay một màu, có khi trùng tên app (Papirus có `panel/file-manager.svg`). App vừa cài, hoặc cài biểu
tượng sau khi cửa sổ đã mở, đang chỉ có biểu tượng chung thì được tìm lại khi app mở cửa sổ mới, hoặc khi mở
menu ứng dụng: không cần mở lại thanh bar.

### Spinner lúc vừa vào phiên

Bên trái khay ứng dụng, spinner `dots` của các công cụ Node (ora, npm: ⠋ ⠙ ⠹ ⠸ ⠼ ⠴ ⠦ ⠧ ⠇ ⠏, vẽ từng chấm nên
không cần font có chữ braille) quay trong lúc thanh bar còn đọc các phần của nó lúc mở: trạng thái máy (mạng,
Bluetooth, âm lượng, pin), khay ứng dụng, danh sách app, biểu tượng của menu ứng dụng, lịch sử clipboard. Xong
hết thì tắt; đọc xong trong 0,3 giây (đĩa đã nóng) thì không hiện; quá một phút cũng tắt.

## Menu ứng dụng

Bấm nút `+` trên thanh bar hoặc phím Super (bấm một mình): ô tìm kiếm và danh sách app của máy (file .desktop
trong `/usr/share/applications`, `~/.local/share/applications`; app ẩn hay dành riêng cho desktop khác thì
không hiện). Gõ để tìm mờ như fzf (tên, loại app, từ khoá, tên chương trình; không cần dấu: "trinh duyet" ra
Trình duyệt; gõ tắt "ffx" ra Firefox, "tlht" ra Thiết lập hệ thống; cú pháp của fzf: `^đầu`, `cuối$`,
`'đúng-chữ`, `!loại-trừ`), mũi tên hoặc chuột để chọn, Enter hoặc bấm để mở, Esc hoặc bấm ra ngoài để đóng.
App chỉ chạy một bản (Slack, Telegram, Discord…) đang mở thì nhảy về cửa sổ của nó, ở desktop nào cũng vậy;
app mở được nhiều cửa sổ (tre-term, trình duyệt) thì mở thêm cửa sổ mới. App hay mở đứng trước. App dòng lệnh
(htop…) mở trong terminal. Tìm mờ dùng thư viện nucleo-matcher (cách chấm điểm của fzf), chạy ngay trong thanh
bar.

Menu mở ngay, không đọc đĩa lúc bấm: danh sách app đọc ở luồng nền lúc thanh bar mở (mỗi lần mở menu đọc lại ở
nền, app vừa cài hiện sau một chút), biểu tượng của mọi app cũng tìm trước ở nền, chỉ đọc đĩa khi đĩa rảnh
(bấm Super lúc nó chưa xong thì nó được đọc như thường; dòng nào chưa có biểu tượng thì tạm hiện chữ cái đầu).
Trên ổ cứng quay, lần bấm Super đầu tiên sau khi vào phiên trước đây phải đợi vài giây.

Biểu tượng trên tab của cửa sổ mới và số lần mở app cũng đọc ghi ở luồng riêng (từ 0.70.3): trước đó mở một app
lần đầu trên ổ cứng quay đang bận làm bấm Super không thấy gì vài giây. Bấm nhiều lần trong lúc thanh bar bận
thì chỉ tính một lần, không mở rồi đóng ngay.

## Chế độ không thanh bar

Có từ 0.66.0. `Super+Shift+F` ẩn thanh bar ở cả ba desktop, cửa sổ dùng trọn màn hình; bấm lần nữa để hiện lại.
TRE nhớ vào `bar = hidden`. Lúc này phím Super mở một **bảng gộp** giữa màn hình thay cho menu ứng dụng: hàng
trên cùng chọn desktop, ghi pin và ngày giờ (bấm vào để xem lịch), bên trái là các cửa sổ đang mở (từ 0.67.0),
ở giữa là menu ứng dụng, bên phải là trung tâm điều khiển. `Super+V` mở nó ở lịch sử clipboard. Khi một cửa sổ
tự toàn màn hình (phim, F11) che thanh bar, phím Super cũng mở bảng này. Màn hình nhỏ thì bảng bớt dòng app,
trang dài hơn khung thì cuộn; hẹp quá (dưới 978 px) thì bỏ khung cửa sổ.

Khung cửa sổ nhóm theo desktop (đang xem trước, rồi 1 → 3), sau đó theo từng màn hình phụ; bấm một dòng để
chuyển tới (đang có cửa sổ khác toàn màn hình che nó thì cửa sổ đó thôi toàn màn hình). Rê chuột vào một dòng
thì hiện nút `×` để đóng và các nút số để chuyển cửa sổ sang desktop đó (từ 0.68.0); bảng ở lại để dọn tiếp.

Bảng làm cho bàn phím là chính (chuột vẫn dùng được như thường):

| Phím | Việc |
|---|---|
| gõ chữ | Tìm app và cửa sổ, bàn phím đang ở đâu cũng được (trừ khi trang bên phải đang có ô chữ: mật khẩu Wi-Fi, tìm clipboard, mã màu). Không app nào có tên chứa chữ đó mà có cửa sổ khớp thì `Enter` chuyển tới cửa sổ |
| `Tab` / `Shift+Tab` | Đi từng khối: danh sách app → các ô → thanh trượt → nhạc → app chạy nền → nút nguồn → desktop → ngày giờ → cửa sổ |
| `←` ở danh sách app | Sang khung cửa sổ, dòng ngang tầm; `↑` `↓` đi giữa các cửa sổ, `→` về danh sách app |
| `Delete` ở khung cửa sổ | Đóng cửa sổ đang chọn |
| `Ctrl+1` / `2` / `3` ở khung cửa sổ | Chuyển cửa sổ đang chọn sang Desktop 1 / 2 / 3, chỗ chọn đi theo nó |
| mũi tên | Đi từng nút; tới mép thì sang khung bên cạnh (`→` từ danh sách app vào nút ngang tầm dòng đang chọn, `↑` ở dòng đầu lên hàng desktop) |
| `Enter` | Bấm nút đang chọn: mở app, mở trang, sang desktop |
| `Space` | Bật / tắt ngay tại chỗ, không mở trang: Wi-Fi, Bluetooth, Night Light, tắt tiếng |
| `←` / `→` trên thanh trượt | Tăng giảm 5% (giữ `Shift`: 1%) |
| `PageUp` / `PageDown` khi đang mở lịch | Tháng trước / sau |
| `Esc` | Lùi một trang, về đúng ô vừa mở; ở trang ngoài thì đóng |

Các phím này dùng được cả trong trung tâm điều khiển mở từ thanh bar. Giữ `Enter` trên nút tắt máy không tính
là bấm hai lần. Rê chuột hay chọn một nút nguồn thì tên nút hiện ngay cạnh hàng nút.

![Bảng gộp: cửa sổ đang mở, menu ứng dụng, trung tâm điều khiển](images/hub.png)

## Khay ứng dụng chạy nền

App chạy nền (Discord, Steam, Telegram, fcitx5, nm-applet…) hiện biểu tượng trên thanh bar, bên trái nút
clipboard và nút `+`, và trong mục "Background apps" của trung tâm điều khiển:

- bấm trái: mở cửa sổ của app, cửa sổ đang ở desktop khác thì nhảy sang đó (app chỉ có menu thì mở
  menu);
- bấm phải: menu của app hiện ngay trong trung tâm điều khiển (mục có dấu tích, nút chọn, menu con,
  `‹` hoặc `Esc` để lùi);
- bấm giữa và cuộn chuột: chuyển cho app, mỗi app hiểu một kiểu (ví dụ đổi âm lượng);
- app cần chú ý (tin nhắn mới…) có chấm xanh ở góc biểu tượng; app báo "không quan trọng" chỉ hiện
  (chữ mờ) trong trung tâm điều khiển.

Khay theo chuẩn StatusNotifierItem qua D-Bus (như KDE, waybar). Dịch vụ ghi danh
`org.kde.StatusNotifierWatcher` nằm ở compositor, sống suốt phiên (như KDE đặt trong kded chứ không trong
plasmashell): thanh bar mở lại thì app vẫn giữ biểu tượng; app Electron (Slack, Discord…) thấy dịch vụ này
biến mất là gỡ biểu tượng luôn, không ghi danh lại. Chạy thanh bar riêng mà máy chưa có dịch vụ đó thì bar tự
làm; máy đã có cái khác (KDE đang chạy) thì dùng chung cái đó. Biểu tượng lấy từ ảnh app gửi, hoặc tìm theo
tên trong theme biểu tượng (theme GTK đang chọn, rồi breeze-dark, Papirus, Adwaita, hicolor; đặt
`TRE_ICON_THEME` để chọn theme khác); biểu tượng một màu ("-symbolic") được tô sáng cho hợp nền tối. Mỗi theme
chỉ nhớ danh sách thư mục (theo index.theme), không nhớ từng file, nên theme lớn như Papirus (300 nghìn file)
không tốn RAM.
