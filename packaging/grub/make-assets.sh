#!/bin/sh
# Vẽ lại ảnh và phông của theme GRUB (cần rsvg-convert, magick, grub-mkfont và file Google Sans).
#   packaging/grub/make-assets.sh [GoogleSans.ttf]
# GRUB chỉ đọc PNG 8 bit không interlaced, và phông đã đổi sang pf2 theo từng cỡ.
set -eu
# grub-mkfont không báo lỗi khi thiếu file phông (ra một file pf2 rỗng).
font=$(realpath -e "${1:-/usr/share/fonts/TTF/GoogleSans.ttf}")
cd "$(dirname "$0")"

sed 's/#bebebe/#ffffff/g' ../icons/tre-symbolic.svg | rsvg-convert -w 128 -h 128 -o tre/logo.png

# Nền mục đang chọn: ô #303030 bo góc 10 px như ô mật khẩu của màn đăng nhập, cao đúng item_height. Chỉ có mảnh
# trái, giữa, phải: thêm mảnh trên dưới thì GRUB vẽ chữ của mục đang chọn thấp hơn các mục khác.
box='<svg xmlns="http://www.w3.org/2000/svg" width="40" height="44"><rect width="40" height="44" rx="10" fill="#303030"/></svg>'
for part in w:16x44+0+0 c:8x44+16+0 e:16x44+24+0; do
    echo "$box" | rsvg-convert | magick png:- -crop "${part#*:}" +repage -strip -define png:color-type=6 "tre/select_${part%%:*}.png"
done

for size in 14 18; do
    grub-mkfont -s "$size" -r 0x20-0x17f,0x1a0-0x1b0,0x1ea0-0x1ef9,0x2010-0x2026 -o "tre/google-sans-$size.pf2" "$font"
done
