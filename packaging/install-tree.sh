#!/bin/sh
# Chép các file của TRE vào cây thư mục của gói (DESTDIR), chung cho gói Arch (PKGBUILD) và gói
# Debian (debian/build-deb.sh), để hai gói không lệch nhau. Không đặt capability (setcap): việc đó
# mỗi distro làm riêng (Arch lúc đóng gói, Debian trong postinst vì dpkg không giữ xattr).
#
#   SRCDIR=… packaging/install-tree.sh DESTDIR
#
# Chạy từ gốc repo. Biến môi trường:
#   SRCDIR      thư mục dựng (bắt buộc), như $srcdir của makepkg: target/release (binary của TRE),
#               target-satellite/release và xwayland-satellite/LICENSE, GoogleSans.ttf,
#               GoogleSans-OFL.txt, package/font/lucide.ttf và package/LICENSE (gói npm lucide-static)
#   FONTDIR     nơi đặt font, mặc định usr/share/fonts/TTF (Arch); Debian: usr/share/fonts/truetype/tre
#   LICENSEDIR  nơi đặt giấy phép, mặc định usr/share/licenses/tre-desktop (Arch); rỗng thì không chép
#               (Debian gom giấy phép vào usr/share/doc/tre-desktop/copyright)

set -eu

[ $# -eq 1 ] || { echo "dùng: SRCDIR=… $0 DESTDIR" >&2; exit 2; }
pkgdir=$1
srcdir=${SRCDIR:?đặt SRCDIR là thư mục dựng}
fontdir=${FONTDIR-usr/share/fonts/TTF}
licensedir=${LICENSEDIR-usr/share/licenses/tre-desktop}
[ -f packaging/install-tree.sh ] || { echo "$0: chạy từ gốc repo" >&2; exit 2; }

install -Dm755 "$srcdir/target/release/compositor" "$pkgdir/usr/bin/tre"
install -Dm755 "$srcdir/target/release/bar" "$pkgdir/usr/bin/tre-bar"
install -Dm755 "$srcdir/target/release/lock" "$pkgdir/usr/bin/tre-lock"
# Trình quản lý tiến trình (Ctrl+Shift+Esc), chạy chờ sẵn từ lúc vào phiên.
install -Dm755 "$srcdir/target/release/taskman" "$pkgdir/usr/bin/tre-taskman"
install -Dm644 packaging/tre-taskman.desktop "$pkgdir/usr/share/applications/tre-taskman.desktop"
install -Dm755 "$srcdir/target/release/perf" "$pkgdir/usr/bin/tre-perf"
install -Dm755 "$srcdir/target-satellite/release/xwayland-satellite" "$pkgdir/usr/lib/tre/xwayland-satellite"
install -Dm644 packaging/tre-perf.desktop "$pkgdir/usr/share/applications/tre-perf.desktop"
# Đọc trước file lúc vào phiên trên ổ cứng quay (docs/prefetch.md); bật sẵn.
install -Dm755 "$srcdir/target/release/prefetch" "$pkgdir/usr/bin/tre-prefetch"
install -Dm644 packaging/tre-prefetch.service "$pkgdir/usr/lib/systemd/system/tre-prefetch.service"
install -Dm644 packaging/tre-prefetch-apps.socket "$pkgdir/usr/lib/systemd/system/tre-prefetch-apps.socket"
install -Dm644 packaging/tre-prefetch-apps.service "$pkgdir/usr/lib/systemd/system/tre-prefetch-apps.service"
install -Dm644 packaging/80-tre.preset "$pkgdir/usr/lib/systemd/system-preset/80-tre.preset"
install -Dm644 packaging/tre-lock.pam "$pkgdir/etc/pam.d/tre-lock"
# Màn hình đăng nhập cho greetd (docs/login-and-lock.md): bật bằng tre-greeter-setup.
install -Dm755 "$srcdir/target/release/greeter" "$pkgdir/usr/bin/tre-greeter"
install -Dm755 packaging/tre-greeter-setup "$pkgdir/usr/bin/tre-greeter-setup"
install -Dm755 packaging/tre-greeter-session "$pkgdir/usr/lib/tre/greeter-session"
install -Dm755 packaging/tre-login-shell "$pkgdir/usr/lib/tre/login-shell"
install -Dm755 packaging/tre-session "$pkgdir/usr/bin/tre-session"
# App của CachyOS mở terminal bằng tre-term, chỉ trong phiên TRE (docs/session.md, mục Terminal).
install -Dm755 packaging/xdg-terminal-exec "$pkgdir/usr/lib/tre/bin/xdg-terminal-exec"
install -d "$pkgdir/usr/lib/tre/cachyos"
ln -s /usr/bin/tre-term "$pkgdir/usr/lib/tre/cachyos/alacritty"
install -Dm644 packaging/tre.desktop "$pkgdir/usr/share/wayland-sessions/tre.desktop"
# Biểu tượng TRE (Icon=tre): bản màu và bản một màu để theme tự tô.
install -Dm644 packaging/icons/tre.svg "$pkgdir/usr/share/icons/hicolor/scalable/apps/tre.svg"
install -Dm644 packaging/icons/tre-symbolic.svg "$pkgdir/usr/share/icons/hicolor/symbolic/apps/tre-symbolic.svg"
# Biểu tượng tre-taskman (Icon=tre-taskman): biểu đồ vùng xếp lớp, riêng với tre-perf (utilities-system-monitor).
install -Dm644 packaging/icons/tre-taskman.svg "$pkgdir/usr/share/icons/hicolor/scalable/apps/tre-taskman.svg"
install -Dm644 packaging/tre-session.target "$pkgdir/usr/lib/systemd/user/tre-session.target"
install -Dm644 packaging/mako.conf "$pkgdir/usr/share/tre/mako.conf"
# "Mở bằng…", in… của KDE; hộp chọn tệp của tre-portal (xdg-desktop-portal chọn cổng theo tên phiên).
install -Dm644 packaging/tre-portals.conf "$pkgdir/usr/share/xdg-desktop-portal/tre-portals.conf"
install -Dm755 "$srcdir/target/release/portal" "$pkgdir/usr/lib/tre/tre-portal"
install -Dm644 packaging/tre.portal "$pkgdir/usr/share/xdg-desktop-portal/portals/tre.portal"
install -Dm644 packaging/org.freedesktop.impl.portal.desktop.tre.service \
  "$pkgdir/usr/share/dbus-1/services/org.freedesktop.impl.portal.desktop.tre.service"
# App mặc định theo kiểu file như KDE (ảnh: Gwenview, thư mục: Dolphin…): danh sách của Plasma
# chỉ được đọc trong phiên tên KDE, nên trỏ tên phiên này tới cùng danh sách đó.
install -d "$pkgdir/usr/share/applications"
ln -s kde-mimeapps.list "$pkgdir/usr/share/applications/tre-mimeapps.list"
# Ưu tiên CPU cho compositor khi máy có ananicy-cpp (CachyOS). Máy không có ananicy-cpp (Debian)
# thì không ai đọc file này.
install -Dm644 packaging/ananicy-tre.rules "$pkgdir/etc/ananicy.d/tre.rules"
install -Dm644 README.md "$pkgdir/usr/share/doc/tre/README.md"
install -Dm644 -t "$pkgdir/usr/share/doc/tre/docs" docs/*.md
# Font giao diện (Google Sans) và biểu tượng (Lucide); textrender tìm chúng theo tên file trong các
# thư mục font thường gặp (`textrender::Font::find`), gồm cả hai chỗ FONTDIR ở trên.
install -Dm644 "$srcdir/GoogleSans.ttf" "$pkgdir/$fontdir/GoogleSans[GRAD,opsz,wght].ttf"
install -Dm644 "$srcdir/package/font/lucide.ttf" "$pkgdir/$fontdir/lucide.ttf"
if [ -n "$licensedir" ]; then
  install -Dm644 "$srcdir/xwayland-satellite/LICENSE" "$pkgdir/$licensedir/xwayland-satellite-LICENSE"
  install -Dm644 LICENSE "$pkgdir/$licensedir/LICENSE"
  install -Dm644 "$srcdir/GoogleSans-OFL.txt" "$pkgdir/$licensedir/GoogleSans-OFL.txt"
  install -Dm644 "$srcdir/package/LICENSE" "$pkgdir/$licensedir/Lucide-LICENSE"
fi
