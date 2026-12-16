#!/usr/bin/env python3
# Chiếm RAM cho tools/stress.sh: giữ GB dữ liệu ngẫu nhiên (zram không nén được), đọc lại mỗi trang
# vài giây một lần để kernel coi là đang dùng; tự thả khi không còn tiến trình cargo nào.
# Dùng: tools/stress.sh -c "python3 -u tools/stress-hog.py 4"
import os, subprocess, sys, time

target = int(float(sys.argv[1]) * 1024**3)
step = 256 * 1024**2
chunks = []

def cargo_running():
    return subprocess.run(["pgrep", "-x", "cargo"], stdout=subprocess.DEVNULL).returncode == 0

time.sleep(60)  # để build vào guồng trước
while sum(map(len, chunks)) < target and cargo_running():
    chunks.append(bytearray(os.urandom(step)))
    print(f"{time.strftime('%T')} giữ {sum(map(len, chunks)) >> 20} MB", flush=True)
    time.sleep(5)
while cargo_running():
    for c in chunks:
        c[::4096]  # đọc một byte mỗi trang 4 KB
    time.sleep(5)
print(f"{time.strftime('%T')} build xong, thả RAM", flush=True)
