#!/usr/bin/env python3
"""Mỗi 20 ms ghi trạng thái, wchan và majflt của mọi luồng các tiến trình đã cho, chỉ khi đổi; chạy 900 s.

Dùng: ks-sampler.py OUT.tsv TÊN=PID... (ví dụ ksecretd=1449 broker=1473 probe=1500)
Cột: giờ, tên, tid, trạng thái (R/S/D), wchan, majflt. Dùng cùng secret-probe.py để biết kho khoá
chậm vì chờ gì (D folio_wait_bit_common / blk_mq_get_tag = đang đọc lại trang từ ổ).
"""
import os, sys, time
pids = {n: p for n, p in (a.split("=") for a in sys.argv[2:])}
out = open(sys.argv[1], "a"); last = {}
end = time.time() + 900
while time.time() < end:
    now = time.strftime("%H:%M:%S") + f".{int(time.time()*1000)%1000:03d}"
    for name, pid in pids.items():
        try:
            tids = os.listdir(f"/proc/{pid}/task")
        except OSError:
            continue
        for tid in tids:
            try:
                st = open(f"/proc/{pid}/task/{tid}/stat").read().rsplit(") ", 1)[1].split()
                wc = open(f"/proc/{pid}/task/{tid}/wchan").read()
            except OSError:
                continue
            key = (name, tid); val = (st[0], wc)
            if last.get(key) != val:
                out.write(f"{now}\t{name}\t{tid}\t{st[0]}\t{wc}\tmajflt={st[9]}\n"); last[key] = val
    out.flush(); time.sleep(0.02)
