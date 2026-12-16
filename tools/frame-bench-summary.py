#!/usr/bin/env python3
"""frame-bench-summary.py THƯ_MỤC...: bảng tóm tắt `tre --stats` mà frame-bench.sh ghi (ba cửa sổ 10 s mỗi kịch bản)."""
import pathlib
import re
import sys

# Lý do trong dòng "lúc dựng:" (domain::stall::Wait::describe) → nhãn ngắn. Ghim framebuffer xét trước: nó hiện ở
# wchan, sau câu mô tả.
WAITS = (
    ('pin_ggtt', 'pin'),
    ('chờ tới lượt CPU (máy', 'chờ CPU'),
    ('đang chạy trên CPU', 'chạy CPU'),
    ('chạy code của compositor', 'code'),
    ('chạy trong kernel', 'kernel'),
    ('chờ khoá buffer GPU', 'khoá'),
    ('chờ GPU vẽ xong', 'GPU'),
    ('chờ đọc bộ nhớ từ swap', 'swap'),
    ('chờ màn hình nhận khung', 'màn hình'),
    ('chờ trong kernel', 'kernel khác'),
)


def outputs(t):
    """{tên màn hình: phần của nó} trong một lần `tre --stats`."""
    parts = re.split(r'^Màn hình (\S+) — .*$', t, flags=re.M)
    return dict(zip(parts[1::2], parts[2::2]))


def parse(t):
    r = {}
    m = re.search(r'khung đưa lên\s+(\d+)', t)
    r['frames'] = int(m.group(1)) if m else 0
    m = re.search(r'lỡ nhịp\s+(\d+)', t)
    r['miss'] = int(m.group(1)) if m else 0
    for key, label in (('render', 'dựng cảnh'), ('gpu', 'GPU xong sau'), ('gap', 'nhịp khung'), ('lat', r'đưa lên → hiện')):
        m = re.search(label + r'\s+p50\s+([\d.]+)\s+p95\s+([\d.]+)\s+p99\s+([\d.]+)\s+max\s+([\d.]+)', t)
        r[key] = tuple(map(float, m.groups())) if m else (0, 0, 0, 0)
    return r


def hitches(t, output):
    """Giật trong 10 s gần nhất trên màn hình `output`: khung cách / dựng / GPU (ms), lý do."""
    out = []
    lines = t.split('\n')
    for i, line in enumerate(lines):
        m = re.match(r'\s+([\d.]+) giây trước\s+(\S+): hai khung cách ([\d.]+) ms .*dựng cảnh ([\d.]+) ms.*GPU (?:([\d.]+) ms|-)', line)
        if not m or m.group(2) != output or float(m.group(1)) > 10.5:
            continue
        why = ''
        if i + 1 < len(lines) and 'lúc dựng:' in lines[i + 1]:
            w = lines[i + 1].split('lúc dựng:')[1].strip()
            why = ' ' + next((label for text, label in WAITS if text in w), w[:20])
        gpu = f"{float(m.group(5)):.0f}" if m.group(5) else '-'
        out.append(f"{float(m.group(3)):.0f}/{float(m.group(4)):.0f}/{gpu}{why}")
    return ', '.join(out) or '–'


for arg in sys.argv[1:]:
    d = pathlib.Path(arg)
    print(f'## {d.name}')
    print('| kịch bản | khung/10s | lỡ nhịp | dựng p99/max ms | GPU p95/max ms | nhịp p99/max ms | giật trong 10 s (khung cách / dựng / GPU, lý do) |')
    print('|---|---|---|---|---|---|---|')
    for s in ('idle', 'cpu', 'gpu', 'both'):
        for i in (1, 2, 3):
            f = d / f'{s}.{i}.txt'
            if not f.exists():
                continue
            text = f.read_text()
            outs = outputs(text)
            if not outs:
                print(f"| {s}.{i} | – | – | – | – | – | {text.strip().splitlines()[0] if text.strip() else 'trống'} |")
                continue
            # màn hình có vkcube: màn hình đưa lên nhiều khung nhất
            name, block = max(outs.items(), key=lambda kv: parse(kv[1])['frames'])
            r = parse(block)
            row = f"{s}.{i}" + (f" ({name})" if len(outs) > 1 else '')
            print(f"| {row} | {r['frames']} | {r['miss']} | {r['render'][2]:.2f} / {r['render'][3]:.2f} | {r['gpu'][1]:.2f} / {r['gpu'][3]:.2f} | {r['gap'][2]:.2f} / {r['gap'][3]:.2f} | {hitches(text, name)} |")
