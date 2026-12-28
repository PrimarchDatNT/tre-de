# Cài lên Debian 13 (trixie)

[← README](../../README.md) · [Cài lên CachyOS / Arch](../../docs/install.md)

Gói `.deb` cho Debian 13 amd64, dựng trong container podman từ cùng mã nguồn và cùng danh sách file với gói
Arch (`packaging/install-tree.sh`). Cài xong, màn hình đăng nhập (GDM, LightDM, SDDM…) có thêm phiên **TRE**;
hệ thống đang có giữ nguyên. TRE dùng lại đồ của desktop đã cài (GNOME, XFCE, KDE): terminal, trình hiện
thông báo, hộp hỏi mật khẩu, kho khoá, portal; phiên của desktop đó không bị đổi gì (kể cả chữ).

## Cài bằng một lệnh (bộ cài)

Bộ cài gồm `install-tre.sh`, ba gói `.deb` (tre-desktop, tre-term, tre-filemanager), `README.txt` và
`SHA256SUMS`, trong một tệp nén. Chép tệp nén sang máy Debian 13 amd64 rồi:

```sh
tar xzf tre-debian-0.71.1.tar.gz && cd tre-debian-0.71.1
./install-tre.sh
```

Script kiểm máy là Debian 13 amd64 (`--force` bỏ qua), kiểm `SHA256SUMS`, luôn cài tre-desktop, hỏi có cài
thêm Tre Term và tre-filemanager không (Enter là có), rồi cài mọi gói đã chọn bằng **một** lệnh
`sudo apt-get install --install-recommends` để apt giải phụ thuộc cùng lúc. Gói nào máy đã có bản bằng hay mới
hơn thì bỏ qua (không bao giờ hạ cấp), nên chạy lại bao nhiêu lần cũng được. Cài xong nó in các bước tiếp
theo: đăng xuất và chọn phiên TRE, fcitx5 để gõ tiếng Việt, màn hình đăng nhập TRE (tuỳ chọn), cách gỡ.

| Tham số | Làm gì |
|---|---|
| `-y`, `--yes` | cài cả ba, không hỏi |
| `--no-term`, `--no-filemanager` | không cài Tre Term / tre-filemanager (không hỏi) |
| `--uninstall` | gỡ hẳn (purge) các gói TRE, trả lại màn hình đăng nhập cũ nếu đang dùng màn hình của TRE |
| `--force` | chạy cả trên máy không phải Debian 13 amd64, hay bằng root |
| `--help` | cách dùng |

Chạy bằng tài khoản thường có sudo (script từ chối chạy bằng root nếu không có `--force`). Stdin không phải
terminal mà không có `--yes` thì dùng câu trả lời mặc định. Các gói apt kéo theo lúc cài (máy GNOME:
`mako-notifier`, `mate-polkit`, `libseat1`…) được ghi ở `/var/lib/tre-installer/pulled-packages`; `--uninstall`
gỡ chúng cùng các gói TRE, chỉ khi không gói nào khác của máy còn cần (apt chạy thử trước), nên gỡ xong máy về
đúng danh sách gói lúc trước.

Đã thử (2026-12-26) trên máy ảo Debian 13 GNOME và XFCE nguyên bản, bộ cài `tre-debian-0.71.1`:
- chạy có terminal, trả lời C / k (GNOME: Tre Term có, tre-filemanager không; XFCE ngược lại), rồi `--yes`
  cài nốt gói còn lại, chạy lần ba thì "Không có gì cần cài";
- apt cài kèm: GNOME `libseat1 libxcb-cursor0 mako-notifier mate-polkit mate-polkit-common` (tải 165 KB);
  XFCE `libseat1 libxcb-cursor0 xwayland` (949 KB); Tre Term, tre-filemanager không kéo thêm gì;
- vào phiên TRE (GDM sau `systemctl restart gdm3`, LightDM sau `restart lightdm`): File Manager mở từ menu
  ứng dụng, chữ bằng font của gói TRE; Open của Text Editor (GNOME) và Ristretto (XFCE) hiện hộp của
  tre-filemanager (Mousepad tự dựng hộp chọn tệp của GTK, có ô bảng mã, nên không đi qua portal và giữ hộp
  của GTK); Super+Enter mở Tre Term;
- `--uninstall` (GNOME: lúc màn hình đăng nhập TRE đang bật): trả lại GDM, purge gói TRE và gói cài kèm;
  danh sách gói về y như trước khi cài, GDM / LightDM không còn phiên TRE, vào GNOME / Xfce bình thường.

Dựng bộ cài từ các gói mới nhất trong `~/inbox/tre-debian/` (dựng ba gói trước bằng `build-deb.sh` của
tre-de, tre-term, tre-filemanager):

```sh
packaging/debian/make-bundle.sh     # -> ~/inbox/tre-debian/tre-debian-<bản>/ và tre-debian-<bản>.tar.gz
```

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
  `tre-lock`, `tre-taskman` (như PKGBUILD).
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
  Gỡ greetd sau đó thì chạy thêm `dpkg-reconfigure` của màn hình đăng nhập đang dùng:
  `sudo apt purge greetd && sudo dpkg-reconfigure gdm3` (hay `lightdm`). Gói greetd của Debian 13 xoá
  `/etc/systemd/system/display-manager.service` khi purge, kể cả khi nó trỏ tới GDM (đã thử trên máy ảo,
  không cần bật greetd lần nào), và máy khởi động ra màn hình chữ.
- **ananicy-cpp:** Debian không có gói, nên `/etc/ananicy.d/tre.rules` nằm đó mà không ai đọc.
