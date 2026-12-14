#!/usr/bin/env bash
# Ép CPU và RAM bằng vài bản build thật trong lúc dùng TRE, rồi báo áp lực đạt được và các lần
# compositor đứng hình kèm lý do (dòng "Giật hình" / "Dựng cảnh lâu" của luồng canh, từ 0.53.0).
#
#   tools/stress.sh [-n SỐ_BẢN] [-c LỆNH]... [--keep]
#
#   -n SỐ_BẢN  số bản build sạch của chính workspace này chạy song song (mặc định 2); mỗi bản dùng
#              hết số lõi và thư mục target riêng.
#   -c LỆNH    thêm một lệnh chạy song song (lặp được). Build Rust ít khi làm đầy RAM; build Gradle thì
#              có, ví dụ: -c 'cd ~/app && ./gradlew assembleDebug --rerun-tasks --no-daemon'
#   --keep     giữ thư mục target khi xong (mặc định xoá, mỗi bản vài GB).
#
# Chạy trong phiên TRE (cần `tre --stats`), máy có cargo và thư viện dựng như khi dựng TRE. Trong lúc
# chạy cứ dùng máy như thường, nhất là app vẽ liên tục (video, sticker động). Log, mẫu áp lực mỗi giây
# và `tre --stats` mỗi 5 giây nằm ở ~/.cache/tre-stress/<giờ chạy>/ (ổ đĩa, không phải /tmp: tmpfs
# nằm trong RAM).
set -euo pipefail
# Mỗi việc chạy nền một nhóm tiến trình riêng, để lúc thoát (cả Ctrl-C) dừng được cả cây của nó: không
# có job control thì việc chạy nền bỏ qua Ctrl-C, cargo và Gradle sẽ chạy tiếp sau khi script thoát.
set -m

copies=2
keep=
cmds=()
while (($#)); do
    case $1 in
        -n) copies=${2:?-n cần số bản}; shift 2 ;;
        -c) cmds+=("${2:?-c cần lệnh}"); shift 2 ;;
        --keep) keep=1; shift ;;
        -h | --help) sed -n '2,/^set /{/^set /d;s/^# \{0,1\}//;p}' "$0"; exit 0 ;;
        *) echo "không hiểu: $1 (xem -h)" >&2; exit 2 ;;
    esac
done

[[ $copies =~ ^[0-9]+$ ]] || { echo "-n cần một số" >&2; exit 2; }
((copies + ${#cmds[@]})) || { echo "không có gì để chạy (-n 0 mà không có -c)" >&2; exit 2; }

repo=$(cd "$(dirname "$0")/.." && pwd)
log=${XDG_STATE_HOME:-$HOME/.local/state}/tre/session.log
tre --stats > /dev/null || { echo "cần chạy trong phiên TRE (tre --stats lỗi)" >&2; exit 1; }
out=${XDG_CACHE_HOME:-$HOME/.cache}/tre-stress/$(date +%Y%m%d-%H%M%S)
mkdir -p "$out"
from=$(wc -l < "$log")
before=$(tre --stats | grep 'lúc dựng:' || true) # lần giật cũ còn trong tre --stats, không tính

# Mỗi giây: giờ, PSI some avg10 của RAM và CPU (%), RAM còn dùng được và swap đã dùng (GB).
sample() {
    while :; do
        printf '%s %s %s %s\n' "$(date +%T)" \
            "$(awk -F'[ =]' '/^some/{print $3}' /proc/pressure/memory 2> /dev/null || echo -)" \
            "$(awk -F'[ =]' '/^some/{print $3}' /proc/pressure/cpu 2> /dev/null || echo -)" \
            "$(awk '/^MemAvailable/{a=$2} /^SwapTotal/{t=$2} /^SwapFree/{f=$2}
                    END{printf "%.1f %.1f", a/1048576, (t-f)/1048576}' /proc/meminfo)"
        sleep 1
    done >> "$out/samples.txt"
}
stats() { while :; do echo "=== $(date +%T)"; tre --stats 2>&1 || true; sleep 5; done >> "$out/stats.log"; }
pids=()
sample & watchers=($!)
stats & watchers+=($!)
cleanup() {
    for pid in "${watchers[@]}" "${pids[@]}"; do
        kill -- -"$pid" 2> /dev/null || true
    done
    wait 2> /dev/null || true
    [[ $keep ]] || rm -rf "$out"/target-*
}
trap cleanup EXIT

start=$(date +%s)
job() { # tên, rồi lệnh; ghi thời gian xong và mã thoát vào done.txt
    local name=$1 code=0
    shift
    "$@" > "$out/$name.log" 2>&1 || code=$?
    echo "$name: thoát $code sau $(($(date +%s) - start)) giây" >> "$out/done.txt"
}
for ((i = 1; i <= copies; i++)); do
    (cd "$repo" && export CARGO_TARGET_DIR=$out/target-$i && job "cargo-$i" cargo build --release --locked --workspace) &
    pids+=($!)
done
for i in "${!cmds[@]}"; do
    job "lenh-$((i + 1))" bash -c "${cmds[i]}" &
    pids+=($!)
done
echo "Đang chạy $copies bản build TRE và ${#cmds[@]} lệnh thêm; log ở $out"
wait "${pids[@]}" || true
sleep 5 # bắt nốt `tre --stats` sau khi build xong

# LC_ALL=C: với LC_NUMERIC=vi_VN (dấu phẩy thập phân) `sort -g` chỉ đọc phần nguyên, xếp sai số lẻ
# (lapHP từng báo RAM còn 3.8 GB trong khi mẫu thấp nhất là 3.2).
max() { LC_ALL=C sort -k"$1" -g "$out/samples.txt" | tail -n 1 | cut -d' ' -f"$1"; }
min() { LC_ALL=C sort -k"$1" -g "$out/samples.txt" | head -n 1 | cut -d' ' -f"$1"; }
echo
cat "$out/done.txt"
echo "Áp lực cao nhất (PSI some avg10): RAM $(max 2)%, CPU $(max 3)%"
echo "RAM còn dùng được thấp nhất $(min 4) GB, swap đã dùng cao nhất $(max 5) GB"
echo
echo "Dòng đứng hình mới trong $log (tối đa một dòng mỗi 5 giây):"
tail -n +"$((from + 1))" "$log" | grep -E 'Giật hình|Dựng cảnh lâu' || echo "  (không có)"
echo
echo "Lý do trong tre --stats (gộp theo chỗ chờ, mỗi lần giật tính một lần):"
grep -h 'lúc dựng:' "$out/stats.log" | sort -u | grep -vxF -e "$before" |
    sed -E 's/^ *lúc dựng: //; s/,? ?[0-9]+\/[0-9]+ mẫu\)/)/; s/ \(\)//; s/, áp lực RAM.*//' | sort | uniq -c | sort -rn ||
    echo "  (không có)"
