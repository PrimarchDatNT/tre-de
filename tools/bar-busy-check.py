#!/usr/bin/env python3
"""bar-busy-check: bấm Super phải mở bảng ngay cả khi bar đang tìm biểu tượng cho app mới hay đang bận.

  tools/bar-busy-check.py [BAR] [--dirs N]

BAR mặc định target/release/bar (`cargo build --release -p bar`); `/usr/bin/tre-bar` để thử bản đã cài.
Chạy trong D-Bus và KWin ảo riêng (`kwin_wayland --virtual`): không hiện gì trên màn hình, không đụng phiên
thật. Script đóng vai compositor (socket IPC `TRE_SOCKET`): gửi danh sách cửa sổ và lệnh Toggle như lúc bấm
Super, thanh bar ẩn (`bar_hidden`, Super mở bảng gộp "bar-hub"); đọc `WAYLAND_DEBUG` của bar để biết lúc
bảng được tạo và đóng. HOME tạm có theme biểu tượng giả (~/.local/share/icons/hicolor, N thư mục rỗng),
nên tìm biểu tượng cho một app mới tốn cỡ một giây cả khi nằm trong RAM, như ổ cứng quay đang bận.

Đạt khi cả ba:
- A. Cửa sổ app mới, 0,2 s sau bấm Super: bảng mở trong 300 ms (3 lần). Trước 0.70.3 bar tìm biểu tượng tab
  trên luồng chính: ~0,8 s ở đây, nhiều giây trên HP lúc mở Brave lần đầu (vụ 25-12-2026).
- B. Luồng chính bị dừng (ptrace, luồng đọc IPC vẫn chạy) trong lúc bấm Super hai lần cách 150 ms: sau đó bảng
  đang mở (3 lần). Lần bấm dồn hàng lúc bar bận tính một lần; trước 0.70.3 chúng chạy liền nhau: mở rồi đóng.
- C. Bar rảnh, bấm hai lần cách 300 ms: bảng đóng (3 lần), tức không gộp nhầm hai lần bấm thật.

Cần kwin_wayland, dbus-run-session. Theme giả (N mặc định 150.000) tạo một lần ở
~/.cache/tre-bar-check/. Exit 0 đạt, 1 không đạt, 2 không chạy được. Mỗi lần chạy ~70 giây.
"""
import argparse
import ctypes
import json
import os
import re
import shutil
import socket
import subprocess
import sys
import tempfile
import threading
import time
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
TOGGLE = {"toggle": "launcher"}
INNER = "TRE_BAR_CHECK_INNER"


def fail(msg):
    print(f"không chạy được: {msg}")
    sys.exit(2)


def fake_theme(n_dirs):
    """Theme hicolor giả với n_dirs thư mục rỗng, ghi trong index.theme (tạo một lần)."""
    cache = Path(os.environ.get("XDG_CACHE_HOME") or Path.home() / ".cache") / "tre-bar-check"
    root = cache / f"theme-{n_dirs}"
    if (root / "index.theme").exists():
        return root
    shutil.rmtree(root, ignore_errors=True)
    dirs = [f"d{i // 1000}/s{i % 1000}" for i in range(n_dirs)]
    for d in dirs:
        (root / d).mkdir(parents=True, exist_ok=True)
    (root / "index.theme").write_text("[Icon Theme]\nName=hicolor\nDirectories=" + ",".join(dirs) + "\n")
    return root


class Bar:
    """tre-bar chạy trong KWin ảo, nối vào socket IPC của script; ghi lúc bảng "bar-hub" mở / đóng."""

    CREATE = re.compile(r'get_layer_surface\(new id zwlr_layer_surface_v1[#@](\d+).*"([^"]*)"\)')
    DESTROY = re.compile(r'zwlr_layer_surface_v1[#@](\d+)\.destroy\(')

    def __init__(self, path, env, ipc_path, log):
        self.events = []  # (giờ, "open" | "close", id bề mặt)
        self.lock = threading.Lock()
        self.hub_ids = set()  # id đang là bảng: Wayland dùng lại id của bề mặt đã huỷ
        self.log = log
        srv = socket.socket(socket.AF_UNIX)
        srv.bind(ipc_path)
        srv.listen(1)
        srv.settimeout(10)
        bar_env = dict(env, TRE_SOCKET=ipc_path, TRE_FAKE_SYSTEM="1", WAYLAND_DEBUG="1")
        self.proc = subprocess.Popen([path], env=bar_env, stdout=subprocess.DEVNULL, stderr=subprocess.PIPE,
                                     text=True, errors="replace")
        threading.Thread(target=self._read, daemon=True).start()
        try:
            self.conn, _ = srv.accept()
        except socket.timeout:
            self.proc.kill()
            fail("bar không nối vào socket IPC")

    def _read(self):
        for line in self.proc.stderr:
            t = time.monotonic()
            m = self.CREATE.search(line)
            if m:
                with self.lock:
                    if m.group(2) == "bar-hub":
                        self.hub_ids.add(m.group(1))
                        self.events.append((t, "open", m.group(1)))
                    else:
                        self.hub_ids.discard(m.group(1))
            m = self.DESTROY.search(line)
            if m:
                with self.lock:
                    if m.group(1) in self.hub_ids:
                        self.hub_ids.discard(m.group(1))
                        self.events.append((t, "close", m.group(1)))
            if ("->" not in line and "<-" not in line) or "bar-hub" in line:
                self.log.write(f"{t:.3f} {line}")

    def mark(self, what):
        with self.lock:
            self.events.append((time.monotonic(), what, ""))

    def send(self, *msgs):
        self.conn.sendall("".join(json.dumps(m) + "\n" for m in msgs).encode())
        self.mark("send " + " ".join(json.dumps(m) for m in msgs)[:80])
        return time.monotonic()

    def timeline(self, path):
        with self.lock, open(path, "w", encoding="utf-8") as f:
            t0 = self.events[0][0] if self.events else 0
            for t, kind, sid in self.events:
                f.write(f"{t - t0:9.3f} {kind} {sid}\n")

    def opened_after(self, since, timeout):
        end = time.monotonic() + timeout
        while time.monotonic() < end:
            with self.lock:
                hit = [t for t, kind, _ in self.events if t >= since and kind == "open"]
            if hit:
                return hit[0]
            time.sleep(0.005)
        return None

    def hub_open(self):
        with self.lock:
            return bool(self.hub_ids)

    def close_hub(self):
        if self.hub_open():
            self.send(TOGGLE)
            end = time.monotonic() + 60
            while time.monotonic() < end and self.hub_open():
                time.sleep(0.05)

    def main_thread_paused(self, fn):
        """Dừng riêng luồng chính (ptrace; bar là tiến trình con nên được phép) trong lúc chạy fn."""
        libc = ctypes.CDLL(None, use_errno=True)
        libc.ptrace.argtypes = [ctypes.c_long, ctypes.c_long, ctypes.c_void_p, ctypes.c_void_p]
        if libc.ptrace(0x4206, self.proc.pid, None, None) != 0:  # PTRACE_SEIZE
            fail(f"ptrace: {os.strerror(ctypes.get_errno())}")
        libc.ptrace(0x4207, self.proc.pid, None, None)  # PTRACE_INTERRUPT
        _, status = os.waitpid(self.proc.pid, 0x40000000)  # __WALL
        self.mark(f"main thread stopped (status {status:#x})")
        try:
            fn()
        finally:
            libc.ptrace(17, self.proc.pid, None, None)  # PTRACE_DETACH
            self.mark("main thread resumed")


def state(windows):
    return {"desk": 1, "windows": windows, "focused": windows[-1]["id"] if windows else None, "bar_hidden": True}


def run(bar_path, n_dirs):
    theme = fake_theme(n_dirs)
    tmp = Path(tempfile.mkdtemp(prefix="bar-busy-check-"))
    home = tmp / "home"
    (home / ".local/share/icons").mkdir(parents=True)
    (home / ".local/share/icons/hicolor").symlink_to(theme)
    runtime = os.environ["XDG_RUNTIME_DIR"]
    kwin_sock = f"bar-busy-check-{os.getpid()}"
    env = {k: v for k, v in os.environ.items()
           if not k.startswith(("XDG_CONFIG", "XDG_DATA_HOME", "XDG_STATE", "XDG_CACHE", "WAYLAND_", "TRE_"))}
    env.pop("DISPLAY", None)
    env.update(HOME=str(home), XDG_STATE_HOME=str(tmp / "state"))
    kwin_log = open(tmp / "kwin.log", "w", encoding="utf-8")
    log = open(tmp / "bar.log", "w", encoding="utf-8")
    kwin = subprocess.Popen(
        ["kwin_wayland", "--virtual", "--width", "1280", "--height", "800", "--socket", kwin_sock,
         "--no-lockscreen", "--no-global-shortcuts", "--no-kactivities"],
        env=env, stdout=kwin_log, stderr=subprocess.STDOUT)
    bar = None
    try:
        for _ in range(100):
            if os.path.exists(os.path.join(runtime, kwin_sock)):
                break
            time.sleep(0.1)
        else:
            fail(f"KWin ảo không mở socket (log: {tmp / 'kwin.log'})")
        time.sleep(1)
        # Bản chép không mang file capability (gói đặt cap_ipc_lock cho /usr/bin/tre-bar): tiến trình có
        # capability thì không ptrace được, kể cả từ tiến trình cha.
        shutil.copy(bar_path, tmp / "bar")
        bar = Bar(str(tmp / "bar"), dict(env, WAYLAND_DISPLAY=kwin_sock), str(tmp / "ipc.sock"), log)
        bar.send(state([]))
        time.sleep(6)  # bar mở, đọc danh sách app
        t0 = bar.send(TOGGLE)  # mở bảng lần đầu (vẽ sẵn), rồi đóng
        bar.opened_after(t0, 30)
        time.sleep(1)
        bar.close_hub()
        time.sleep(1)

        res = {"A_open_ms": [], "B_hub_open": [], "C_hub_open": []}
        windows = []
        for k in range(3):
            windows.append({"id": 10 + k, "title": f"app {k}", "app_id": f"zz.busycheck.app{k}", "desk": 1})
            bar.send(state(windows))
            time.sleep(0.2)
            t0 = bar.send(TOGGLE)
            t = bar.opened_after(t0, 60)
            res["A_open_ms"].append(round((t - t0) * 1000) if t else None)
            time.sleep(1)
            bar.close_hub()
            time.sleep(12)  # quá 10 s: lần mở sau bar đọc lại danh sách app, tìm lại biểu tượng

        def two_presses():
            bar.send(TOGGLE)
            time.sleep(0.15)
            bar.send(TOGGLE)
            time.sleep(0.3)

        for _ in range(3):
            bar.main_thread_paused(two_presses)
            time.sleep(2)
            res["B_hub_open"].append(bar.hub_open())
            bar.close_hub()
            time.sleep(1)
        for _ in range(3):
            bar.send(TOGGLE)
            time.sleep(0.3)
            bar.send(TOGGLE)
            time.sleep(2)
            res["C_hub_open"].append(bar.hub_open())
            bar.close_hub()
            time.sleep(1)
        res["bar_alive"] = bar.proc.poll() is None
        bar.timeline(tmp / "timeline.txt")
        return res, tmp
    finally:
        for p in (bar.proc if bar else None, kwin):
            if p and p.poll() is None:
                p.terminate()
                try:
                    p.wait(5)
                except subprocess.TimeoutExpired:
                    p.kill()
        log.close()
        kwin_log.close()


def main():
    ap = argparse.ArgumentParser(description=__doc__.split("\n")[0])
    ap.add_argument("bar", nargs="?", default=str(ROOT / "target/release/bar"))
    ap.add_argument("--dirs", type=int, default=150000, help="số thư mục của theme giả")
    args = ap.parse_args()
    bar_path = shutil.which(args.bar) or args.bar
    if not os.access(bar_path, os.X_OK):
        fail(f"không có {bar_path}")
    for cmd in ("kwin_wayland", "dbus-run-session"):
        if not shutil.which(cmd):
            fail(f"thiếu {cmd}")
    if not os.environ.get(INNER):
        # D-Bus riêng: KWin ảo không tranh tên org.kde.KWin với phiên thật.
        env = dict(os.environ, **{INNER: "1"})
        sys.exit(subprocess.run(["dbus-run-session", "--", sys.executable, "-I", __file__, bar_path,
                                 "--dirs", str(args.dirs)], env=env, stdin=subprocess.DEVNULL).returncode)

    res, tmp = run(bar_path, args.dirs)
    ok_a = all(ms is not None and ms <= 300 for ms in res["A_open_ms"])
    ok_b = all(res["B_hub_open"])
    ok_c = not any(res["C_hub_open"])
    ok = ok_a and ok_b and ok_c and res["bar_alive"]
    print(f"{'ĐẠT' if ok else 'HỎNG'}: {bar_path}")
    print(f"  A {'✓' if ok_a else '✗'} app mới rồi bấm Super, bảng mở sau (ms): {res['A_open_ms']}")
    print(f"  B {'✓' if ok_b else '✗'} hai lần bấm lúc bar bận, bảng đang mở: {res['B_hub_open']}")
    print(f"  C {'✓' if ok_c else '✗'} hai lần bấm lúc bar rảnh, bảng đang mở: {res['C_hub_open']}")
    if not res["bar_alive"]:
        print("  bar đã thoát giữa chừng")
    if ok:
        shutil.rmtree(tmp, ignore_errors=True)
    else:
        print(f"  log: {tmp}")
    sys.exit(0 if ok else 1)


if __name__ == "__main__":
    main()
