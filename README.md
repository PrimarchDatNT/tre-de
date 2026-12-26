<img src="packaging/icons/tre.svg" alt="Biểu tượng TRE" width="96">

# TRE

Distro nhẹ dựa trên CachyOS, phần riêng là giao diện: một thanh bar và ba desktop. Tên đọc là "tre"
như cây tre; "tre" cũng là "ba" trong tiếng Ý, Thuỵ Điển (ba desktop), và chữ R là Rust, ngôn ngữ viết
toàn bộ desktop: compositor Wayland, thanh bar, màn khoá, màn hình đăng nhập và bộ render chữ.

![Desktop 2: ba cửa sổ tự chia ô](docs/images/desktop-2.png)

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

Giao diện dùng bảng màu "Materia Manjaro" (giống Ghostty). Chữ dùng font chung đã chọn trong KDE
(System Settings → Text & Fonts, ví dụ Noto Sans Medium), giống mọi app KDE; chưa chọn thì dùng Google
Sans (giấy phép OFL, gói của distro cài kèm). Biểu tượng lấy từ bộ [Lucide](https://lucide.dev)
(font `lucide.ttf`, giấy phép ISC, gói của distro cài kèm). Chữ trên giao diện bằng tiếng Anh (tài liệu
và chú thích trong code vẫn tiếng Việt).

## Cài

```sh
git clone https://github.com/PrimarchDatNT/tre-de.git
cd tre-de/packaging/arch
makepkg -si
```

Cài xong, màn hình đăng nhập có thêm phiên **TRE**; hệ thống đang có giữ nguyên. Thử trước mà không đăng
xuất: mở terminal và chạy `tre`, compositor chạy lồng trong một cửa sổ. Gói dựng sẵn, gói nên cài thêm,
NVIDIA: [Cài lên CachyOS / Arch](docs/install.md). Debian 13: [gói .deb](packaging/debian/README.md)
(`packaging/debian/build-deb.sh`).

## Kiến trúc

![Các tiến trình của một phiên TRE](docs/images/session.svg)

Mỗi chương trình là một crate; phần dùng chung nằm ở vài thư viện nhỏ:

![Các crate xếp chồng, ô trên dùng ô dưới](docs/images/crates.svg)

Từng crate, từng tầng, đường đi của một khung hình: [Kiến trúc](docs/architecture.md).

## Tài liệu

| Dùng | |
|---|---|
| [Cài lên CachyOS / Arch](docs/install.md) | hai cách cài, thử an toàn, ananicy, NVIDIA, giấy phép font |
| [Cài lên Debian 13](packaging/debian/README.md) | dựng gói .deb trong podman, khác gói Arch ở đâu, máy GNOME |
| [Phím tắt](docs/shortcuts.md) | mọi phím tắt trong phiên |
| [Ba desktop](docs/desktops.md) | luật chia ô, kéo thả, xếp nửa màn hình, cửa sổ nổi |
| [Thanh bar, menu, bảng gộp](docs/bar.md) | tab, menu ứng dụng, chế độ không thanh bar, khay |
| [Trung tâm điều khiển](docs/control-center.md) | Wi-Fi, Bluetooth, âm lượng, clipboard, Night Light, phím phát nhạc |
| [Màn hình](docs/display.md) | độ phân giải, tần số quét, HiDPI, TV cắt mép |
| [Cấu hình](docs/config.md) | file `~/.config/tre/config`, màu nhấn |
| [Phiên TRE và app](docs/session.md) | log, app tự khởi động, chữ và theme của app, hộp chọn tệp, gõ tiếng Việt, chụp màn hình |
| [Đăng nhập, khoá](docs/login-and-lock.md) | màn hình đăng nhập trên greetd, màn khoá, tắt màn hình |

| Hiểu và sửa | |
|---|---|
| [Kiến trúc](docs/architecture.md) | crate, tầng, sơ đồ |
| [Compositor](docs/compositor.md) | những gì compositor đã làm được, và vì sao làm vậy |
| [Hiệu năng](docs/performance.md) | nhịp vẽ, `tre --stats`, tre-perf, lúc máy bận hay hết RAM |
| [Đọc trước](docs/prefetch.md) | tre-prefetch cho máy có ổ cứng quay |
| [Bộ render chữ](docs/text-rendering.md) | chín kiểu render, hinting, chọn font |
| [Phát triển](docs/development.md) | dựng, test, chạy lồng, ảnh xem trước |
| [Hạn chế và việc tiếp theo](docs/roadmap.md) | |
| [Công cụ chạy thử](tools/README.md) | máy ảo, ép tải, đo khung hình |

## Giấy phép

GPL-3.0-or-later ([LICENSE](LICENSE)). Font Google Sans (OFL 1.1) và Lucide (ISC) cài kèm giữ giấy phép
riêng.
