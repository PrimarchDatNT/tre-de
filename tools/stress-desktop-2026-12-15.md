# Ép tải trên desktop, 15/12/2026

Máy: i5-12400 (12 luồng), Intel UHD 730 (i915), 31 GB RAM, zram 31 GB (swappiness 150), không có swap trên
ổ; THP `defrag=defer+madvise` (mặc định CachyOS). Màn hình HDMI-A-1 3840×2400, 60 Hz. Bản 0.56.0 (`main`
79324b0, compositor khoá bộ nhớ bằng `mlockall`).

Lệnh, chạy qua `systemd-run --user --unit=tre-stress`:
`tools/stress.sh -n 1 -c "python3 -u hog.py 12" -c "cd ~/android.repo/roku-org-2 && $G" -c "cd ~/android.repo/roku-org-2-1183 && $G"`,
với `G='./gradlew assembleDebug --rerun-tasks --no-daemon -Pkotlin.compiler.execution.strategy=in-process'`.
`hog.py` (lưu ở `~/.cache/tre-stress/hog.py` trên máy này) giữ 12 GB, mỗi trang nửa ngẫu nhiên nửa số 0
(nén được như dữ liệu app thường), đọc lại mọi trang liên tục, tự thả khi hết cargo và Gradle. Mỗi đợt chạy
4–6 phút. Trong lúc chạy vẫn mở Telegram, YouTube trên Brave, Slack, claude-sessions.

## Tóm tắt

| Đợt | Giờ | Ghi trace | Áp lực RAM cao nhất | Áp lực CPU | RAM còn thấp nhất | Swap | Lâu nhất |
|---|---|---|---|---|---|---|---|
| 1 | 12:39 | không | 17% | 82% | 1,4 GB | 8,4 GB | 699 ms, chờ khoá buffer GPU |
| 2 | 12:45 | luồng chính của tre | 27% | 80% | 2,4 GB | 9,4 GB | 2067 ms, chờ khoá buffer GPU |
| 3 | 12:56 | + buffer có chia sẻ không | 31% | 80% | 1,1 GB | 17,2 GB | 246 ms, chờ bộ nén zram (lúc rảnh) |
| 4 | 13:07 | + app nào cùng dùng buffer | 38% | 84% | 1,8 GB | 18,8 GB | 322 ms, chờ bộ nén zram |
| 5 | 13:21 | + app nào giữ khoá | 19% | 80% | 1,1 GB | 17,3 GB | 421 ms, chờ khoá buffer GPU (Telegram) |

Dòng "Dựng cảnh lâu" lúc rảnh trong `session.log` không có giờ: xếp vào đợt theo thứ tự dòng và theo trace.

Kết luận:

- **Khoá bộ nhớ làm đúng việc của nó.** Trong 5 phút trace ở đợt 2, luồng chính chỉ đọc lại 14 trang bộ nhớ
  của chính nó từ swap.
- **Đứng hình còn lại đều do buffer GPU bị đẩy ra zram**, thứ khoá bộ nhớ không với tới (i915 nhả buffer GPU
  ra swap khi thiếu RAM). Có ba dạng:
  - *Chờ khoá buffer GPU mà app khác giữ* (`i915_gem_ww_ctx_backoff`): tới 2,1 s, nặng nhất. Đợt 5 đo được
    app giữ khoá: chủ yếu Telegram (20 trên 24 lần, 1711 trên 1852 ms), rồi claude-sessions. Trong lúc giữ khoá
    buffer, app đó đang ở giữa lệnh gửi GPU của nó và nạp lại buffer GPU của chính nó từ zram (lần 420 ms:
    419 ms nạp, 178 MB đọc từ zram); compositor cần khoá buffer cửa sổ của app để vẽ nên đứng chờ theo.
  - *Chạy trong kernel*: 43–452 ms, chính compositor nạp lại buffer GPU từ zram. Phần lớn là **buffer của
    app** gửi sang qua dmabuf (Slack, Telegram, Brave, claude-sessions), chỉ 13–22% thời gian là buffer riêng
    của compositor.
  - *Chờ bộ nén zram* (`zcomp_cstrm_get`): tới 322 ms. Đọc hay ghi zram đều cần một luồng nén của zram;
    compositor chờ tới lượt trong lúc các tiến trình khác cũng đang đọc ghi zram.

## Đợt 1: không trace (12:39)

Build xong sau 272–297 s. Bốn dòng trong `session.log`:

| Hai khung cách | Dựng cảnh | Lý do |
|---|---|---|
| 716,7 ms | 699 ms | chờ khoá buffer GPU (`i915_gem_ww_ctx_backoff`, 145/145 mẫu) |
| 66,7 ms | 51 ms | chạy trong kernel (10/10 mẫu) |
| (lúc rảnh) | 46 ms, 43 ms | chạy trong kernel |

Thêm trong `tre --stats`: 216 ms chờ bộ nén zram (`zcomp_cstrm_get`, 46/46 mẫu), dựng 206 ms.

## Đợt 2: trace luồng chính của tre (12:45)

Lần đứng lâu nhất cả ngày: hai khung cách 2083,6 ms (lỡ 124 nhịp), chờ khoá buffer GPU suốt 256/256 mẫu;
thêm 967 ms và 901 ms cùng lý do. Dạng chạy trong kernel: dựng cảnh 311 ms; lúc rảnh 298 ms và 452 ms.

`trace-cmd record -P <tid của tre>`, `-p function_graph -g __i915_gem_object_get_pages -g try_to_free_pages
--max-graph-depth 1`, sự kiện `vmscan:mm_vmscan_direct_reclaim_begin/end` và `block:block_bio_queue -T`
(mỗi lần đọc hay ghi zram kèm stack). Trong 5 phút:

| Luồng chính ở đâu | Số lần | Tổng | Lâu nhất |
|---|---|---|---|
| nạp trang cho buffer GPU (`__i915_gem_object_get_pages`) | 4860 | 1,9 s | 307 ms |
| tự dọn bộ nhớ (direct reclaim) | 122 | 346 ms | 19 ms |

Trong lúc nạp trang buffer GPU, luồng chính đọc 63 nghìn trang (246 MB) từ zram (`shmem_swap_alloc_folio`);
mỗi lần lâu là một buffer 18–55 MB. Các lần nạp lâu trùng đúng các dòng dựng cảnh lâu: dòng 452 ms ứng với
cụm nạp 450 ms (đọc 50 MB), dòng 298 ms với cụm 296 ms (51 MB). Ngoài lúc nạp buffer GPU chỉ có 14 trang
đọc từ swap.

## Đợt 3: buffer có chia sẻ không (12:56)

Probe `f:tregp/gp_in __i915_gem_object_get_pages size=obj->base.size:u64 dmabuf=obj->base.dma_buf:x64`
(và `%return`), chỉ luồng chính. Buffer có `dma_buf` là buffer được chia sẻ giữa các tiến trình, thường do
app vẽ bằng GPU rồi gửi sang compositor. Muốn đọc thẳng client tạo buffer (`obj->client->id`) thì kernel 7.3
không cho: probe báo không có trường đó.

Dòng trong `session.log` (lúc rảnh): 246 ms chờ bộ nén zram, 143,5 ms và 113,5 ms chạy trong kernel; dòng
113,5 ms trùng lần nạp một buffer chia sẻ 64 MiB mất 112,6 ms.

Compositor nạp lại từ zram 38 lần, tổng 480 ms, đọc 249 MB:
- buffer chia sẻ: 7 buffer, 419 ms (87%), 222 MB. Cỡ: 64 MiB ×2, 32,6 MiB, 35,5 MiB, 10 MiB ×3;
- buffer riêng của compositor: 31 lần, 61 ms, 27 MB (các vùng 2 MiB Mesa dùng nội bộ, một buffer 12 MiB).

## Đợt 4: app nào (13:07)

Ghi trên toàn hệ thống: `gp_in` thêm địa chỉ buffer (`obj=obj:x64`) cho mọi tiến trình, cùng
`i915:i915_vma_bind` và `i915:i915_gem_object_create`. Khi buffer bị đẩy ra zram, i915 gỡ nó khỏi vùng địa
chỉ GPU của mọi tiến trình. Lần sau app chủ dùng lại thì phải gắn lại (`i915_vma_bind`, cùng địa chỉ
buffer), nên ghép được buffer với app. Việc gắn hay chạy trong kworker; khi đó lấy app theo con trỏ `vm=`
(mỗi app một vùng địa chỉ GPU), con trỏ này cũng xuất hiện trong các lần gắn chạy ngay trong tiến trình đó.

Compositor nạp lại từ zram 64 lần, 559 ms, 297 MB. Mỗi buffer chia sẻ nạp lâu hơn 5 ms có đúng một tiến trình
khác cùng dùng:

| App | Buffer | Compositor chờ nạp | Đọc từ zram |
|---|---|---|---|
| Slack (tiến trình GPU) | 3 × 64 MiB (4096×4096×4) | 264 ms (86–90 ms mỗi lần) | 184 MB |
| riêng của compositor | vùng 2 MiB của Mesa, một buffer 12 MiB | 123 ms (lâu nhất 39 ms) | 37 MB |
| Telegram | 32,6 MiB (cửa sổ phóng to, 3840 điểm rộng) | 69 ms | 32 MB |
| Brave (tiến trình GPU) | 3 × 10 MiB | 68 ms | 27 MB |
| claude-sessions | 35,5 MiB | 33 ms | 16 MB |

Không app nào đặc biệt: app nào có cửa sổ được vẽ lại sau khi buffer của nó đã bị đẩy ra zram thì
compositor phải nạp lại buffer đó. Slack nặng nhất vì mỗi buffer của nó lớn.

## Đợt 5: app nào giữ khoá (13:21)

Ghi `sched_switch` và `sched_waking` của luồng chính tre, mỗi sự kiện kèm stack (trigger
`-R 'stacktrace if prev_pid == <tid>'` và `-R 'stacktrace if pid == <tid>'`), cùng `gp_in` / `gp_out` và các
lần đọc zram (`block:block_bio_queue` lọc `rwbs ~ "R*"`) của mọi tiến trình. Kẻ đánh thức tre sau một lần
ngủ chờ khoá là kẻ vừa nhả khoá; trong khoảng tre chờ, xem kẻ đó nạp buffer GPU và đọc zram bao nhiêu.

Lâu nhất trong `tre --stats`: dựng cảnh 420,6 ms và 419,9 ms, chờ khoá buffer GPU. Trong 5,5 phút, luồng
chính ngủ chờ khoá buffer GPU 24 lần, tổng 1852 ms:

| Kẻ nhả khoá | Số lần | Tổng tre chờ | Lâu nhất |
|---|---|---|---|
| Telegram (luồng chính) | 20 | 1711 ms | 420 ms (ba lần 418–420 ms) |
| claude-sessions | 3 | 141 ms | 131 ms |
| Brave (tiến trình GPU) | 1 | 0,2 ms | 0,2 ms |

Mọi lần chờ lâu cùng một dạng (lần 420 ms):

1. tre gửi lệnh vẽ (`i915_gem_do_execbuffer`), cần khoá buffer cửa sổ Telegram mà Telegram đang giữ, nên ngủ ở
   `__ww_mutex_lock ← i915_gem_ww_ctx_backoff`.
2. Luồng chính Telegram đang ở giữa lệnh gửi GPU của nó, đã khoá các buffer. Vẫn giữ khoá, nó nạp trang buffer
   GPU 14 lần, mất 419 ms trên 420 ms, đọc 45 nghìn trang (178 MB) từ zram; buffer lớn nhất 256 MiB.
3. Telegram nhả khoá ở `i915_gem_ww_ctx_fini ← i915_gem_do_execbuffer` và đánh thức tre.

Các lần 419 ms, 418 ms, 222 ms của Telegram và 131 ms của claude-sessions (nạp lại buffer 35,5 MiB của nó,
đọc 18,8 nghìn trang) đều như vậy. Các lần chờ 16–43 ms của Telegram có nạp trang nhưng không đọc zram.

Chuỗi nguyên nhân từ trace 14/12 (CLAUDE.md, "Giật cả màn hình do kernel") giờ đo được đủ: máy thiếu RAM thì
i915 đẩy buffer GPU của app ra zram; app gửi lệnh vẽ tiếp thì nạp lại chúng trong lúc giữ khoá; compositor cần
khoá buffer cửa sổ của app đó để vẽ màn hình nên đứng chờ theo, cả màn hình đứng.

## Còn để ngỏ

- **Buffer 256 MiB của Telegram:** chưa biết là gì; nó nằm trong mọi lệnh gửi GPU lâu của Telegram.
- **Ba buffer 64 MiB của Slack:** chưa ghi lúc đó cửa sổ Slack có đang hiện hay không.
- **Bộ nhớ GPU từng app qua fdinfo DRM:** trên kernel 7.3 với i915, `drm-resident-system0` báo 0 cả với cửa
  sổ đang hiện, nên không dùng được để xem app nào bị đẩy ra zram.
- **`stress.sh` chạy qua `systemd-run`:** journal chỉ giữ các dòng `echo`, mất các dòng báo cáo do `cat`,
  `grep`, `uniq` in ra; số liệu trên lấy từ thư mục log.
- **Giảm việc đẩy buffer GPU ra zram** (`vm.watermark_scale_factor`, THP defrag, swappiness): chưa thử.

Log ở `~/.cache/tre-stress/` trên máy này: các đợt `20261215-123904`, `20261215-124547`, `20261215-125624`,
`20261215-130747`, `20261215-132155`; trace và script ghi (`run.sh`, `root.sh` chạy bằng pkexec) cùng script
phân tích ở `trace-124510` (đợt 2), `owner-125556` (đợt 3), `app-130741` (đợt 4), `lock-132148` (đợt 5,
`lock.py`).
