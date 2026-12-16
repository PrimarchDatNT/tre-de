#!/usr/bin/env python3
"""gpu-pin-trace.py THƯ_MỤC [NGƯỠNG_MS]: đọc trace của gpu-pin-trace.sh, in

- luồng chính của tre nạp lại bao nhiêu buffer GPU từ swap (`__i915_gem_object_get_pages`), theo loại buffer:
  scanout (từng được ghim lên màn hình), shared (của app, gửi sang qua dmabuf), private (của riêng tre);
- những lần lật khung ghim framebuffer (`i915_fb_pin_ggtt_pin`) hay nạp lại lâu hơn NGƯỠNG_MS (mặc định 20), kèm
  tiến trình đã đánh thức tre trong lúc đó: tre ngủ chờ khoá buffer, kẻ đánh thức là kẻ vừa nhả khoá.
"""
import collections
import pathlib
import re
import subprocess
import sys

d = pathlib.Path(sys.argv[1])
limit = float(sys.argv[2]) if len(sys.argv) > 2 else 20.0
tid = (d / 'tre-tid.txt').read_text().split()[0]
# read line by line: a 5-minute trace reports ~220 MB of text, and this runs when RAM is short
report = subprocess.Popen(['trace-cmd', 'report', '-i', str(d / 'trace.dat')], stdout=subprocess.PIPE, text=True)

probe = re.compile(r'^\s*(.+)-(\d+)\s+\[\d+\]\s+\S+\s+([\d.]+): (gp_in|gp_out|pin_in|pin_out):\s+\(\S+(?: <- \S+)?\)\s*(.*)$')
waking = re.compile(r'^\s*(.+)-(\d+)\s+\[\d+\]\s+\S+\s+([\d.]+): sched_waking:\s+comm=\S+ pid=(\d+)')
open_calls = collections.defaultdict(list)
calls = []  # (kind, comm, tid, start, ms, args)
wakers = []  # (ts, comm, tid) of whoever woke tre's main thread
for line in report.stdout:
    if m := waking.match(line):
        if m.group(4) == tid:
            wakers.append((float(m.group(3)), m.group(1).strip(), m.group(2)))
        continue
    m = probe.match(line)
    if not m:
        continue
    comm, t, ts, kind, rest = m.group(1).strip(), m.group(2), float(m.group(3)), m.group(4), m.group(5)
    key = (t, kind.split('_')[0])
    if kind.endswith('_in'):
        open_calls[key].append((ts, dict(x.split('=', 1) for x in rest.split())))
    elif open_calls[key]:
        start, args = open_calls[key].pop()
        calls.append((key[1], comm, t, start, (ts - start) * 1000, args))
if report.wait():
    sys.exit(f"trace-cmd report lỗi {report.returncode}")

pinned = {c[5]['obj'] for c in calls if c[0] == 'pin'}
mine = [c for c in calls if c[2] == tid]


def kind_of(args):
    return 'scanout' if args['obj'] in pinned else 'shared' if args.get('dmabuf', '0x0') != '0x0' else 'private'


gp = [c for c in mine if c[0] == 'gp']
print(f"luồng chính của tre (tid {tid}): nạp lại {len(gp)} buffer GPU, tổng {sum(c[4] for c in gp):.0f} ms")
by = collections.defaultdict(lambda: [0, 0.0])
for c in gp:
    k = (kind_of(c[5]), round(int(c[5]['size']) / 2**20, 2))
    by[k][0] += 1
    by[k][1] += c[4]
for (kind, mib), (n, ms) in sorted(by.items(), key=lambda kv: -kv[1][1])[:10]:
    print(f"  {kind:8} {mib:8.2f} MiB  {n:5} lần  {ms:7.1f} ms")
pins = [c for c in mine if c[0] == 'pin']
print(f"lật khung ghim framebuffer {len(pins)} lần, {len({c[5]['obj'] for c in pins})} buffer khác nhau")
print(f"\nlâu hơn {limit:g} ms (giờ trace, việc, ms, buffer, ai đánh thức tre trong lúc đó):")
for kind, _, _, start, ms, args in sorted(mine, key=lambda c: c[3]):
    if ms <= limit:
        continue
    end = start + ms / 1000
    woke = [f"{comm}-{t}" for ts, comm, t in wakers if start <= ts <= end]
    what = 'ghim' if kind == 'pin' else 'nạp lại'
    size = int(args['size']) / 2**20
    print(f"  {start:.3f} {what:7} {ms:6.1f} ms  {size:6.2f} MiB {kind_of(args):8} {', '.join(woke[-3:]) or '–'}")
