<img src="packaging/icons/tre.svg" alt="Biểu tượng TRE" width="96">

# TRE

Distro nhẹ dựa trên CachyOS, phần riêng là giao diện: một thanh bar và ba desktop. Tên đọc là "tre"
như cây tre; "tre" cũng là "ba" trong tiếng Ý, Thuỵ Điển (ba desktop), và chữ R là Rust, ngôn ngữ viết
toàn bộ desktop: compositor Wayland, thanh bar, màn khoá, màn hình đăng nhập và bộ render chữ.

![Desktop 2: ba cửa sổ tự chia ô](docs/images/desktop-2.png)

![tre-taskman lúc ổ đĩa nghẽn (dữ liệu mẫu)](docs/images/taskman.png)

`Ctrl+Shift+Esc` mở tre-taskman: nói thẳng máy đang chậm vì ổ đĩa, bộ nhớ, swap hay CPU
([Máy đang chậm vì đâu](#máy-đang-chậm-vì-đâu)).

## Ba desktop

- **Desktop 1**: mọi cửa sổ toàn màn hình, chuyển qua lại bằng tab trên thanh bar.
- **Desktop 2**: một vùng cố định tự chia ô cho cửa sổ mới, kéo khe giữa hai ô để chỉnh tỉ lệ.
- **Desktop 3**: cửa sổ tự do, kéo thả chồng lên nhau như KDE.

| Desktop 1 | Desktop 3 |
|---|---|
| ![Desktop 1](docs/images/desktop-1.png) | ![Desktop 3](docs/images/desktop-3.png) |

`Super+1` / `2` / `3` để chuyển, `Super+Shift+1` / `2` / `3` để mang cửa sổ theo. Chi tiết:
[Ba desktop và cách xếp cửa sổ](docs/desktops.md).

### Kiểu viên chọn desktop

Viên chọn ba desktop ở đầu thanh bar có bốn kiểu. Dưới đây là từng kiểu khi đang ở Desktop 1, 2, 3:

| Classic (mặc định) | Strip | Slices | Edge |
|---|---|---|---|
| <img src="docs/images/tabs-classic.png" alt="Classic" width="150"> | <img src="docs/images/tabs-strip.png" alt="Strip" width="150"> | <img src="docs/images/tabs-slices.png" alt="Slices" width="150"> | <img src="docs/images/tabs-edge.png" alt="Edge" width="150"> |
| Ba nút rời, biểu tượng nét viền. | Dính thành một dải, mép chéo. | Ba mảnh chéo rời nhau. | Cao hết thanh bar, sát góc màn hình. |

Với Edge, đẩy chuột vào góc màn hình là trúng Desktop 1. Đổi kiểu ở trang Accent của [trung tâm điều khiển](docs/control-center.md),
hoặc bằng dòng `desktop-tabs = edge` trong [file cấu hình](docs/config.md).

## Không cần thanh bar

`Super+Shift+F` ẩn thanh bar; phím `Super` lúc đó mở bảng gộp: cửa sổ đang mở, menu ứng dụng và trung tâm
điều khiển ở cùng một chỗ, đi được hết bằng bàn phím.

![Bảng gộp](docs/images/hub.png)

<table>
<tr>
<td width="34%"><img src="docs/images/control-center.png" alt="Trung tâm điều khiển"></td>
<td><img src="docs/images/greeter.png" alt="Màn hình đăng nhập"><br><img src="docs/images/perf.png" alt="tre-perf"></td>
</tr>
<tr>
<td><a href="docs/control-center.md">Trung tâm điều khiển</a></td>
<td><a href="docs/login-and-lock.md">Màn hình đăng nhập</a> và <a href="docs/performance.md">tre-perf</a> (dữ liệu mẫu)</td>
</tr>
</table>

Giao diện dùng bảng màu "Materia Manjaro" (giống Ghostty). Chữ luôn dùng font của gói: Google Sans
(giấy phép OFL), RobotoMono Nerd Font Propo và biểu tượng [Lucide](https://lucide.dev) (font `lucide.ttf`,
giấy phép ISC), render theo cách xếp điểm con mà màn hình báo. TRE không theo thiết lập chữ của KDE, GNOME,
XFCE hay mặc định của distro, nên cùng một màn hình thì chữ ra giống nhau từng điểm ảnh trên Arch và Debian.
App trong phiên TRE cũng nhận thiết lập chữ đó; ngoài Arch chỉ trong phiên (portal Settings và tệp fontconfig
riêng của phiên), phiên GNOME, XFCE của cùng tài khoản không bị đổi chữ: [Bộ render chữ](docs/text-rendering.md),
[Chữ của app](docs/session.md#chữ-của-app). Chữ trên giao diện bằng tiếng Anh (tài liệu và chú thích trong
code vẫn tiếng Việt).

## Máy đang chậm vì đâu

`Ctrl+Shift+Esc` mở tre-taskman, trình quản lý tiến trình chạy chờ sẵn trong RAM nên mở được cả lúc máy hết
RAM. Dòng trên cùng nói máy đang nghẽn ở đâu: ổ đĩa, bộ nhớ, swap hay CPU. Dưới đó là thẻ CPU, Memory, Swap,
Disk, GPU, mỗi thẻ một biểu đồ 60 giây, và ba ô áp lực (PSI) của CPU, bộ nhớ, ổ đĩa. Danh sách tiến trình có
thêm cột Swap, Read, Write, GPU, và ghi tiến trình nằm trong Waydroid, Flatpak, Docker, Podman, LXC hay chạy
bằng tài khoản khác. Chọn một tiến trình của Waydroid thì có nút Stop Waydroid (dừng cả Waydroid); tiến
trình của người khác thì có câu nói rõ vì sao không dừng được từ đây (chỉ quản trị viên, hay nằm trong
container nào). Cửa sổ đóng thì không tốn CPU. Ảnh ở đầu trang.

Chi tiết: [Hiệu năng](docs/performance.md#trình-quản-lý-tiến-trình-mở-được-cả-khi-hết-ram).

## Cài

```sh
git clone https://github.com/PrimarchDatNT/tre-de.git
cd tre-de/packaging/arch
makepkg -si
```

Cài xong, màn hình đăng nhập có thêm phiên **TRE**; hệ thống đang có giữ nguyên. Thử trước mà không đăng
xuất: mở terminal và chạy `tre`, compositor chạy lồng trong một cửa sổ. Gói dựng sẵn, gói nên cài thêm,
NVIDIA: [Cài lên CachyOS / Arch](docs/install.md).

### Debian 13

Gói `.deb` cho Debian 13 (trixie) amd64, dựng trong podman không cần root, từ thư mục `tre-de` đã clone:

```sh
packaging/debian/build-deb.sh                      # gói ra ở ~/inbox/tre-debian/
sudo apt install ./tre-desktop_0.71.1-1_amd64.deb
```

Cài cả TRE, Tre Term và tre-filemanager bằng một lệnh: `packaging/debian/make-bundle.sh` gói ba `.deb` cùng
script `install-tre.sh` thành `tre-debian-<bản>.tar.gz`; trên máy Debian giải nén rồi chạy `./install-tre.sh`
(hỏi có cài Tre Term, tre-filemanager không; `--yes` không hỏi, `--uninstall` gỡ).

GDM chỉ đọc danh sách phiên lúc nó mở: đăng xuất một lần (hay `sudo systemctl restart gdm`) là thấy phiên
**TRE**. LightDM (máy XFCE) cũng liệt kê nó. Màn hình đăng nhập của TRE là tuỳ chọn: `sudo apt install greetd`
rồi `sudo tre-greeter-setup`; `sudo tre-greeter-setup --undo` trả lại GDM hay LightDM. Cách gỡ, khác gói Arch
ở đâu: [Cài lên Debian 13](packaging/debian/README.md).

## Cạnh GNOME, XFCE, KDE

Máy đã cài desktop khác thì TRE dùng lại đồ của nó thay vì kéo thêm gói (`platform::host` xem desktop nào đã
cài), và không làm phiền phiên của desktop đó:

- terminal (ngoài Arch): tre-term, `x-terminal-emulator`, rồi terminal của desktop đã cài (konsole, GNOME
  Terminal, Console, xfce4-terminal);
- thông báo: `xfce4-notifyd` trên máy có XFCE, máy khác `mako`;
- hộp hỏi mật khẩu polkit có sẵn trên máy (bản KDE, GNOME, MATE, LXQt…; gói Debian gợi ý `mate-polkit`);
- portal của KDE, thiếu thì của GTK; kho khoá GNOME Keyring trên máy GNOME, XFCE;
- app mặc định theo kiểu file như GNOME (gói Debian) hay Plasma (gói Arch);
- âm lượng bằng `pactl` khi máy chỉ có PulseAudio (không có `wpctl`).

Vài mục tự khởi động chỉ tốn RAM hay mở Xwayland lúc vào phiên thì bị bỏ qua: lịch nhắc của Evolution,
`light-locker`, `xiccd`, `pulseaudio.desktop`; bật lại bằng `autostart-allow` trong [cấu hình](docs/config.md).
Chi tiết: [Phiên TRE và app](docs/session.md).

## Đăng xuất, khoá

- `loginctl lock-session` (cả công cụ khoá của GNOME, XFCE và hook trước khi ngủ máy) khoá phiên TRE như
  `Super+L`.
- Đăng xuất kết thúc hẳn phiên: mọi tiến trình TRE mở ra còn trong phiên, kể cả app mở từ thanh bar, `tmux`
  hay việc chạy bằng `nohup` từ terminal của TRE, nhận SIGTERM, 2 giây sau SIGKILL. Việc cần sống qua lần đăng
  xuất thì chạy bằng `systemd-run --user` (không còn phiên nào khác thì cần thêm `loginctl enable-linger`).
- Phiên TRE cuối cùng của người dùng kết thúc thì biến của TRE (`XDG_CURRENT_DESKTOP=TRE`, thiết lập chữ) được
  bỏ khỏi môi trường của systemd và D-Bus, nên phiên GNOME, XFCE mở ngay sau đó không thừa hưởng.

## Kiến trúc

![Các tiến trình của một phiên TRE](docs/images/session.svg)

Mỗi chương trình là một crate; phần dùng chung nằm ở vài thư viện nhỏ:

![Các crate xếp chồng, ô trên dùng ô dưới](docs/images/crates.svg)

Từng crate, từng tầng, đường đi của một khung hình: [Kiến trúc](docs/architecture.md).

## Tài liệu

| Dùng | |
|---|---|
| [Cài lên CachyOS / Arch](docs/install.md) | hai cách cài, thử an toàn, ananicy, NVIDIA, giấy phép font |
| [Cài lên Debian 13](packaging/debian/README.md) | dựng gói .deb trong podman, khác gói Arch ở đâu, máy GNOME, XFCE |
| [Phím tắt](docs/shortcuts.md) | mọi phím tắt trong phiên |
| [Ba desktop](docs/desktops.md) | luật chia ô, kéo thả, xếp nửa màn hình, cửa sổ nổi |
| [Thanh bar, menu, bảng gộp](docs/bar.md) | tab, menu ứng dụng, chế độ không thanh bar, khay |
| [Trung tâm điều khiển](docs/control-center.md) | Wi-Fi, Bluetooth, âm lượng, clipboard, Night Light, phím phát nhạc |
| [Màn hình](docs/display.md) | độ phân giải, tần số quét, HiDPI, TV cắt mép |
| [Cấu hình](docs/config.md) | file `~/.config/tre/config`, màu nhấn |
| [Phiên TRE và app](docs/session.md) | log, app tự khởi động, đăng xuất, chữ và theme của app, hộp chọn tệp, gõ tiếng Việt, chụp màn hình |
| [Đăng nhập, khoá](docs/login-and-lock.md) | màn hình đăng nhập trên greetd, màn khoá, tắt màn hình |

| Hiểu và sửa | |
|---|---|
| [Kiến trúc](docs/architecture.md) | crate, tầng, sơ đồ |
| [Compositor](docs/compositor.md) | những gì compositor đã làm được, và vì sao làm vậy |
| [Hiệu năng](docs/performance.md) | nhịp vẽ, `tre --stats`, tre-perf, tre-taskman, lúc máy bận hay hết RAM |
| [Đọc trước](docs/prefetch.md) | tre-prefetch cho máy có ổ cứng quay |
| [Bộ render chữ](docs/text-rendering.md) | chín kiểu render, hinting, chọn font |
| [Phát triển](docs/development.md) | dựng, test, chạy lồng, ảnh xem trước |
| [Hạn chế và việc tiếp theo](docs/roadmap.md) | |
| [Công cụ chạy thử](tools/README.md) | máy ảo, ép tải, đo khung hình |

## Giấy phép

GPL-3.0-or-later ([LICENSE](LICENSE)). Font cài kèm giữ giấy phép riêng: Google Sans (OFL 1.1), Lucide (ISC),
và RobotoMono Nerd Font Propo (Apache-2.0) trong gói Debian.
