# Phiên TRE và app trong phiên

[← README](../README.md)

## Log và app tự khởi động

Log của phiên nằm ở `~/.local/state/tre/session.log` (lần trước: `session.log.old`).
Tự khởi động app (mở sau khi thanh bar vẽ khung đầu tiên, hoặc sau 10 giây nếu thanh bar chưa lên: vừa
vào phiên, đĩa còn nguội, fcitx5, cổng KDE, KDE Connect mở cùng lúc thì giành ổ cứng với thanh bar, như
KDE mở app sau khi panel đã lên; session.log ghi thanh bar hiện sau bao nhiêu giây):
- Theo chuẩn freedesktop: các mục trong `~/.config/autostart` và `/etc/xdg/autostart`, như khay cập
  nhật của CachyOS hay KDE Connect. Mục dành riêng cho desktop khác (`OnlyShowIn=KDE`…) thì bỏ qua;
  tắt một mục bằng file cùng tên có `Hidden=true` trong `~/.config/autostart`.
- Vài mục TRE bỏ qua mặc định, bật lại bằng `autostart-allow = <tên>.desktop` trong [cấu hình](config.md):
  - lịch nhắc của Evolution (`org.gnome.Evolution-alarm-notify.desktop`, máy GNOME): kéo theo
    evolution-data-server và tài khoản online, chừng 200 MB RAM;
  - `light-locker.desktop` (máy XFCE): khoá màn hình X11 của LightDM, mở Xwayland lúc vào phiên và khoá
    chồng lên tre-lock khi logind bảo khoá;
  - `xiccd.desktop` (máy XFCE): daemon màu chỉ cho X11, chỉ để mở Xwayland lúc vào phiên;
  - `pulseaudio.desktop` (máy chạy PulseAudio, như Debian XFCE): nạp module X11 vào PulseAudio, làm
    Xwayland (~60 MB) mở ngay lúc vào phiên.
- Trình hiện thông báo: máy có XFCE thì dùng lại `xfce4-notifyd` của nó (chạy trên Wayland bằng
  layer-shell, không cần cài thêm gói); máy khác dùng `mako`, nếu máy có: cùng màu với thanh bar (cấu
  hình kèm theo ở `/usr/share/tre/mako.conf`; có `~/.config/mako/config` thì dùng file đó, kể cả trên máy
  XFCE); `mako.service` đang chạy với cấu hình mặc định thì TRE tắt nó để mở bản của mình. Bấm thông báo
  để mở đúng chỗ trong app, bấm phải để ẩn.
- Trình hỏi mật khẩu polkit (bản KDE `polkit-kde-agent` nếu có, không thì bản GNOME, MATE, LXQt), để
  pkexec, Pamac, System Settings hỏi được mật khẩu: mục tự khởi động của nó chỉ dành cho KDE
  (`OnlyShowIn=KDE`), trước 0.43.0 trong TRE không ai mở nên pkexec báo "Error creating textual
  authentication agent". Đã có mục tự khởi động nào mở nó (ví dụ bản sao trong `~/.config/autostart`
  thêm `TRE` vào `OnlyShowIn`) thì không mở lần nữa.
- Bộ gõ `fcitx5` luôn được mở nếu máy có cài. Nếu phiên khác của bạn (Plasma ở VT khác) đang giữ
  fcitx5 thì phiên này lấy lại, để gõ được tiếng Việt.
- Thêm lệnh riêng: mỗi dòng một lệnh trong `~/.config/tre/autostart`.

Đăng xuất (hay `quit`): compositor tắt `tre-session.target`, rồi dừng mọi tiến trình còn sót trong scope của
phiên mà nó mở ra (app tự khởi động như at-spi-bus-launcher, app mở từ thanh bar, tiến trình chạy nền mở
trong terminal của TRE): SIGTERM, sau 2 giây SIGKILL. Như `KillUserProcesses=yes` cho riêng phiên TRE, để
logind đóng phiên và user manager dừng theo (`app/session_end.rs`). Tiến trình có trước compositor (shell
TTY khi mở `tre-session` bằng tay) không bị đụng. Muốn một việc sống qua lần đăng xuất: `systemd-run --user`.

`loginctl lock-session` (cả công cụ khoá của GNOME, XFCE, hook trước khi ngủ máy) khoá phiên TRE như
Super+L (`services/logind.rs`).

## Terminal

`Super+Enter` mở tre-term, terminal của TRE ở repo riêng [tre-term](https://github.com/PrimarchDatNT/tre-term)
(gói `tre-term`): lõi alacritty_terminal và bộ giao diện GPUI của Zed, chữ vẽ như terminal trong Zed, font và
màu lấy từ thiết lập Zed. Phím tắt và cách dựng xem README của repo đó. Không cài tre-term thì `Super+Enter`
mở konsole (Arch); trên Debian thì terminal mặc định của máy (`x-terminal-emulator`), rồi terminal của
desktop đã cài (GNOME Terminal, Console, xfce4-terminal, konsole). Muốn terminal khác: `terminal =` trong
[cấu hình](config.md).

App tự mở terminal, chỉ trong phiên TRE và khi có tre-term (Plasma và desktop khác không đổi gì):

- App dùng GLib, như khay và thông báo của Cachy-Update: tìm `xdg-terminal-exec` trong PATH. TRE có bản của mình ở
  `/usr/lib/tre/bin`, đứng đầu PATH của phiên và của systemd --user; đăng xuất thì bỏ đúng thư mục đó khỏi PATH của systemd.
- CachyOS Hello, Kernel Manager, Shelly: chạy thẳng `alacritty` nếu có. Mở từ menu hay tự khởi động thì chúng thấy
  `/usr/lib/tre/cachyos/alacritty`, là tre-term. Alacritty mở từ menu vẫn là Alacritty.

## Chữ của app

Chữ của TRE và của mọi app khử răng cưa cùng một kiểu (compositor `domain/font_settings.rs`,
`app/session.rs`). Thiết lập là của TRE, không theo desktop nào (KDE, GNOME, XFCE): khử răng cưa điểm con theo
cách xếp mà màn hình đầu tiên báo (màn không báo thì R, G, B ngang như terminal của Zed), hinting nhẹ. Thiết lập
đó được chép sang chỗ từng loại app đọc:

| Chữ của | Arch | Distro khác (Debian…) |
|---|---|---|
| TRE (thanh bar, thanh tiêu đề, màn khoá) | biến `TRE_TEXT_AA`, `TRE_TEXT_HINT` ([Bộ render chữ](text-rendering.md#đổi-kiểu)) | như Arch |
| app Qt (konsole, Dolphin), Chromium, Electron, mọi app đọc fontconfig | `~/.config/fontconfig/conf.d/90-tre-text.conf` | `FONTCONFIG_FILE=$XDG_RUNTIME_DIR/tre/fonts.conf` |
| app GTK, Chromium, Electron (Brave, Slack, VS Code) | gsettings `org.gnome.desktop.interface` | portal Settings của tre-portal (`$XDG_RUNTIME_DIR/tre/app-text`) |
| app X11 (qua xwayland-satellite) | tài nguyên Xft (`xrdb`, chép vào lúc Xwayland mở) | như Arch |

Ngoài Arch, máy thường còn chạy desktop khác trên cùng tài khoản (Debian cài GNOME, XFCE), nên TRE không ghi gì
vào `~/.config` hay dconf: tệp fontconfig của phiên đọc cấu hình của hệ thống rồi thêm luật của TRE, app GTK 3
(`GTK_USE_PORTAL=1`) và GTK 4 đọc ba khoá chữ qua portal (`Settings=tre;kde;gtk;` trong `tre-portals.conf`).
Bản Debian cũ đã ghi `90-tre-text.conf` thì TRE xoá nó. Phiên kết thúc thì `FONTCONFIG_FILE`,
`FREETYPE_PROPERTIES`, `XDG_CURRENT_DESKTOP=TRE` được bỏ khỏi môi trường của systemd, D-Bus, để phiên GNOME, XFCE
mở ngay sau đó không thừa hưởng.

Đừng sửa tay tệp `90-tre-text.conf` (TRE ghi lại mỗi lần vào phiên); muốn luật riêng thì thêm vào
`~/.config/fontconfig/fonts.conf`, fontconfig đọc tệp đó sau (cả trong tệp của phiên). Trong Plasma, Chromium
đọc thẳng thiết lập KDE qua Qt; ở đây nó đọc qua GTK, thiếu gsettings (hay portal) thì chữ bị khử răng cưa xám,
mảnh hơn.

Trong phiên TRE, FreeType làm dày nét chữ (`FREETYPE_PROPERTIES`, giá trị ở `font_settings::FREETYPE_DEFAULT`;
compositor đặt cho mọi app nó mở và cho app mở qua D-Bus, systemd). Qt chỉ chỉnh gamma khi trộn chữ của font
dạng CFF; font TrueType (RobotoMono, Noto Sans) bị trộn thẳng theo độ phủ nên chữ sáng trên nền tối mảnh hơn
chữ của TRE và của Zed. Đo trên lapHP (RobotoMono Nerd Font Medium 16 px, lượng mực của nét): Zed 681, konsole
625, konsole làm dày nét 683. Đã tự đặt `FREETYPE_PROPERTIES` thì TRE giữ nguyên; muốn tắt làm dày nét thì
`export FREETYPE_PROPERTIES=autofitter:no-stem-darkening=1` trong `~/.zprofile`. Chữ của TRE và của Zed không
qua FreeType nên không đổi.

## Giao diện app Qt, sáng / tối

App Qt (konsole, Dolphin…) dùng theme, màu, font đã chọn trong KDE nếu máy có plasma-integration, và gõ tiếng
Việt qua fcitx5-qt.

Giao diện sáng / tối theo KDE: như Plasma, phiên đặt `XDG_CONFIG_DIRS` có `~/.config/kdedefaults` (bộ màu, bộ
biểu tượng, con trỏ của giao diện KDE đang chọn, ví dụ Breeze Dark) và chuyển nó cùng
`QT_QPA_PLATFORMTHEME=kde` cho các dịch vụ D-Bus/systemd. Cổng KDE lấy sáng / tối theo bảng màu Qt của nó:
thiếu `QT_QPA_PLATFORMTHEME` thì nó báo giao diện sáng, Brave, Chromium, app Electron hiện màu sáng dù KDE
đang dùng giao diện tối.

## Hộp chọn tệp, in, “mở bằng…”

Hộp "mở bằng…", in, chụp màn hình của app GTK, Chromium, Electron và Flatpak là của KDE như trong Plasma
(xdg-desktop-portal dùng bản KDE theo `tre-portals.conf`, cần `xdg-desktop-portal-kde`), và nổi giữa cửa sổ
của app đã mở nó (giao thức xdg-foreign).

Hộp chọn tệp (Open, Save As, chọn thư mục) của mọi app là tre-filemanager nếu máy có bản có `--file-dialog`:
cổng `tre-portal` (`crates/portal`, D-Bus tự chạy khi app hỏi) chạy `tre-filemanager --file-dialog` cho từng
hộp thoại, đưa bộ lọc kiểu tệp (MIME đổi ra mẫu tên theo shared-mime-info), thư mục, tên gợi ý;
tre-filemanager hỏi trước khi lưu đè và nổi trên cửa sổ app (xdg-foreign). Không có tre-filemanager (tìm trong
PATH, `~/.local/bin`) hay nó lỗi thì cổng chuyển nguyên lời gọi sang cổng KDE (không có thì GTK):
xdg-desktop-portal không tự đổi cổng khi cổng được chọn hỏng, nên `tre-portal` luôn phải trả lời.

Luôn dùng hộp của KDE: `systemctl --user set-environment TRE_FILE_DIALOG=kde` rồi `pkill -x tre-portal`
(`unset-environment` để quay lại).

App Qt có plasma-integration (Telegram, Dolphin, Kate…) mặc định tự vẽ hộp KDE trong tiến trình của nó, không
qua portal: phiên đặt `PLASMA_INTEGRATION_USE_PORTAL=1` cho chúng hỏi portal, app GTK 3 `GTK_USE_PORTAL=1`.
Hai biến chỉ đặt cho app mở trong phiên, không chuyển cho dịch vụ D-Bus (cổng KDE là app Qt: nó không được hỏi
lại portal).

## App mặc định

Mở file theo app mặc định của KDE: ảnh bằng Gwenview, thư mục bằng Dolphin, video bằng Haruna…; app bạn tự
chọn (`~/.config/mimeapps.list`, chỉnh trong System Settings của Plasma) vẫn được ưu tiên. App mặc định chỉ
cho phiên TRE (KDE không đổi theo) đặt trong `~/.config/tre-mimeapps.list` (phiên đặt
`XDG_CURRENT_DESKTOP=TRE`), ví dụ `inode/directory=tre-filemanager.desktop;` để mở thư mục bằng trình quản lý
tệp khác.

## Gõ tiếng Việt

App GTK và app Wayland khác gõ tiếng Việt qua giao thức text-input v3. Chromium và app Electron (Slack, VS
Code, Discord…) chạy Wayland với `--enable-wayland-ime` mặc định dùng text-input v1 (KDE có, distro này
không), nên cần thêm `--wayland-text-input-version=3`.

## Dịch vụ systemd của phiên

Dịch vụ systemd của người dùng gắn với phiên đồ hoạ (`WantedBy=graphical-session.target`, vd dịch vụ tự viết
chèn font cho Slack) chạy trong phiên TRE như trong Plasma (0.64.6): chuyển biến môi trường cho systemd xong,
compositor bật `tre-session.target` (`/usr/lib/systemd/user`), target này kéo theo `graphical-session.target`;
thoát phiên thì tắt nó, dịch vụ `PartOf=graphical-session.target` (portal…) dừng theo. Phiên trước bị sập thì
`tre-session` tắt target cũ trước khi mở compositor, compositor chờ dịch vụ cũ dừng hết rồi mới bật lại. Đăng
nhập TRE ở hai TTY thì target là chung: phiên thoát sau cùng mới tắt nó (khoá
`$XDG_RUNTIME_DIR/tre-session.lock`). Trước 0.64.6 không có target này nên những dịch vụ đó không bao giờ chạy
trong phiên TRE. TRE không bật `xdg-desktop-autostart.target`: app tự khởi động vẫn do compositor mở (không mở
hai lần).

## Chụp màn hình

Dùng Spectacle của KDE (gói `spectacle`): `Print` mở Spectacle, `Shift+Print` chụp cả màn hình, `Super+Print`
chụp cửa sổ đang chọn, `Super+Shift+S` kéo chọn một vùng; mọi chế độ trong cửa sổ Spectacle cũng dùng được
("cửa sổ dưới con trỏ" lấy ngay cửa sổ đang có con trỏ, không chờ bấm chọn). Spectacle trên Wayland chỉ chụp
qua KWin, nên compositor tự làm dịch vụ D-Bus `org.kde.KWin.ScreenShot2` giống KWin
(`services/screenshot.rs`). Chưa quay video màn hình được.

## Thiết bị cắm vào

Như Device Notifier của KDE: cắm điện thoại hay máy ảnh ở chế độ truyền tệp (MTP / PTP) thì hiện thông báo
"Pixel 6a connected", bấm vào để xem tệp trong máy bằng Dolphin (`mtp:/`, cần `kio-extras`); cắm USB hay thẻ
nhớ thì hiện tên ổ và dung lượng, bấm vào để gắn ổ (`udisksctl`) rồi mở bằng trình quản lý tệp mặc định
(`xdg-open`, như mở thư mục từ app khác). Rút ra thì thông báo tự đóng. Chuột, bàn phím, điện thoại chỉ bật gỡ
lỗi (ADB) không báo. Thanh bar nghe udev (`services/devices.rs`), thông báo đi qua mako.
