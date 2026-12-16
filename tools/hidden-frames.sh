#!/bin/bash
# Cửa sổ ẩn vẫn được báo vẽ (frame callback) mỗi giây một lần (`Comp::send_idle_frames`).
# Chạy compositor lồng, mở foot "tick" in một dòng mỗi 50 ms (nên vẽ lại mỗi lần được báo vẽ), rồi:
#   - Desktop 1: mở foot thứ hai thành tab mới, che "tick";
#   - chuyển sang Desktop 2: cả hai nằm ở desktop đang ẩn.
# Mỗi trường hợp đọc số lần "tick" vẽ lại mỗi giây (`tre --stats` của bản lồng) 5 lần. Thoát 1 nếu
# trường hợp nào có lần đọc bằng 0 (trước 0.61.2: luôn 0, app chờ báo vẽ như Telegram ép Vulkan fifo
# treo khi một cửa sổ của nó bị ẩn).
#
#   tools/hidden-frames.sh [COMPOSITOR]
# COMPOSITOR mặc định: packaging/arch/src/target/release/compositor (dựng trước bằng cargo build
# --release --locked -p compositor với CARGO_TARGET_DIR=packaging/arch/src/target). Cần foot, socat,
# tre (lệnh `tre --stats` của gói đã cài). Cửa sổ của bản lồng hiện vài giây trên màn hình.
set -u
ROOT=$(cd "$(dirname "$0")/.." && pwd)
BIN=$(realpath "${1:-$ROOT/packaging/arch/src/target/release/compositor}")
for cmd in foot socat tre; do
    command -v "$cmd" > /dev/null || { echo "thiếu $cmd"; exit 2; }
done
WORK=$(mktemp -d)
trap 'rm -rf "$WORK"' EXIT
mkdir -p "$WORK/config/tre"
touch "$WORK/config/tre/config"
LOG="$WORK/nested.log"

XDG_CONFIG_HOME="$WORK/config" setsid -f "$BIN" --backend winit --no-bar > "$LOG" 2>&1
sleep 2
PID=$(pgrep -nf -- "^$BIN --backend winit")
N=$(grep -oE 'Created new socket.*"wayland-[0-9]+"' "$LOG" | grep -oE 'wayland-[0-9]+' | head -1)
if [ -z "$PID" ] || [ -z "$N" ] || [ "$N" = wayland-1 ]; then
    echo "không mở được compositor lồng (log: $LOG)"
    [ -n "$PID" ] && kill "$PID"
    exit 2
fi
SOCK="$XDG_RUNTIME_DIR/tre-$N.sock"
stop() {
    kill "$PID" 2> /dev/null
    sleep 1
    # Socket IPC sót lại làm `tre` tìm nhầm phiên (nó chọn socket mới nhất).
    rm -f "$SOCK"
}

cmd() { printf '%s\n' "$1" | timeout 1 socat - UNIX-CONNECT:"$SOCK" > /dev/null 2>&1; }
rate() {
    local r
    r=$(TRE_SOCKET="$SOCK" timeout 3 tre --stats 2> /dev/null | awk '$1 == "tick" { print $NF }')
    echo "${r:-0}"
}
# In các lần đọc; trả 1 nếu có lần bằng 0.
measure() {
    local out="" ok=0 r
    for _ in 1 2 3 4 5; do
        sleep 1
        r=$(rate)
        out="$out $r"
        awk -v r="$r" 'BEGIN { exit !(r > 0) }' || ok=1
    done
    echo "$1, lần vẽ lại/giây:$out"
    return $ok
}

fail=0
cmd '{"cmd":"desk","desk":1}'
sleep 0.5
WAYLAND_DISPLAY=$N setsid -f foot --app-id tick sh -c 'while :; do date +%T.%N; sleep 0.05; done' > /dev/null 2>&1
sleep 2
WAYLAND_DISPLAY=$N setsid -f foot --app-id cover > /dev/null 2>&1
sleep 2
measure "tick bị tab khác che (Desktop 1)" || fail=1
cmd '{"cmd":"desk","desk":2}'
sleep 2
measure "tick ở desktop đang ẩn (đang xem Desktop 2)" || fail=1
stop
[ $fail = 0 ] && echo "ĐẠT" || echo "HỎNG: cửa sổ ẩn không được báo vẽ"
exit $fail
