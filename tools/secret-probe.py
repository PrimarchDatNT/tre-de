#!/usr/bin/env python3
"""Đo kho khoá (Secret Service) trả lời nhanh cỡ nào khi bị bỏ lạnh và khi được giữ nóng.

Mỗi lần đo làm đúng chuỗi lời gọi của Chromium (freedesktop_secret_key_provider.cc):
ReadAlias(default), Get(Label), Unlock(collection), OpenSession(plain), SearchItems{application},
Unlock(item), GetSecrets, Close. Chromium chờ MỖI lời gọi tối đa 3 s. Khoá đọc ra bị bỏ ngay,
chỉ ghi độ dài. Không bao giờ gọi Prompt (không hiện hộp thoại).

Giữa các lần đo, tiến trình này ping chính bus (org.freedesktop.DBus) mỗi giây để code D-Bus của nó
luôn nóng: thời gian đo là của ksecretd (và bus), không phải của tiến trình đo.

Dùng: secret-probe.py OUT.tsv PHÚT [KSECRETD_PID] [--full-warm | --no-warm]
Mỗi vòng: lạnh 180 s (không gọi kho khoá) → đo; giữ nóng 60 s (mỗi 2 s một lần) → đo. Giữ nóng mặc
định là OpenSession, SearchItems, Close (secret-warm 5c217c3); `--full-warm` là đủ chuỗi như đo
(secret-warm từ 5fa6ee6), và mỗi lần giữ nóng được ghi thành dòng "giữ". `--no-warm`: 60 s đó cũng
không gọi kho khoá, lần đo sau đó ghi là "nghỉ" (để đo phần giữ nóng của compositor, secret-warm từ
919ef36).
"""
import sys, time
import dbus

out_path, minutes = sys.argv[1], float(sys.argv[2])
args = [a for a in sys.argv[3:] if not a.startswith("--")]
kpid = args[0] if args else None
FULL_WARM = "--full-warm" in sys.argv
NO_WARM = "--no-warm" in sys.argv
APP = "brave"
COLD, WARM, PERIOD = 180, 60, 2
TIMEOUT = 20

bus = dbus.SessionBus()
drv = bus.get_object("org.freedesktop.DBus", "/org/freedesktop/DBus")
SVC = "org.freedesktop.secrets"
S_IF = "org.freedesktop.Secret.Service"


def kstat():
    if not kpid:
        return (0, 0, 0)
    try:
        f = open(f"/proc/{kpid}/stat").read().rsplit(") ", 1)[1].split()
        return (int(f[7]), int(f[9]), int(f[11]) + int(f[12]))  # minflt, majflt, utime+stime
    except OSError:
        return (0, 0, 0)


def call(obj, iface, method, *args):
    t = time.monotonic()
    r = obj.get_dbus_method(method, iface)(*args, timeout=TIMEOUT)
    return r, (time.monotonic() - t) * 1000


def chromium_like():
    """Trả về (danh sách (tên, ms), ghi chú)."""
    svc = bus.get_object(SVC, "/org/freedesktop/secrets")
    steps = []
    coll_path, ms = call(svc, S_IF, "ReadAlias", "default"); steps.append(("ReadAlias", ms))
    coll = bus.get_object(SVC, coll_path)
    _, ms = call(coll, "org.freedesktop.DBus.Properties", "Get", "org.freedesktop.Secret.Collection", "Label"); steps.append(("Get", ms))
    (unlocked, prompt), ms = call(svc, S_IF, "Unlock", dbus.Array([coll_path], signature="o")); steps.append(("Unlock", ms))
    if str(prompt) != "/":
        return steps, "collection khoá (cần prompt) — dừng"
    (_, session), ms = call(svc, S_IF, "OpenSession", "plain", dbus.String("", variant_level=1)); steps.append(("OpenSession", ms))
    sess = bus.get_object(SVC, session)
    note = ""
    try:
        items, ms = call(coll, "org.freedesktop.Secret.Collection", "SearchItems", dbus.Dictionary({"application": APP}, signature="ss")); steps.append(("SearchItems", ms))
        if not items:
            return steps, "không thấy mục"
        (_, prompt), ms = call(svc, S_IF, "Unlock", dbus.Array([items[0]], signature="o")); steps.append(("UnlockItem", ms))
        secrets, ms = call(svc, S_IF, "GetSecrets", dbus.Array([items[0]], signature="o"), session); steps.append(("GetSecrets", ms))
        note = f"{len(items)} mục, khoá dài {len(secrets[items[0]][2])}"
        del secrets
    finally:
        _, ms = call(sess, "org.freedesktop.Secret.Session", "Close"); steps.append(("Close", ms))
    return steps, note


def warm_ping():
    svc = bus.get_object(SVC, "/org/freedesktop/secrets")
    (_, session), _ = call(svc, S_IF, "OpenSession", "plain", dbus.String("", variant_level=1))
    call(svc, S_IF, "SearchItems", dbus.Dictionary({"xdg:schema": "chrome_libsecret_os_crypt_password_v2"}, signature="ss"))
    call(bus.get_object(SVC, session), "org.freedesktop.Secret.Session", "Close")


def idle(seconds):
    end = time.monotonic() + seconds
    while time.monotonic() < end:
        drv.get_dbus_method("GetId", "org.freedesktop.DBus")()
        time.sleep(1)


def measure(kind, out):
    before = kstat()
    t = time.monotonic()
    try:
        steps, note = chromium_like()
    except dbus.DBusException as e:
        steps, note = [], f"lỗi {e.get_dbus_name()}"
    total = (time.monotonic() - t) * 1000
    after = kstat()
    worst = max(steps, key=lambda s: s[1]) if steps else ("-", 0)
    line = "\t".join([time.strftime("%H:%M:%S"), kind, f"{total:.0f}", f"{worst[0]}={worst[1]:.0f}",
                      f"minflt+{after[0]-before[0]}", f"majflt+{after[1]-before[1]}", f"cpu+{after[2]-before[2]}",
                      " ".join(f"{n}={ms:.0f}" for n, ms in steps), note])
    out.write(line + "\n"); out.flush()
    if kind != "giữ":
        print(line, flush=True)


with open(out_path, "a") as out:
    out.write(f"# bắt đầu {time.strftime('%H:%M:%S')} ksecretd={kpid}\n")
    measure("đầu", out)
    end = time.monotonic() + minutes * 60
    while time.monotonic() < end:
        idle(COLD)
        measure("lạnh", out)
        if NO_WARM:
            idle(WARM)
            measure("nghỉ", out)
            continue
        w_end = time.monotonic() + WARM
        while time.monotonic() < w_end:
            t = time.monotonic()
            if FULL_WARM:
                measure("giữ", out)
            else:
                try:
                    warm_ping()
                except dbus.DBusException:
                    pass
            time.sleep(max(0, PERIOD - (time.monotonic() - t)))
        measure("nóng", out)
