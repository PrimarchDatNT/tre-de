#!/bin/bash
# gpu-pin-trace.sh THƯ_MỤC [GIÂY]: ghi trace luồng chính của phiên TRE đang chạy (mặc định 300 s), để biết khung nào
# chờ nạp lại buffer GPU từ swap, lần lật khung nào ghim framebuffer lâu và app nào giữ khoá buffer lúc đó.
# Cần root: pkexec "$PWD/tools/gpu-pin-trace.sh" ~/.cache/tre-stress/trace-$(date +%H%M) (THƯ_MỤC trên ổ đĩa, đừng để
# trong /tmp: tmpfs nằm trong RAM). Đọc: tools/gpu-pin-trace.py THƯ_MỤC.
set -eu
D=${1:?THƯ_MỤC}; S=${2:-300}
case $D in /*) ;; *) echo "THƯ_MỤC phải là đường dẫn tuyệt đối (pkexec đổi thư mục hiện tại)" >&2; exit 2;; esac
# chỉ tạo THƯ_MỤC (rồi trả nó cho user lúc xong): thư mục cha tạo dưới quyền root sẽ thuộc root
[ -d "$(dirname "$D")" ] || { echo "chưa có $(dirname "$D"): tạo nó trước, không cần root" >&2; exit 2; }
[ "$(id -u)" = 0 ] || { echo "cần root: pkexec $0 $*" >&2; exit 2; }
T=$(pgrep -x tre | head -1); [ -n "$T" ] || { echo "không có tiến trình tre" >&2; exit 1; }
mkdir "$D" 2>/dev/null || [ -d "$D" ] || exit 1; echo "$T" > "$D/tre-tid.txt"
E=/sys/kernel/tracing/dynamic_events
probes() {
  echo 'f:tregp/gp_in __i915_gem_object_get_pages obj=obj:x64 size=obj->base.size:u64 dmabuf=obj->base.dma_buf:x64' >> $E
  echo 'f:tregp/gp_out __i915_gem_object_get_pages%return ret=$retval' >> $E
  echo 'f:tregp/pin_in i915_fb_pin_ggtt_pin obj=obj:x64 size=obj->size:u64' >> $E
  echo 'f:tregp/pin_out i915_fb_pin_ggtt_pin%return ret=$retval' >> $E
}
cleanup() {
  for p in gp_in gp_out pin_in pin_out; do echo "-:tregp/$p" >> $E 2>/dev/null || true; done
  chown -R "${PKEXEC_UID:-${SUDO_UID:-0}}" "$D"
}
trap cleanup EXIT
probes
timeout -s INT "$S" trace-cmd record -o "$D/trace.dat" \
  -e sched:sched_switch -f "prev_pid==$T" -R "stacktrace if prev_pid == $T" \
  -e sched:sched_waking -f "pid==$T" -R "stacktrace if pid == $T" \
  -e tregp:gp_in -e tregp:gp_out -e tregp:pin_in -e tregp:pin_out > "$D/record.log" 2>&1 || true
ps -eLo lwp=,pid=,comm= > "$D/threads.txt"
echo "Xong: $D (tools/gpu-pin-trace.py $D)"
