# Cài lên CachyOS / Arch

[← README](../README.md)

Cài xong, màn hình đăng nhập có thêm phiên **TRE**. Hệ thống đang có giữ nguyên, muốn quay lại thì đăng xuất
và chọn phiên cũ.

## Cách 1: gói dựng sẵn

Mỗi lần đẩy lên `main`, GitHub Actions dựng gói x86_64 trên một máy Arch sạch. Vào tab Actions của repo, mở
lần chạy mới nhất, tải `tre-desktop-x86_64` ở mục Artifacts (hoặc `gh run download -n tre-desktop-x86_64`),
giải nén rồi:

```sh
sudo pacman -U tre-desktop-*.pkg.tar.zst
```

## Cách 2: tự dựng trên máy

```sh
git clone https://github.com/PrimarchDatNT/tre-de.git
cd tre-de/packaging/arch
makepkg -si
```

## Chữ ký của gói

Gói do tác giả dựng có kèm tệp `.sig`, ký bằng khoá GPG `datnt-tre-de`
(`4379A26D17BAB029FF4E9B2F73E7643CA4A742E1`, khoá công khai:
[`packaging/arch/datnt-tre-de.asc`](../packaging/arch/datnt-tre-de.asc)). Để tệp `.sig` cạnh gói thì pacman
kiểm chữ ký lúc cài, và báo lỗi nếu chưa tin khoá này. Thêm khoá một lần, chạy ở thư mục repo:

```sh
sudo pacman-key --add packaging/arch/datnt-tre-de.asc
sudo pacman-key --lsign-key 4379A26D17BAB029FF4E9B2F73E7643CA4A742E1
```

Gói tải từ GitHub Actions và gói tự dựng bằng `makepkg` không có chữ ký, cài như thường.

## Từ bản cũ tên linux-distro-desktop (trước 0.21.0)

Gói mới thay gói cũ (pacman hỏi gỡ gói cũ, chọn `y`). Lần đầu vào phiên TRE, `~/.config/linux-distro` và
`~/.local/state/linux-distro` (autostart, cấu hình, lịch sử clipboard, Night Light) tự chuyển sang
`~/.config/tre`, `~/.local/state/tre`. Biến môi trường `LINUX_DISTRO_*` đổi thành `TRE_*`.

## Nên cài thêm

`mako` (hiện thông báo; thiếu nó app như Slack treo 25 giây mỗi lần thông báo), `foot` (terminal),
`xorg-xwayland` (app X11; gói kèm sẵn xwayland-satellite có vá), `fcitx5 fcitx5-unikey` hoặc `fcitx5-bamboo`
(gõ tiếng Việt), `adwaita-cursors` (con trỏ).

## Thử an toàn trước

Đang ở desktop hiện tại (KDE…), mở terminal và chạy `tre`. Compositor chạy lồng trong một cửa sổ (phím chính
là Alt), không đụng gì tới hệ thống. Ổn rồi mới đăng xuất và chọn phiên TRE. Cũng có thể thử phiên thật từ
TTY: `Ctrl+Alt+F3`, đăng nhập, gõ `tre-session`.

## Thử khoá màn hình

Chạy `tre-lock --check` trong terminal, gõ mật khẩu. Ra "Correct password" thì màn khoá chắc chắn mở được. Sau
đó thử khoá trong bản chạy lồng (`Alt+L`): có kẹt thì chỉ cần đóng cửa sổ đó.

Muốn thay cả màn hình đăng nhập (Plasma Login, SDDM…) bằng của TRE: xem [Đăng nhập và
khoá](login-and-lock.md).

## Máy có ananicy-cpp (CachyOS)

Gói cài thêm `/etc/ananicy.d/tre.rules`. Màn hình đăng nhập bị ananicy xếp loại "Launcher" (nice 16) và
compositor do nó mở thừa kế nice 16: máy hơi bận là compositor lỡ nhịp vẽ. Luật đưa compositor,
xwayland-satellite, màn khoá, fcitx5 về loại LowLatency_RT (nice -12, như kwin_wayland, sway, niri);
compositor tự đặt nice 0 cho app nó mở. Cài xong chạy `sudo systemctl restart ananicy-cpp` để nạp luật.

## Card NVIDIA (driver độc quyền)

Cần bật kernel mode setting, `nvidia-drm.modeset=1` (CachyOS thường bật sẵn; kiểm tra bằng `cat
/sys/module/nvidia_drm/parameters/modeset`, phải ra `Y`).

## Font và giấy phép

- Font: giao diện dùng Google Sans, `lucide.ttf` và "RobotoMono Nerd Font Propo" của gói (tìm trong
  thư mục font của gói trước thư mục nhà). Máy chưa có `lucide.ttf` thì chữ vẫn hiện, nhưng biểu tượng sẽ không hiện.
  Thử font chưa cài: đặt `TRE_FONT_DIR` tới thư mục chứa font.
- Giấy phép: GPL-3.0-or-later (`LICENSE`). Font Google Sans (OFL 1.1) và Lucide (ISC) cài kèm giữ giấy phép
  riêng, chép vào /usr/share/licenses/tre-desktop/.
