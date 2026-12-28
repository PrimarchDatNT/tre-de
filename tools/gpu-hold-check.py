#!/usr/bin/env python3
"""Thử tiến trình phụ thật `tre-gpu-hold` (`tre --gpu-hold`), không cần phiên TRE hay quyền root:

    tools/gpu-hold-check.py [binary]     # mặc định packaging/arch/src/target/release/compositor

Binary dựng ra không có setcap và RLIMIT_MEMLOCK là 8 MB, nên nó phải tự thoát. Để thử phần còn lại, một thư
viện LD_PRELOAD nhỏ (dựng bằng cc) làm nó tưởng giới hạn là vô hạn; chỉ khoá 8 KB.
"""
import os
import signal
import socket
import struct
import subprocess
import sys
import tempfile
import time

BIN = sys.argv[1] if len(sys.argv) > 1 else os.path.join(os.path.dirname(__file__), "../packaging/arch/src/target/release/compositor")
SHIM = """
#define _GNU_SOURCE
#include <sys/resource.h>
int getrlimit(__rlimit_resource_t r, struct rlimit *l) { l->rlim_cur = l->rlim_max = RLIM_INFINITY; return 0; }
int getrlimit64(__rlimit_resource_t r, struct rlimit64 *l) { l->rlim_cur = l->rlim_max = RLIM64_INFINITY; return 0; }
"""


def check(ok, what):
    print(("✓ " if ok else "✗ ") + what)
    if not ok:
        sys.exit(1)


def within(seconds, cond):
    end = time.monotonic() + seconds
    while time.monotonic() < end:
        if cond():
            return True
        time.sleep(0.01)
    return cond()


def start(env=None):
    ours, theirs = socket.socketpair(socket.AF_UNIX, socket.SOCK_SEQPACKET)
    child = subprocess.Popen([BIN, "--gpu-hold"], stdin=theirs, stderr=subprocess.PIPE, env=env)
    theirs.close()
    return ours, child


def read(pid, name):
    with open(f"/proc/{pid}/{name}") as f:
        return f.read()


def main():
    sock, child = start()
    try:
        _, err = child.communicate(timeout=1)
    except subprocess.TimeoutExpired:
        child.kill()
        check(False, "không khoá được thì thoát")
    check(child.returncode == 1 and b"CAP_IPC_LOCK" in err, "không khoá được thì thoát")

    with tempfile.TemporaryDirectory() as tmp:
        lib = os.path.join(tmp, "shim.so")
        subprocess.run(["cc", "-shared", "-fPIC", "-x", "c", "-", "-o", lib], input=SHIM.encode(), check=True)
        env = dict(os.environ, LD_PRELOAD=lib)

        sock, child = start(env)
        try:
            named = within(1, lambda: read(child.pid, "comm") == "tre-gpu-hold\n")
            check(named, f"tên tiến trình là tre-gpu-hold (đang là {read(child.pid, 'comm').strip()})")
            fd = os.memfd_create("gpu-hold-check")
            os.ftruncate(fd, 8192)
            socket.send_fds(sock, [struct.pack("=BQ", 1, 7)], [fd])
            os.close(fd)
            held = lambda: "gpu-hold-check" in read(child.pid, "maps")
            check(within(1, held) and "VmLck:\t       8 kB" in read(child.pid, "status"), "giữ buffer gửi qua socket")
            sock.send(struct.pack("=BQ", 0, 7))
            check(within(1, lambda: not held()), "trả thì gỡ vùng map")
            sock.close()
            check(within(1, lambda: child.poll() is not None) and child.returncode == 0, "đóng socket thì thoát trong 1 giây")
        finally:
            child.kill()

        sock, child = start(env)
        check(within(1, lambda: read(child.pid, "comm") == "tre-gpu-hold\n"), "bản thứ hai chạy")
        child.send_signal(signal.SIGKILL)
        sock.settimeout(1)
        check(sock.recv(16) == b"", "bị giết thì đầu socket của compositor báo đóng")
        child.wait()


main()
