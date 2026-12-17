#!/usr/bin/env python3
"""resize-check: kéo đổi cỡ một cửa sổ thật nhanh trong TRE lồng, kiểm app theo kịp và compositor chờ app.

  tools/resize-check.py [--bin DIR] [--app CMD] [--hz 1000] [--seconds 3]

Chạy hoàn toàn trong một Xvfb riêng: không hiện gì trên màn hình thật, không đụng phiên đang chạy.
Compositor lồng (`--no-bar`, Desktop 3, WAYLAND_DEBUG=server để đếm thông điệp) mở APP (mặc định tre-perf
của bản build); cửa sổ mở giữa màn hình. Giữ Alt + chuột phải ở giữa màn hình (giữa cửa sổ thì kéo góc
dưới phải) rồi lắc chuột HZ lần mỗi giây trong SECONDS giây bằng XTest, như chuột thật kéo nhanh.

Đạt khi cả ba:
- app còn chạy sau khi thả chuột (tụt lại quá xa thì hàng đợi gửi cho nó đầy 4 MB, compositor ngắt nó);
- 2 s sau khi thả chuột app dùng dưới 0,3 s CPU (không còn vẽ dồn những cỡ cũ);
- lúc kéo số configure compositor gửi không quá số commit của app + 2: compositor chờ app vẽ xong cỡ
  trước mới gửi cỡ mới (mỗi lúc chỉ một configure đang chờ; +2 cho hai đầu đoạn đo).

Cần Xvfb, libX11, libXtst và bản build ở BIN (mặc định packaging/arch/src/target/release:
`cargo build --release --locked -p compositor -p perf` với CARGO_TARGET_DIR đó).
Exit 0 đạt, 1 không đạt, 2 không chạy được.
"""
import argparse
import ctypes
import json
import os
import re
import shutil
import signal
import socket
import subprocess
import sys
import tempfile
import time
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
RUNTIME = Path(os.environ.get("XDG_RUNTIME_DIR", f"/run/user/{os.getuid()}"))
ALT_L = 0xFFE9
RIGHT_BUTTON = 3
# Biên độ lắc chuột quanh điểm bấm (pixel): cửa sổ lớn lên, nhỏ lại (tới cỡ tối thiểu) liên tục.
SWING = (220, 160)
MAX_CPU_AFTER = 0.3
# Configure được gửi trước commit của nó: một ở đầu đoạn đo, một ở cuối.
SLACK_CONFIGURES = 2


def fail(msg):
    print(f"resize-check: {msg}")
    sys.exit(2)


class XTest:
    """Chuột và phím giả trên display X `name` (libXtst qua ctypes, không cần xdotool)."""

    def __init__(self, name):
        self.x11 = ctypes.CDLL("libX11.so.6")
        self.xtst = ctypes.CDLL("libXtst.so.6")
        self.x11.XOpenDisplay.restype = ctypes.c_void_p
        self.x11.XOpenDisplay.argtypes = [ctypes.c_char_p]
        for f in (self.x11.XFlush, self.x11.XCloseDisplay):
            f.argtypes = [ctypes.c_void_p]
        self.x11.XDefaultRootWindow.argtypes = [ctypes.c_void_p]
        self.x11.XDefaultRootWindow.restype = ctypes.c_ulong
        self.x11.XKeysymToKeycode.argtypes = [ctypes.c_void_p, ctypes.c_ulong]
        self.x11.XQueryTree.argtypes = [ctypes.c_void_p, ctypes.c_ulong] + [ctypes.c_void_p] * 3 + [ctypes.c_void_p]
        self.x11.XGetGeometry.argtypes = [ctypes.c_void_p, ctypes.c_ulong] + [ctypes.c_void_p] * 7
        self.x11.XFree.argtypes = [ctypes.c_void_p]
        self.x11.XSetInputFocus.argtypes = [ctypes.c_void_p, ctypes.c_ulong, ctypes.c_int, ctypes.c_ulong]
        self.xtst.XTestFakeMotionEvent.argtypes = [ctypes.c_void_p, ctypes.c_int, ctypes.c_int, ctypes.c_int, ctypes.c_ulong]
        self.xtst.XTestFakeButtonEvent.argtypes = [ctypes.c_void_p, ctypes.c_uint, ctypes.c_int, ctypes.c_ulong]
        self.xtst.XTestFakeKeyEvent.argtypes = [ctypes.c_void_p, ctypes.c_uint, ctypes.c_int, ctypes.c_ulong]
        self.dpy = self.x11.XOpenDisplay(name.encode())
        if not self.dpy:
            fail(f"không mở được display {name}")

    def largest_window(self):
        """Cửa sổ con lớn nhất của root (cửa sổ của compositor lồng): (id, x, y, w, h)."""
        root = self.x11.XDefaultRootWindow(self.dpy)
        r, p, children, n = ctypes.c_ulong(), ctypes.c_ulong(), ctypes.POINTER(ctypes.c_ulong)(), ctypes.c_uint()
        self.x11.XQueryTree(self.dpy, root, ctypes.byref(r), ctypes.byref(p), ctypes.byref(children), ctypes.byref(n))
        best = None
        for i in range(n.value):
            g = [ctypes.c_int() for _ in range(2)] + [ctypes.c_uint() for _ in range(4)]
            self.x11.XGetGeometry(self.dpy, children[i], ctypes.byref(r), *(ctypes.byref(v) for v in g))
            x, y, w, h = g[0].value, g[1].value, g[2].value, g[3].value
            if best is None or w * h > best[3] * best[4]:
                best = (children[i], x, y, w, h)
        if n.value:
            self.x11.XFree(children)
        return best

    def focus(self, window):
        """Đưa bàn phím X vào `window`: không có trình quản lý cửa sổ thì winit chỉ nhận phím (cả Alt
        đang giữ) khi chính nó có focus."""
        self.x11.XSetInputFocus(self.dpy, window, 2, 0)  # RevertToParent, CurrentTime
        self.x11.XFlush(self.dpy)

    def move(self, x, y):
        self.xtst.XTestFakeMotionEvent(self.dpy, -1, int(x), int(y), 0)
        self.x11.XFlush(self.dpy)

    def button(self, b, down):
        self.xtst.XTestFakeButtonEvent(self.dpy, b, down, 0)
        self.x11.XFlush(self.dpy)

    def key(self, keysym, down):
        self.xtst.XTestFakeKeyEvent(self.dpy, self.x11.XKeysymToKeycode(self.dpy, keysym), down, 0)
        self.x11.XFlush(self.dpy)


def free_display():
    for n in range(90, 130):
        if not Path(f"/tmp/.X11-unix/X{n}").exists() and not Path(f"/tmp/.X{n}-lock").exists():
            return n
    fail("không còn số display trống (:90–:129)")


def cpu_seconds(pid):
    """Thời gian CPU (user + system) của tiến trình, giây; None nếu nó đã thoát."""
    try:
        fields = Path(f"/proc/{pid}/stat").read_text().rsplit(")", 1)[1].split()
    except (FileNotFoundError, ProcessLookupError):
        return None
    if fields[0] == "Z":
        return None
    return (int(fields[11]) + int(fields[12])) / os.sysconf("SC_CLK_TCK")


def ipc_state(sock_path):
    """Dòng trạng thái đầu tiên compositor gửi khi nối vào socket IPC."""
    with socket.socket(socket.AF_UNIX) as s:
        s.settimeout(2)
        s.connect(str(sock_path))
        data = b""
        while b"\n" not in data:
            chunk = s.recv(65536)
            if not chunk:
                break
            data += chunk
    return json.loads(data.split(b"\n", 1)[0])


def ipc_send(sock_path, *commands):
    """Gửi lệnh. Đọc dòng trạng thái đầu trước: compositor gửi nó ngay khi nhận kết nối, gặp socket đã
    đóng thì bỏ client đó cùng các lệnh chưa đọc."""
    with socket.socket(socket.AF_UNIX) as s:
        s.settimeout(2)
        s.connect(str(sock_path))
        data = b""
        while b"\n" not in data:
            chunk = s.recv(65536)
            if not chunk:
                break
            data += chunk
        for c in commands:
            s.sendall((json.dumps(c) + "\n").encode())
        time.sleep(0.3)


def wait_for(what, check, seconds):
    end = time.monotonic() + seconds
    while time.monotonic() < end:
        value = check()
        if value:
            return value
        time.sleep(0.1)
    raise TimeoutError(what)


def count_messages(log, start, end):
    """Số configure compositor gửi cho cửa sổ và số commit app gửi trong đoạn log [start, end)."""
    with open(log, "rb") as f:
        f.seek(start)
        text = f.read(end - start).decode(errors="replace")
    configures = len(re.findall(r" -> xdg_toplevel@\d+\.configure\(", text))
    commits = len(re.findall(r" <- wl_surface@\d+\.commit,", text))
    return configures, commits


def main():
    ap = argparse.ArgumentParser(description=__doc__.split("\n")[0])
    ap.add_argument("--bin", default=str(ROOT / "packaging/arch/src/target/release"))
    ap.add_argument("--app", help="lệnh mở cửa sổ (mặc định BIN/perf)")
    ap.add_argument("--hz", type=int, default=1000, help="số lần chuột di mỗi giây")
    ap.add_argument("--seconds", type=float, default=3.0)
    args = ap.parse_args()
    bin_dir = Path(args.bin)
    compositor = bin_dir / "compositor"
    app = args.app or str(bin_dir / "perf")
    if not compositor.exists():
        fail(f"không có {compositor}")
    if not shutil.which("Xvfb"):
        fail("không có Xvfb")

    tmp = Path(tempfile.mkdtemp(prefix="resize-check-"))
    (tmp / "cfg/tre").mkdir(parents=True)
    log = tmp / "compositor.log"
    n = free_display()
    xvfb = subprocess.Popen(["Xvfb", f":{n}", "-screen", "0", "1920x1200x24", "-nolisten", "tcp"],
                            stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    before = set(os.listdir(RUNTIME))
    comp = None
    new_sockets = []
    try:
        wait_for("Xvfb", lambda: Path(f"/tmp/.X11-unix/X{n}").exists(), 5)
        env = {k: v for k, v in os.environ.items() if k not in ("WAYLAND_DISPLAY", "TRE_SOCKET")}
        env.update(DISPLAY=f":{n}", XDG_CONFIG_HOME=str(tmp / "cfg"), WAYLAND_DEBUG="server")
        with open(log, "wb") as out:
            comp = subprocess.Popen([str(compositor), "--no-bar"], env=env, stdout=out, stderr=out, start_new_session=True)

        def nested_socket():
            new = [f for f in set(os.listdir(RUNTIME)) - before if re.fullmatch(r"tre-wayland-\d+\.sock", f)]
            return new[0] if new else None

        sock_name = wait_for("socket IPC của compositor lồng", nested_socket, 10)
        num = re.search(r"\d+", sock_name).group()
        if num == "1":
            fail("compositor lồng lấy số 1 (của phiên thật): dừng")
        new_sockets = [f"tre-wayland-{num}.sock", f"wayland-{num}", f"wayland-{num}.lock"]
        sock = RUNTIME / sock_name
        time.sleep(0.5)
        ipc_send(sock, {"cmd": "desk", "desk": 3}, {"cmd": "launch", "command": app, "terminal": False})
        window = wait_for("cửa sổ của app", lambda: (ipc_state(sock).get("windows") or [None])[0], 15)
        pid = window["pid"]
        time.sleep(1.5)  # lần vẽ đầu

        x = XTest(f":{n}")
        geo = x.largest_window()
        if not geo:
            fail("không thấy cửa sổ của compositor lồng trong Xvfb")
        win, gx, gy, gw, gh = geo
        cx, cy = gx + gw // 2, gy + gh // 2
        x.focus(win)
        x.move(cx, cy)
        time.sleep(0.2)
        x.key(ALT_L, True)
        x.button(RIGHT_BUTTON, True)
        cpu0 = cpu_seconds(pid)
        log_start = log.stat().st_size
        t0 = time.monotonic()
        steps = int(args.hz * args.seconds)
        period = 1.0 / args.hz
        for i in range(steps):
            phase = (i % 1000) / 1000  # một vòng mỗi 1000 bước: tam giác −1 → 1 → −1
            tri = 4 * phase - 1 if phase < 0.5 else 3 - 4 * phase
            x.move(cx + tri * SWING[0], cy + tri * SWING[1])
            time.sleep(max(0.0, t0 + (i + 1) * period - time.monotonic()))
        x.button(RIGHT_BUTTON, False)
        x.key(ALT_L, False)
        drag = time.monotonic() - t0
        log_end = log.stat().st_size
        cpu1 = cpu_seconds(pid)
        time.sleep(2)
        cpu2 = cpu_seconds(pid)

        alive = cpu2 is not None
        during = (cpu1 - cpu0) if cpu1 is not None and cpu0 is not None else None
        after = (cpu2 - cpu1) if alive and cpu1 is not None else None
        configures, commits = count_messages(log, log_start, log_end)
        ok_alive = alive
        ok_after = after is not None and after < MAX_CPU_AFTER
        ok_wait = configures > 0 and configures <= commits + SLACK_CONFIGURES
        verdict = "ĐẠT" if ok_alive and ok_after and ok_wait else "KHÔNG ĐẠT"
        mark = lambda ok: "✓" if ok else "✗"
        print(f"resize-check: {verdict} · {window.get('app_id') or app} · kéo {drag:.1f} s, {steps} lần chuột di")
        print(f"  {mark(ok_alive)} app {'còn chạy' if alive else 'đã thoát (bị ngắt?)'} sau khi thả chuột")
        print(f"  {mark(ok_after)} CPU của app 2 s sau khi thả: {after:.2f} s (ngưỡng {MAX_CPU_AFTER})" if after is not None
              else f"  {mark(False)} CPU của app 2 s sau khi thả: không đo được")
        print(f"  {mark(ok_wait)} lúc kéo: {configures} configure, {commits} commit của app "
              f"(compositor chờ app thì configure ≤ commit + {SLACK_CONFIGURES})")
        if during is not None:
            print(f"  · CPU của app lúc kéo: {during:.2f} s")
        if verdict == "ĐẠT":
            shutil.rmtree(tmp, ignore_errors=True)
        else:
            print(f"  log compositor (WAYLAND_DEBUG=server): {log}")
        return 0 if verdict == "ĐẠT" else 1
    except TimeoutError as e:
        print(f"resize-check: hết giờ chờ {e}; log compositor: {log}")
        return 2
    finally:
        if comp and comp.poll() is None:
            os.killpg(comp.pid, signal.SIGTERM)
            try:
                comp.wait(5)
            except subprocess.TimeoutExpired:
                os.killpg(comp.pid, signal.SIGKILL)
        xvfb.terminate()
        xvfb.wait()
        for f in new_sockets:
            (RUNTIME / f).unlink(missing_ok=True)


if __name__ == "__main__":
    sys.exit(main())
