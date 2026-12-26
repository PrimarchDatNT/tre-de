#!/bin/bash
# Gói bộ cài TRE cho Debian 13 thành một thư mục và một tệp nén: chép vào máy Debian, giải nén, chạy
# ./install-tre.sh.
#
#   packaging/debian/make-bundle.sh [--debs DIR] [--out DIR]
#
#   --debs DIR  nơi lấy các tệp .deb (mặc định ~/inbox/tre-debian, nơi build-deb.sh của tre-de, tre-term,
#               tre-filemanager ghi gói)
#   --out DIR   nơi ghi bộ cài (mặc định ~/inbox/tre-debian)
#
# Ra DIR/tre-debian-<bản tre-desktop>/ gồm install-tre.sh (của repo này), bản mới nhất của tre-desktop,
# tre-term, tre-filemanager, README.txt và SHA256SUMS; cùng DIR/tre-debian-<bản>.tar.gz của thư mục đó.
# Thiếu tre-term hay tre-filemanager thì bộ cài không có gói đó (install-tre.sh tự bỏ qua). Chạy được trên
# máy dựng không có dpkg (Arch): phiên bản đọc từ tên tệp, so bằng sort -V.

set -euo pipefail

here=$(cd "$(dirname "$0")" && pwd)
debs="$HOME/inbox/tre-debian"
out="$HOME/inbox/tre-debian"
while [ $# -gt 0 ]; do
    case "$1" in
        --debs) debs=$2; shift ;;
        --out) out=$2; shift ;;
        -h | --help) sed -n '2,15p' "$0" | sed 's/^# \{0,1\}//'; exit 0 ;;
        *) echo "make-bundle.sh: không hiểu tham số: $1" >&2; exit 2 ;;
    esac
    shift
done

# Tệp .deb mới nhất của gói $1 trong $debs (tên PKG_VERSION_amd64.deb), hay rỗng.
newest() {
    local pkg=$1 f v best="" best_v=""
    for f in "$debs/${pkg}"_*_amd64.deb; do
        [ -f "$f" ] || continue
        v=$(basename "$f" _amd64.deb)
        v=${v#"${pkg}"_}
        if [ -z "$best" ] || [ "$(printf '%s\n%s\n' "$best_v" "$v" | sort -V | tail -n 1)" = "$v" ]; then
            best=$f
            best_v=$v
        fi
    done
    printf '%s' "$best"
}

desktop=$(newest tre-desktop)
[ -n "$desktop" ] || { echo "make-bundle.sh: không có tre-desktop_*_amd64.deb trong $debs" >&2; exit 1; }
term=$(newest tre-term)
fm=$(newest tre-filemanager)
# Bản bộ cài: bản tre-desktop, không kèm số bản dựng Debian (0.71.1-1 → 0.71.1).
version=$(basename "$desktop" _amd64.deb)
version=${version#tre-desktop_}
version=${version%-*}
name="tre-debian-$version"

mkdir -p "$out"
out=$(cd "$out" && pwd)
bundle="$out/$name"
if [ -e "$bundle" ]; then
    rm -rf -- "${out:?}/${name:?}"
fi
mkdir "$bundle"

install -m755 "$here/install-tre.sh" "$bundle/install-tre.sh"
files=("$desktop")
[ -z "$term" ] || files+=("$term")
[ -z "$fm" ] || files+=("$fm")
for f in "${files[@]}"; do
    install -m644 "$f" "$bundle/"
done

{
    cat <<EOF
TRE cho Debian 13 (trixie) amd64, bản $version
==============================================

TRE là một phiên đăng nhập riêng, chạy cạnh GNOME hay XFCE đang có trên máy; không đổi gì của
desktop cũ. Cần một tài khoản dùng được sudo.

Cài
---
    tar xzf $name.tar.gz
    cd $name
    ./install-tre.sh

Script cài TRE, rồi hỏi có cài thêm Tre Term (terminal) và tre-filemanager (quản lý tệp, hộp chọn
tệp) không; Enter là có. Các cách chạy khác:

    ./install-tre.sh --yes              cài cả ba, không hỏi
    ./install-tre.sh --no-term          không cài Tre Term
    ./install-tre.sh --no-filemanager   không cài tre-filemanager
    ./install-tre.sh --uninstall        gỡ TRE (cả các gói apt cài kèm)
    ./install-tre.sh --help

Cài xong: đăng xuất, chọn phiên "TRE" ở màn hình đăng nhập. Gõ tiếng Việt trong TRE cần fcitx5:
    sudo apt install fcitx5 fcitx5-unikey

Trong thư mục
-------------
    install-tre.sh   script cài / gỡ
EOF
    for f in "${files[@]}"; do
        case "$(basename "$f")" in
            tre-desktop_*) d="phiên TRE (luôn cài)" ;;
            tre-term_*) d="Tre Term, terminal của TRE (tuỳ chọn)" ;;
            tre-filemanager_*) d="quản lý tệp, hộp mở / lưu tệp (tuỳ chọn)" ;;
        esac
        printf '    %s\n        %s\n' "$(basename "$f")" "$d"
    done
    cat <<'EOF'
    SHA256SUMS       mã kiểm tra các tệp; install-tre.sh tự kiểm trước khi cài
    README.txt       tệp này
EOF
} >"$bundle/README.txt"

(cd "$bundle" && sha256sum install-tre.sh README.txt ./*.deb | sed 's| \./| |') >"$bundle/SHA256SUMS"

tar -C "$out" --owner=0 --group=0 --numeric-owner --sort=name -czf "$out/$name.tar.gz" "$name"
echo "Bộ cài: $bundle"
ls -l "$bundle"
echo "Tệp nén: $out/$name.tar.gz ($(du -h "$out/$name.tar.gz" | cut -f1))"
