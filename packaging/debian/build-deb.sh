#!/bin/bash
# Dựng gói .deb của TRE cho Debian 13 (trixie) amd64, trong container podman (không cần root, không cài
# gì lên máy dựng).
#
#   packaging/debian/build-deb.sh [--check] [--out DIR] [--jobs N]
#
#   --check    chạy test như check() của PKGBUILD (test của workspace và của xwayland-satellite)
#   --out DIR  nơi ghi gói (mặc định ~/inbox/tre-debian)
#   --jobs N   số job của cargo (mặc định: số CPU)
#
# Cách làm, giống PKGBUILD để hai gói không lệch nhau:
# - image: Containerfile cạnh script này (Debian trixie, thư viện -dev, Rust ghim bản bằng rustup);
# - phiên bản, font Google Sans, Lucide, commit xwayland-satellite và sha256 đọc từ
#   packaging/arch/PKGBUILD; xwayland-satellite áp các bản vá trong packaging/xwayland-satellite/;
# - chép file bằng packaging/install-tree.sh (font vào /usr/share/fonts/truetype/tre, giấy phép gom vào
#   /usr/share/doc/tre-desktop/copyright), thêm font RobotoMono Nerd Font Propo (Debian không có gói);
# - Depends tính bằng dpkg-shlibdeps, thêm vài gói không phải thư viện; postinst đặt capability (dpkg
#   không giữ xattr) và bật tre-prefetch; prerm trả lại màn hình đăng nhập cũ;
# - đóng gói bằng dpkg-deb --root-owner-group, rồi chạy lintian.
#
# Bộ đệm (registry của cargo, thư mục target, mã nguồn tải về) ở ~/.cache/tre-debian/: dựng lại nhanh.

set -euo pipefail

# Font RobotoMono Nerd Font (Debian không có gói): bản phát hành chính thức của nerd-fonts, cùng bản với
# gói ttf-roboto-mono-nerd của Arch. Giấy phép Apache-2.0 (Roboto Mono), biểu tượng ghép vào theo giấy
# phép của từng bộ (README.md trong tệp nén). Chỉ cài ba kiểu giao diện TRE nạp (ui_kit::fonts).
NERD_VERSION=3.5.1
NERD_URL="https://github.com/ryanoasis/nerd-fonts/releases/download/v$NERD_VERSION/RobotoMono.tar.xz"
NERD_SHA256=61f53438b240a00c87c92dc2c372db0bbb264473b36a8144ea62babf787f8383
NERD_FILES=(RobotoMonoNerdFontPropo-Regular.ttf RobotoMonoNerdFontPropo-Bold.ttf RobotoMonoNerdFontPropo-Light.ttf)

IMAGE=localhost/tre-debian-build:trixie
FONTDIR=usr/share/fonts/truetype/tre
DOCDIR=usr/share/doc/tre-desktop

host() {
    local here repo cache out check="" jobs
    here=$(cd "$(dirname "$0")" && pwd)
    repo=$(cd "$here/../.." && pwd)
    cache="${XDG_CACHE_HOME:-$HOME/.cache}/tre-debian"
    out="$HOME/inbox/tre-debian"
    jobs=$(nproc)
    while [ $# -gt 0 ]; do
        case "$1" in
            --check) check=--check ;;
            --out) out=$2; shift ;;
            --jobs) jobs=$2; shift ;;
            -h | --help) sed -n '2,23p' "$0" | sed 's/^# \{0,1\}//'; return 0 ;;
            *) echo "build-deb.sh: không hiểu tham số: $1" >&2; return 2 ;;
        esac
        shift
    done
    mkdir -p "$cache/build" "$cache/cargo-registry" "$cache/cargo-git" "$out"
    out=$(cd "$out" && pwd)
    # Dựng image (podman nhớ từng lớp: Containerfile không đổi thì xong ngay).
    podman build -q -t "$IMAGE" -f "$here/Containerfile" "$here" >/dev/null
    # Trong container không có .git của worktree: tên người đóng gói, commit lấy ở đây.
    local maintainer commit
    maintainer="$(git -C "$repo" config user.name) <$(git -C "$repo" config user.email)>"
    commit=$(git -C "$repo" rev-parse --short HEAD)
    if [ -n "$(git -C "$repo" status --porcelain --untracked-files=no)" ]; then
        commit="$commit (có thay đổi chưa commit)"
    fi
    exec podman run --rm --init \
        -v "$repo:/src:ro" \
        -v "$cache/build:/build" \
        -v "$cache/cargo-registry:/usr/local/cargo/registry" \
        -v "$cache/cargo-git:/usr/local/cargo/git" \
        -v "$out:/out" \
        -e CARGO_BUILD_JOBS="$jobs" \
        -e TRE_MAINTAINER="$maintainer" \
        -e TRE_COMMIT="$commit" \
        "$IMAGE" /src/packaging/debian/build-deb.sh --in-container $check
}

# Tải $1 về $2, kiểm sha256 $3; đã có đúng tệp thì thôi.
fetch() {
    local url=$1 file=$2 sum=$3
    if [ -f "$file" ] && echo "$sum  $file" | sha256sum -c --status -; then
        return 0
    fi
    curl -fsSL --retry 3 -o "$file.part" "$url"
    echo "$sum  $file.part" | sha256sum -c --quiet - || { echo "sai sha256: $url" >&2; return 1; }
    mv "$file.part" "$file"
}

# Viết một đoạn văn bản thành phần thân của trường control / copyright (mỗi dòng thụt một dấu cách,
# dòng trống thành " .").
indent() {
    sed -e 's/[[:space:]]*$//' -e 's/^$/./' -e 's/^/ /'
}

container() {
    local check=${1:-}
    local src=/build/src pkg=/build/pkgroot
    cd /src
    # Phiên bản, nguồn ghim: đọc từ PKGBUILD (bash thuần, chỉ có gán biến và hàm).
    local pkgver pkgrel _gfonts _lucide _satellite
    local -a sha256sums
    eval "$(bash -c '. packaging/arch/PKGBUILD; declare -p pkgver pkgrel _gfonts _lucide _satellite sha256sums')"
    local cargo_version
    cargo_version=$(sed -n '/^\[workspace.package\]/,/^\[/s/^version = "\(.*\)"/\1/p' Cargo.toml)
    [ "$cargo_version" = "$pkgver" ] || { echo "PKGBUILD $pkgver khác Cargo.toml $cargo_version" >&2; return 1; }
    local version="$pkgver-$pkgrel" arch
    arch=$(dpkg --print-architecture)
    echo "== tre-desktop $version ($arch), rustc $(rustc --version | cut -d' ' -f2), commit ${TRE_COMMIT:-?}"

    # Nguồn tải về, cùng chỗ như $srcdir của makepkg (install-tree.sh đọc theo cách đó).
    mkdir -p "$src"
    fetch "$_gfonts/GoogleSans%5BGRAD%2Copsz%2Cwght%5D.ttf" "$src/GoogleSans.ttf" "${sha256sums[0]}"
    fetch "$_gfonts/OFL.txt" "$src/GoogleSans-OFL.txt" "${sha256sums[1]}"
    fetch "https://registry.npmjs.org/lucide-static/-/lucide-static-$_lucide.tgz" "$src/lucide-static-$_lucide.tgz" "${sha256sums[2]}"
    rm -rf "$src/package"
    tar -xzf "$src/lucide-static-$_lucide.tgz" -C "$src" package/font/lucide.ttf package/LICENSE
    fetch "$NERD_URL" "$src/RobotoMono-$NERD_VERSION.tar.xz" "$NERD_SHA256"
    rm -rf "$src/nerd"
    mkdir -p "$src/nerd"
    tar -xJf "$src/RobotoMono-$NERD_VERSION.tar.xz" -C "$src/nerd" LICENSE.txt README.md "${NERD_FILES[@]}"

    # xwayland-satellite ở commit ghim, áp lại các bản vá từ đầu mỗi lần (như prepare() của PKGBUILD).
    local sat="$src/xwayland-satellite"
    if [ ! -d "$sat/.git" ]; then
        git clone -q https://github.com/Supreeeme/xwayland-satellite.git "$sat"
    fi
    git -C "$sat" cat-file -e "$_satellite^{commit}" 2>/dev/null || git -C "$sat" fetch -q origin
    git -C "$sat" checkout -q --force --detach "$_satellite"
    git -C "$sat" clean -q -fdx
    local p
    for p in /src/packaging/xwayland-satellite/*.patch; do
        patch -s -Np1 -d "$sat" -i "$p"
    done

    echo "== cargo build (TRE)"
    export CARGO_TARGET_DIR="$src/target"
    cargo build --release --locked -p compositor -p bar -p lock -p taskman -p greeter -p perf -p prefetch -p portal
    echo "== cargo build (xwayland-satellite)"
    (cd "$sat" && CARGO_TARGET_DIR="$src/target-satellite" cargo build --release --locked)

    if [ "$check" = --check ]; then
        echo "== cargo test (workspace)"
        # Như check() của PKGBUILD: test kiểm font Lucide có đủ biểu tượng giao diện dùng (font chưa cài
        # lúc dựng gói). Container không có font chữ nào, nên test vẽ chữ tự bỏ qua như trên CI.
        TRE_FONT_DIR="$src/package/font" cargo test --release --locked --workspace
        echo "== cargo test (xwayland-satellite, chạy Xwayland thật)"
        (cd "$sat" && XDG_RUNTIME_DIR="$(mktemp -d)" CARGO_TARGET_DIR="$src/target-satellite" cargo test --locked)
    fi

    echo "== cây thư mục của gói"
    rm -rf "$pkg"
    mkdir -p "$pkg"
    SRCDIR="$src" FONTDIR="$FONTDIR" LICENSEDIR="" packaging/install-tree.sh "$pkg"
    local f
    for f in "${NERD_FILES[@]}"; do
        install -Dm644 "$src/nerd/$f" "$pkg/$FONTDIR/$f"
    done
    # App mặc định theo kiểu file: install-tree.sh trỏ tre-mimeapps.list tới danh sách của Plasma
    # (Arch); máy Debian thường cài GNOME, nên trỏ tới danh sách của GNOME (gói gnome-session-common:
    # ảnh mở bằng Loupe, thư mục bằng Nautilus… như trong phiên GNOME).
    ln -sfn gnome-mimeapps.list "$pkg/usr/share/applications/tre-mimeapps.list"
    # mako.service của mako-notifier (Recommends) không chạy trong phiên GNOME, Plasma (xem tệp này).
    install -Dm644 packaging/debian/mako.service.conf "$pkg/usr/lib/systemd/user/mako.service.d/tre-desktop.conf"
    # hyprpolkitagent.service (bật sẵn cho mọi phiên Wayland) không chạy trong phiên TRE (xem tệp này).
    install -Dm644 packaging/debian/hyprpolkitagent.service.conf \
        "$pkg/usr/lib/systemd/user/hyprpolkitagent.service.d/tre-desktop.conf"
    # Bỏ ký hiệu gỡ lỗi như dh_strip (Arch: options=(strip) của makepkg).
    local elfs=(usr/bin/tre usr/bin/tre-bar usr/bin/tre-lock usr/bin/tre-taskman usr/bin/tre-perf usr/bin/tre-prefetch
        usr/bin/tre-greeter usr/lib/tre/tre-portal usr/lib/tre/xwayland-satellite)
    for f in "${elfs[@]}"; do
        strip --remove-section=.comment --remove-section=.note --strip-unneeded "$pkg/$f"
    done
    write_doc "$pkg" "$version" "$src"

    # Depends: thư viện chung (dpkg-shlibdeps cần một debian/control giả để chạy ngoài gói nguồn).
    local shl=/build/shlibdeps shlibs
    rm -rf "$shl"
    mkdir -p "$shl/debian"
    printf 'Source: tre-desktop\n\nPackage: tre-desktop\nArchitecture: any\n' >"$shl/debian/control"
    shlibs=$(cd "$shl" && dpkg-shlibdeps -O "${elfs[@]/#/-e$pkg/}" | sed -n 's/^shlibs:Depends=//p')
    [ -n "$shlibs" ] || { echo "dpkg-shlibdeps không ra gì" >&2; return 1; }

    write_control "$pkg" "$version" "$arch" "$shlibs"

    echo "== dpkg-deb"
    local deb="/out/tre-desktop_${version}_$arch.deb"
    dpkg-deb --root-owner-group -Zxz --build "$pkg" "$deb" >/dev/null
    ls -l "$deb"
    dpkg-deb --field "$deb" Depends Recommends Suggests Installed-Size

    echo "== lintian"
    # lintian không chạy bằng root: dùng tài khoản nobody, đọc bản chép ra /tmp.
    cp "$deb" /tmp/
    local tags="/out/tre-desktop_${version}_$arch.lintian.txt"
    HOME=/tmp su nobody -s /bin/sh -c "lintian --info --display-info --tag-display-limit 0 /tmp/$(basename "$deb")" >"$tags" 2>&1 || true
    cat "$tags"
}

# /usr/share/doc/tre-desktop: copyright (mọi giấy phép, dạng máy đọc được), changelog.Debian.gz.
write_doc() {
    local pkg=$1 version=$2 src=$3
    local doc="$pkg/$DOCDIR"
    install -d "$doc"
    {
        cat <<EOF
Format: https://www.debian.org/doc/packaging-manuals/copyright-format/1.0/
Upstream-Name: tre-de
Source: https://github.com/PrimarchDatNT/tre-de

Files: *
Copyright: PrimarchDatNT
License: GPL-3+

Files: usr/lib/tre/xwayland-satellite
Copyright: xwayland-satellite contributors (https://github.com/Supreeeme/xwayland-satellite)
License: MPL-2.0
Comment: Built from a pinned commit with TRE's patches (packaging/xwayland-satellite/).

Files: $FONTDIR/GoogleSans*
Copyright: $(head -n 1 "$src/GoogleSans-OFL.txt" | sed 's/^Copyright //')
License: OFL-1.1

Files: $FONTDIR/lucide.ttf
Copyright: 2026 Lucide Icons and Contributors
           2013-present Cole Bemis (icons derived from Feather)
License: ISC and Expat
Comment: From the lucide-static npm package. The following icons are derived from the
 Feather project and are under the Expat (MIT) license:
EOF
        sed -n '/derived from the Feather project/,/^The MIT License/p' "$src/package/LICENSE" | sed '1d;$d' | fold -s -w 90 | indent
        cat <<EOF

Files: $FONTDIR/RobotoMonoNerdFont*
Copyright: Google LLC (Roboto Mono)
           Ryan L McIntyre and Nerd Fonts contributors (patched glyphs)
License: Apache-2.0
Comment: Nerd Fonts release v$NERD_VERSION ($NERD_URL).
 The added icon glyphs keep the licenses of their icon sets, as listed in the README of the
 release, reproduced here:
 .
EOF
        indent <"$src/nerd/README.md"
        cat <<EOF

License: GPL-3+
 This program is free software: you can redistribute it and/or modify it under the terms of
 the GNU General Public License as published by the Free Software Foundation, either
 version 3 of the License, or (at your option) any later version.
 .
 On Debian systems, the complete text of the GNU General Public License version 3 can be
 found in "/usr/share/common-licenses/GPL-3".

License: MPL-2.0
 On Debian systems, the complete text of the Mozilla Public License version 2.0 can be
 found in "/usr/share/common-licenses/MPL-2.0".

License: Apache-2.0
 On Debian systems, the complete text of the Apache License version 2.0 can be found in
 "/usr/share/common-licenses/Apache-2.0".

License: OFL-1.1
EOF
        tail -n +3 "$src/GoogleSans-OFL.txt" | indent
        echo
        echo "License: ISC"
        sed -n '3,/^---/p' "$src/package/LICENSE" | sed '$d' | indent
        echo
        echo "License: Expat"
        sed -n '/^The MIT License/,$p' "$src/package/LICENSE" | tail -n +3 | indent
    } >"$doc/copyright"
    chmod 644 "$doc/copyright"
    {
        echo "tre-desktop ($version) unstable; urgency=medium"
        echo
        echo "  * Dựng từ tre-de, commit ${TRE_COMMIT:-?}."
        echo
        echo " -- ${TRE_MAINTAINER:-TRE}  $(date -R)"
    } | gzip -9n >"$doc/changelog.Debian.gz"
    chmod 644 "$doc/changelog.Debian.gz"
}

write_control() {
    local pkg=$1 version=$2 arch=$3 shlibs=$4
    local dir="$pkg/DEBIAN"
    install -d "$dir"
    # Không phải thư viện liên kết nên dpkg-shlibdeps không thấy: libegl1 (Smithay nạp libEGL lúc chạy),
    # libcap2-bin (setcap trong postinst), init-system-helpers (deb-systemd-helper trong postinst).
    local depends="$shlibs, libegl1, libcap2-bin, init-system-helpers (>= 1.52)"
    # Gói nhỏ cho phần TRE không tự làm, dùng cái máy đã có trước: thông báo (máy XFCE đã có
    # xfce4-notifyd, phiên TRE dùng nó; máy GNOME thêm mako), hộp hỏi mật khẩu polkit chạy ngoài GNOME
    # Shell (máy XFCE đã có mate-polkit), portal GTK, app X11, terminal (máy đã có thì thôi), mở tệp / thư
    # mục, con trỏ chuột. Không kéo theo Qt / KDE.
    local recommends="mako-notifier | xfce4-notifyd, mate-polkit | lxpolkit, xdg-desktop-portal-gtk, xwayland, foot | x-terminal-emulator, xdg-utils, adwaita-icon-theme"
    # Như optdepends của PKGBUILD (tên gói Debian), cộng các gói KDE mà gói Arch kéo theo sẵn; curl (ảnh
    # bìa nhạc từ web; kéo theo bash-completion), slurp (Super+Shift+S chọn vùng khi không có Spectacle).
    local suggests="fcitx5, fcitx5-unikey | fcitx5-bamboo, greetd, curl, slurp, network-manager, bluez, wireplumber, brightnessctl, udisks2, x11-xserver-utils, konsole, kde-spectacle, polkit-kde-agent-1, xdg-desktop-portal-kde, breeze-icon-theme | papirus-icon-theme, breeze-cursor-theme"
    local size
    size=$(du -sk --apparent-size --exclude=DEBIAN "$pkg" | cut -f1)
    cat >"$dir/control" <<EOF
Package: tre-desktop
Version: $version
Architecture: $arch
Maintainer: ${TRE_MAINTAINER:-TRE}
Installed-Size: $size
Depends: $depends
Recommends: $recommends
Suggests: $suggests
Section: x11
Priority: optional
Homepage: https://github.com/PrimarchDatNT/tre-de
Description: TRE desktop: Rust Wayland compositor with bar, lock screen and greeter
 TRE is a desktop written in Rust: its own Wayland compositor with three
 desktops, a bar with control center and app menu, a lock screen, a task
 manager that keeps working on an overloaded machine, a greetd login screen,
 file prefetching for spinning disks, a file chooser portal and a patched
 xwayland-satellite for X11 apps.
 .
 After installing, log out and choose the "TRE" session on the login screen.
EOF
    install -m755 packaging/debian/postinst packaging/debian/prerm packaging/debian/postrm "$dir/"
    printf '/etc/pam.d/tre-lock\n/etc/ananicy.d/tre.rules\n' >"$dir/conffiles"
    (cd "$pkg" && find . -path ./DEBIAN -prune -o -type f -printf '%P\0' | LC_ALL=C sort -z | xargs -0 md5sum) >"$dir/md5sums"
    chmod 644 "$dir/control" "$dir/conffiles" "$dir/md5sums"
}

if [ "${1:-}" = --in-container ]; then
    shift
    container "$@"
else
    host "$@"
fi
