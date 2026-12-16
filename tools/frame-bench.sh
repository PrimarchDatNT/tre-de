#!/bin/bash
# frame-bench.sh THƯ_MỤC [KỊCH_BẢN...]: đo nhịp khung của phiên TRE đang chạy khi máy bận. Mỗi kịch bản (~35 s):
# vkcube trong một cửa sổ làm app vẽ liên tục (CPUWeight cao để nó không đói CPU, không thì số khung giảm vì vkcube
# chứ không vì TRE); tải ép ở cgroup riêng của systemd --user, như một dịch vụ nặng chạy nền; `tre --stats` ghi ba
# lần cách nhau 10 s, cùng áp lực CPU/RAM và tiến trình nặng nhất.
# Kịch bản: idle (không ép), cpu (12 vòng lặp bận), gpu (gpuhog: mỗi lệnh vẽ ~21 ms trên UHD 730), both. Mặc định
# cả bốn. ITERS=N đổi độ nặng của gpuhog. Tóm tắt: tools/frame-bench-summary.py THƯ_MỤC...
set -u
H=$(cd "$(dirname "$0")" && pwd)
D=${1:?THƯ_MỤC}; shift
# tre --stats hỏi $TRE_SOCKET, không có thì socket mới nhất: có thể là một compositor lồng chạy thử còn sót
[ -S "${TRE_SOCKET:-}" ] || { echo "TRE_SOCKET chưa đặt hay không phải socket: chạy trong terminal của phiên TRE thật" >&2; exit 2; }
mkdir -p "$D" || exit 1
SC=("$@"); [ ${#SC[@]} -eq 0 ] && SC=(idle cpu gpu both)
ITERS=${ITERS:-150}
B=${XDG_CACHE_HOME:-$HOME/.cache}/tre-bench; mkdir -p "$B"
if [ ! -x "$B/gpuhog" ] || [ "$H/gpuhog.c" -nt "$B/gpuhog" ]; then
  cc -O2 -o "$B/gpuhog" "$H/gpuhog.c" -lEGL -lGLESv2 || exit 1
fi
cpu_on() { systemd-run --user --quiet --unit=tre-bench-cpu sh -c 'for i in $(seq 12); do (while :; do :; done) & done; wait'; }
gpu_on() { systemd-run --user --quiet --unit=tre-bench-gpu "$B/gpuhog" "$ITERS" 40 2048; }
off() { systemctl --user stop tre-bench-cpu tre-bench-gpu 2>/dev/null; systemctl --user reset-failed tre-bench-cpu tre-bench-gpu 2>/dev/null; }
V=
trap 'off; [ -n "$V" ] && kill "$V" 2>/dev/null' EXIT
for s in "${SC[@]}"; do
  off
  systemd-run --user --scope --quiet -p CPUWeight=1000 vkcube --wsi wayland --width 960 --height 720 > "$D/$s.vkcube.log" 2>&1 & V=$!
  sleep 3
  case $s in cpu) cpu_on;; gpu) gpu_on;; both) cpu_on; gpu_on;; esac
  sleep 1
  { date +%T; cat /proc/pressure/cpu /proc/pressure/memory; ps -eo pcpu=,comm= --sort=-pcpu | head -4; } > "$D/$s.env.txt"
  sleep 9;  tre --stats > "$D/$s.1.txt" 2>&1
  sleep 10; tre --stats > "$D/$s.2.txt" 2>&1
  sleep 10; tre --stats > "$D/$s.3.txt" 2>&1
  cat /proc/pressure/cpu >> "$D/$s.env.txt"
  journalctl --user -u tre-bench-gpu --since "-50s" -o cat 2>/dev/null | grep gpuhog | tail -2 > "$D/$s.gpuhog.txt"
  off; kill "$V" 2>/dev/null; wait "$V" 2>/dev/null; V=
  sleep 2
done
echo "Xong: $D (tools/frame-bench-summary.py $D)"
