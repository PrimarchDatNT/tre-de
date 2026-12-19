#!/usr/bin/env bash
# Dựng gói Arch trên một máy Arch/Manjaro trong mạng (nhanh hơn GitHub CI nhiều), lấy gói về dist/,
# và nếu có MÁY_CÀI thì cài luôn lên máy đó.
#
#   tools/remote-build.sh MÁY_DỰNG [MÁY_CÀI]      # tên máy theo ~/.ssh/config
#
# MÁY_DỰNG cần: rust (cargo), base-devel, và các thư viện dựng (libinput, mesa, seatd, libxkbcommon,
# wayland, pam). Không cần sudo. Mã nguồn được rsync vào ~/tre-de của máy đó; kết quả dịch giữ
# lại ở packaging/arch/src nên từ lần thứ hai chỉ dịch phần code đổi.
# MÁY_CÀI cần sudo không mật khẩu cho pacman.
#
# Lệnh trên hai máy kia chạy bằng bash (`remote`), không bằng shell đăng nhập của chúng: zsh báo lỗi
# khi glob không khớp file nào (lapHP: `rm -f ./*.pkg.tar.zst` lúc chưa có gói cũ), fish không hiểu
# `{ …; }` của bash.
set -euo pipefail

build=${1:?cần tên máy dựng (theo ~/.ssh/config)}
install=${2:-}
repo=$(cd "$(dirname "$0")/.." && pwd)
dir=tre-de
ssh_opts=(-o BatchMode=yes -o ConnectTimeout=10)

# remote MÁY [THAM_SỐ...] <<'EOF' … EOF: chạy đoạn lệnh đọc từ stdin bằng bash trên MÁY, tham số là
# $1, $2… Lệnh trong đoạn mà có thể đọc stdin phải có `< /dev/null`, không thì nó ăn mất phần sau.
remote() {
    local host=$1
    shift
    ssh "${ssh_opts[@]}" "$host" bash -s -- "$@"
}

rsync -az --delete \
    --exclude target/ --exclude dist/ --exclude .git/ \
    --exclude 'packaging/arch/src/' --exclude 'packaging/arch/pkg/' --exclude '*.pkg.tar.zst' --exclude .DS_Store \
    --exclude 'packaging/arch/GoogleSans*' --exclude 'packaging/arch/lucide-static*' \
    -e "ssh ${ssh_opts[*]}" "$repo/" "$build:$dir/"

start=$(date +%s)
remote "$build" "$dir" <<'EOF'
set -e
cd "$1/packaging/arch"
rm -f ./*.pkg.tar.zst
makepkg -f --nodeps --noconfirm < /dev/null > ~/tre-build.log 2>&1 || { tail -40 ~/tre-build.log; exit 1; }
EOF
echo "Dựng xong trên $build sau $(( $(date +%s) - start )) giây."

pkg=$(remote "$build" "$dir" <<'EOF'
ls "$1"/packaging/arch/tre-desktop-[0-9]*.pkg.tar.zst | head -1
EOF
)
mkdir -p "$repo/dist"
scp -q "${ssh_opts[@]}" "$build:$pkg" "$repo/dist/"
name=$(basename "$pkg")
echo "Gói: dist/$name"

if [ -n "$install" ]; then
    scp -q "${ssh_opts[@]}" "$repo/dist/$name" "$install:/tmp/"
    echo "Cài lên $install (hook checkrebuild của pacman có thể mất vài phút)…"
    remote "$install" "$name" <<'EOF'
set -e
sudo pacman -U --noconfirm "/tmp/$1" < /dev/null > /dev/null
rm -f "/tmp/$1"
pacman -Q tre-desktop
EOF
fi
