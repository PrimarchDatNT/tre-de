#!/bin/bash
# Một đợt ép tải đo kho khoá (Secret Service) như đợt 9–11 trong stress-hp-2026-12-15.md. Chạy trên máy
# thử, trong phiên TRE đã đăng nhập (qua ssh cũng được), từ checkout tre-de của máy đó:
#   tools/stress-keyring.sh SỐ_ĐỢT [--full-warm | --no-warm]
# - sao cookie và mật khẩu Brave ra ~/.cache/brave-backup-<ngày>-run<N> trước (đợt 7 từng làm mất đăng nhập);
# - tools/stress.sh giữ 4 GB (stress-hog.py) cùng hai bản build, dừng sau 17 phút;
# - secret-probe.py đo kho khoá 13,5 phút: ~/.cache/secret-probe-run<N>.tsv (cờ thứ hai đưa thẳng cho nó);
# - ks-sampler.py ghi trạng thái ksecretd, dbus-broker và tiến trình đo: ~/.cache/ks-sampler-run<N>.tsv.
# Trong lúc chạy đừng mở Brave mới. Số dòng log phiên lúc bắt đầu ghi ở ~/.cache/tre-stress-log-start.
set -eu
n=${1:?số đợt}
mode=${2:-}
repo=$(cd "$(dirname "$0")/.." && pwd)
uid=$(id -u)
export XDG_RUNTIME_DIR=${XDG_RUNTIME_DIR:-/run/user/$uid}
export DBUS_SESSION_BUS_ADDRESS=${DBUS_SESSION_BUS_ADDRESS:-unix:path=$XDG_RUNTIME_DIR/bus}

profile=$HOME/.config/BraveSoftware/Brave-Browser/Default
if [ -f "$profile/Cookies" ]; then
    b=$HOME/.cache/brave-backup-$(date +%Y%m%d)-run$n
    mkdir -p "$b" && chmod 700 "$b"
    for f in Cookies "Login Data"; do sqlite3 "file:$profile/$f?mode=ro" ".backup '$b/$f'"; done
    echo "sao cookie: $(sqlite3 "$b/Cookies" 'select count(*) from cookies') cookie → $b"
fi
wc -l < ~/.local/state/tre/session.log > ~/.cache/tre-stress-log-start

k=$(pgrep -u "$uid" -x ksecretd || true)
br=$(pgrep -u "$uid" -x dbus-broker | head -1 || true)
echo "ksecretd=$k broker=$br"
systemd-run --user --unit=tre-stress --collect -p WorkingDirectory="$repo" --setenv=PATH="$PATH" \
    bash -c "exec tools/stress.sh -c \"python3 -u $repo/tools/stress-hog.py 4\" > $HOME/.cache/tre-stress-run.log 2>&1"
systemd-run --user --on-active=1020 --unit=tre-stress-stop --collect systemctl --user stop tre-stress
# $mode để trống thì không thành đối số.
# shellcheck disable=SC2086
systemd-run --user --unit=tre-probe --collect \
    python3 -u "$repo/tools/secret-probe.py" "$HOME/.cache/secret-probe-run$n.tsv" 13.5 "$k" $mode
sleep 1
p=$(systemctl --user show -p MainPID --value tre-probe)
systemd-run --user --unit=tre-ks-sampler --collect \
    python3 "$repo/tools/ks-sampler.py" "$HOME/.cache/ks-sampler-run$n.tsv" "ksecretd=$k" "broker=$br" "probe=$p"
date +%T
systemctl --user is-active tre-stress tre-probe tre-ks-sampler | tr '\n' ' '
echo
