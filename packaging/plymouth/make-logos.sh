#!/bin/sh
# Vẽ lại biểu tượng trắng của theme Plymouth từ packaging/icons/tre-symbolic.svg (cần rsvg-convert).
# Cạnh chia hết cho 8 thì mép rãnh ngang rơi đúng vào điểm ảnh.
set -eu
cd "$(dirname "$0")"
for size in 96 128 192 256 384; do
    sed 's/#bebebe/#ffffff/g' ../icons/tre-symbolic.svg | rsvg-convert -w "$size" -h "$size" -o "tre/logo-$size.png"
done
