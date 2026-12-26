# Cài lên Debian 13 (trixie)

[← README](../../README.md) · [Cài lên CachyOS / Arch](../../docs/install.md)

Gói `.deb` cho Debian 13 amd64, dựng trong container podman từ cùng mã nguồn và cùng danh sách file với gói
Arch (`packaging/install-tree.sh`). Cài xong, màn hình đăng nhập (GDM, LightDM, SDDM…) có thêm phiên **TRE**;
hệ thống đang có giữ nguyên. TRE dùng lại đồ của desktop đã cài (GNOME, XFCE, KDE): terminal, trình hiện
thông báo, hộp hỏi mật khẩu, kho khoá, portal; phiên của desktop đó không bị đổi gì (kể cả chữ).

## Dựng gói

Trên một máy Linux có `podman` (không cần root, không cài gì lên máy):

```sh
git clone https://github.com/PrimarchDatNT/tre-de.git
cd tre-de
packaging/debian/build-deb.sh            # thêm --check để chạy cả test
```

Gói ra ở `~/inbox/tre-debian/tre-desktop_<phiên bản>-1_amd64.deb` (đổi bằng `--out DIR`), kèm kết quả
`lintian`. Lần đầu tải image Debian, Rust (ghim bản trong `packaging/debian/Containerfile`) và các crate; bộ
đệm nằm ở `~/.cache/tre-debian/`, lần sau nhanh hơn.

## Cài

```sh
sudo apt install ./tre-desktop_*_amd64.deb
```

apt cài thêm vài gói nhỏ (Recommends), chỉ khi máy chưa có thứ thay được: `mako-notifier | xfce4-notifyd`
(thông báo), `mate-polkit | lxpolkit` (hộp hỏi mật khẩu polkit, vì GNOME Shell không chạy trong phiên TRE),
`xdg-desktop-portal-gtk`, `xwayland`, một terminal nếu máy chưa có. Không kéo theo Qt hay KDE.

- Máy GNOME (task-gnome-desktop): đã có sẵn mọi thứ trừ `mako-notifier`, `mate-polkit` và `libseat1`: thêm
  chừng 0,15 MB tải về ngoài gói TRE (15 MB, cài cả thảy 65 MB).
- Máy XFCE (task-xfce-desktop): đã có `xfce4-notifyd`, `mate-polkit`, `xfce4-terminal`, GNOME Keyring; apt
  chỉ thêm `libseat1`, `libxcb-cursor0` và `xwayland` (XFCE chạy X11): chừng 1 MB tải về, 2,6 MB khi cài.

Màn hình đăng nhập đọc danh sách phiên lúc nó mở: cài trong lúc GDM đang hiện (qua ssh) thì phải đăng xuất,
khởi động lại máy hay `sudo systemctl restart gdm` mới thấy phiên TRE.

## Gỡ

```sh
sudo apt purge tre-desktop
sudo apt purge mako-notifier mate-polkit mate-polkit-common   # nếu chỉ cài cho TRE
```

`apt autoremove` không gỡ `mako-notifier`, `mate-polkit` (gói khác của GNOME gợi ý / cần một trình hiện thông
báo, một trình hỏi mật khẩu polkit, và hai gói này cũng tính). Để lại thì `mako.service` của `mako-notifier`
chạy ở mỗi lần vào GNOME, thua GNOME Shell tên D-Bus thông báo và ghi lỗi vào journal: gói chỉ giữ nó ngoài
phiên GNOME khi còn cài.

## Khác với gói Arch

- **Font:** Debian không có gói RobotoMono Nerd Font, nên gói đóng kèm ba kiểu TRE dùng (bản phát hành
  chính thức của nerd-fonts, Apache-2.0). Mọi font kèm theo nằm ở `/usr/share/fonts/truetype/tre/`; giấy phép
  gom trong `/usr/share/doc/tre-desktop/copyright`.
- **mako:** `mako-notifier` của Debian bật `mako.service` cho mọi phiên đồ hoạ. Gói thêm
  `/usr/lib/systemd/user/mako.service.d/tre-desktop.conf` để nó không chạy trong phiên GNOME, Plasma, XFCE (đã
  có trình hiện thông báo riêng); phiên TRE tự mở mako, hay xfce4-notifyd trên máy có XFCE.
- **Capability:** dpkg không giữ capability của file, nên `postinst` chạy `setcap` cho `tre`, `tre-bar`,
  `tre-taskman` (như PKGBUILD).
- **Máy XFCE:**
  - màn hình đăng nhập LightDM liệt kê phiên TRE (`/usr/share/wayland-sessions/tre.desktop`), mở nó trên một VT
    riêng (`XDG_SESSION_TYPE=wayland`). Debian chạy mọi phiên qua `/etc/X11/Xsession`, nên phiên TRE mở từ
    LightDM đọc `~/.xsessionrc` chứ không đọc `~/.profile` (như GDM);
  - terminal: `x-terminal-emulator` (xfce4-terminal);
  - thông báo: `xfce4-notifyd` của XFCE (bản trixie chạy trên Wayland bằng gtk-layer-shell), không cài mako;
  - hộp hỏi mật khẩu: `mate-polkit` của XFCE (gói `xfce4` cần nó) tự chạy cả trong phiên TRE;
  - kho khoá: GNOME Keyring, LightDM mở khoá bằng mật khẩu đăng nhập;
  - TRE không chạy `light-locker`, `xiccd`, `pulseaudio.desktop` (chỉ cho X11, làm Xwayland mở lúc vào phiên;
    xem [Phiên TRE](../../docs/session.md));
  - chụp màn hình: xfce4-screenshooter cần giao thức wlr-screencopy mà TRE không có, nên TRE tự chụp;
  - âm thanh: XFCE của Debian dùng PulseAudio (không có PipeWire, `wpctl`), nên thanh bar đổi âm lượng bằng
    `pactl` của nó;
  - app mặc định: XFCE không có danh sách riêng; lựa chọn trong "Default Applications" của XFCE nằm ở
    `~/.config/mimeapps.list`, có hiệu lực cả trong TRE.
- **Máy GNOME:**
  - terminal: `x-terminal-emulator` (chọn bằng `update-alternatives`), GNOME Terminal, Console, rồi mới
    konsole;
  - portal: các cổng của GTK (cổng của GNOME cần GNOME Shell);
  - app mặc định theo kiểu file: như GNOME (`tre-mimeapps.list` trỏ tới `gnome-mimeapps.list`, gói Arch trỏ
    tới danh sách của Plasma);
  - kho khoá: GNOME Keyring do GDM mở khoá lúc đăng nhập; Brave, Chrome dùng được như trong GNOME;
  - lịch nhắc của Evolution không tự chạy trong phiên TRE (~200 MB RAM); bật lại:
    `autostart-allow = org.gnome.Evolution-alarm-notify.desktop` trong `~/.config/tre/config`.
- **Chữ:** chữ của TRE không theo desktop nào (giống hệt bản Arch trên cùng màn hình). App trong phiên TRE nhận
  thiết lập chữ của TRE chỉ trong phiên (`FONTCONFIG_FILE` của phiên, portal Settings của tre-portal), không
  ghi vào `~/.config/fontconfig` hay gsettings, nên chữ của phiên GNOME, XFCE không đổi.
- **Chụp màn hình:** không có Spectacle (`kde-spectacle` kéo theo thư viện KDE, nên chỉ ở Suggests) thì TRE
  tự chụp, lưu PNG vào `~/Pictures/Screenshots` và báo bằng thông báo. Print: màn hình có con trỏ,
  Shift+Print: mọi màn hình, giữ Print: cửa sổ đang chọn, Super+Shift+S: vùng chọn bằng `slurp` nếu máy có
  (không thì cả màn hình).
- **Gõ tiếng Việt:** TRE dùng fcitx5 (`sudo apt install fcitx5 fcitx5-unikey`). ibus của GNOME không chạy
  trong phiên TRE, kể cả khi đăng nhập qua màn hình đăng nhập TRE (shell đăng nhập đọc
  `/etc/profile.d/im-config_wayland.sh`, im-config chọn ibus: `tre-session` bỏ các biến đó).
- **polkit:** `hyprpolkitagent` (trixie-backports; apt có thể kéo nó vào máy GNOME có bật backports) bật
  `hyprpolkitagent.service` cho mọi phiên Wayland. Gói thêm
  `/usr/lib/systemd/user/hyprpolkitagent.service.d/tre-desktop.conf` để nó không chạy trong phiên TRE, nơi
  TRE tự mở `mate-polkit` (nhẹ hơn: ~35 MB thay vì ~190 MB RAM sau lần hỏi đầu).
- **Màn hình đăng nhập TRE:** `sudo apt install greetd`, rồi `sudo tre-greeter-setup`. Trên Debian script
  dùng tài khoản `_greetd`, VT 7 như greetd của Debian, và ghi greetd vào `/etc/X11/default-display-manager`
  để lần nâng cấp gdm3, lightdm sau không tự bật lại màn hình đăng nhập cũ. `sudo tre-greeter-setup --undo`
  trả lại màn hình đăng nhập cũ (GDM, LightDM).
- **ananicy-cpp:** Debian không có gói, nên `/etc/ananicy.d/tre.rules` nằm đó mà không ai đọc.
