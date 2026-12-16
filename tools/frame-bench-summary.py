#!/usr/bin/env python3
"""frame-bench-summary.py THƯ_MỤC...: bảng tóm tắt `tre --stats` mà frame-bench.sh ghi (ba cửa sổ 10 s mỗi kịch bản)."""
import re, sys, pathlib
def parse(t):
    r = {}
    m = re.search(r'khung đưa lên\s+(\d+)', t); r['frames'] = int(m.group(1)) if m else 0
    m = re.search(r'lỡ nhịp\s+(\d+)', t); r['miss'] = int(m.group(1)) if m else 0
    for key, label in (('render', 'dựng cảnh'), ('gpu', 'GPU xong sau'), ('gap', 'nhịp khung'), ('lat', r'đưa lên → hiện')):
        m = re.search(label + r'\s+p50\s+([\d.]+)\s+p95\s+([\d.]+)\s+p99\s+([\d.]+)\s+max\s+([\d.]+)', t)
        r[key] = tuple(map(float, m.groups())) if m else (0, 0, 0, 0)
    return r
def hitches(t):
    out = []; lines = t.split('\n')
    for i, l in enumerate(lines):
        m = re.match(r'\s+([\d.]+) giây trước\s+\S+: hai khung cách ([\d.]+) ms .*dựng cảnh ([\d.]+) ms.*GPU ([\d.]+) ms', l)
        if not m or float(m.group(1)) > 10.5: continue
        why = ''
        if i + 1 < len(lines) and 'lúc dựng:' in lines[i + 1]:
            w = lines[i + 1].split('lúc dựng:')[1]
            why = ' ' + ('CPU' if 'lượt CPU' in w else 'pin' if 'pin_ggtt' in w else 'swap' if 'swap' in w else 'khoá' if 'khoá' in w else w.strip()[:20])
        out.append(f"{float(m.group(2)):.0f}/{float(m.group(3)):.0f}/{float(m.group(4)):.0f}{why}")
    return ', '.join(out) or '–'
for arg in sys.argv[1:]:
    d = pathlib.Path(arg)
    print(f'## {d.name}')
    print('| kịch bản | khung/10s | lỡ nhịp | dựng p99/max ms | GPU p95/max ms | nhịp p99/max ms | giật trong 10 s (khung cách / dựng / GPU, lý do) |')
    print('|---|---|---|---|---|---|---|')
    for s in ('idle', 'cpu', 'gpu', 'both'):
        for i in (1, 2, 3):
            f = d / f'{s}.{i}.txt'
            if not f.exists(): continue
            r = parse(f.read_text())
            hit = hitches(f.read_text())
            print(f"| {s}.{i} | {r['frames']} | {r['miss']} | {r['render'][2]:.2f} / {r['render'][3]:.2f} | {r['gpu'][1]:.2f} / {r['gpu'][3]:.2f} | {r['gap'][2]:.2f} / {r['gap'][3]:.2f} | {hit} |")
