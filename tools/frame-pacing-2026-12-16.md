# Giật khi máy thiếu RAM: 0.61 và chuyển app sang OpenGL, 16/12/2026 (bàn giao)

Máy như `stress-desktop-2026-12-15.md` (i5-12400, UHD 730, 31 GB RAM, zram 31 GB, HDMI 3840×2400 60 Hz). Tiếp
"Giật cả màn hình do kernel" trong `CLAUDE.md`: các bước dòng "Giật hình" có lý do (0.53), khoá bộ nhớ
(0.54), cửa sổ bị che vẽ thưa (0.58) đã xong.

## Tình trạng lúc bàn giao

| Việc | Commit | Đã cài | Đã chạy thật |
|---|---|---|---|
| 0.61.0: luồng chính, luồng input SCHED_RR; context GPU ưu tiên cao | 2dbf060 | có (gói 0.61.2) | **chưa** |
| 0.61.1: driver từ chối context ưu tiên cao thì chạy mức thường | de875ba | có | **chưa** |
| 0.61.2 (phiên khác): cửa sổ ẩn được báo vẽ mỗi giây | d8f1be9 | có | **chưa** |
| claude-sessions vẽ bằng OpenGL trên Linux | claude-sessions be78832, a94c269 | có (bản build là bản cài) | chưa (app cũ còn chạy) |
| tre-filemanager vẽ bằng OpenGL trên Linux | tre-filemanager 3d8cd03 | có (`~/.local/bin`) | chưa (cửa sổ cũ còn mở) |

Phiên TRE đang chạy lúc bàn giao bật từ 15:08, trước khi cài 0.61: mọi số đo dưới đây là của 0.60.x.

**Việc đầu tiên sau khi user đăng nhập lại** (Super+Shift+E):

```sh
ps -L -o tid,cls,rtprio,comm -p $(pgrep -x tre) | awk 'NR==1 || $2!="TS"'
#   phải có: luồng tre  RR 1, luồng tre:input  RR 2 (luồng Mesa, watchdog vẫn TS: SCHED_RESET_ON_FORK)
grep -E 'ưu tiên thời gian thực|mức ưu tiên thường|context GPU ưu tiên cao|EGL context created' ~/.local/state/tre/session.log
#   "Luồng chính chạy ưu tiên thời gian thực (SCHED_RR 1)."; nếu có "Không tạo được context GPU ưu tiên cao" thì
#   driver từ chối (thiếu CAP_SYS_NICE: getcap /usr/bin/tre phải ra cap_ipc_lock,cap_sys_nice=ep)
tools/frame-bench.sh ~/.cache/tre-stress/prio/after-0.61.2     # ~2,5 phút, mở vkcube trên màn hình
tools/frame-bench-summary.py ~/.cache/tre-stress/prio/base2-0.60.1 ~/.cache/tre-stress/prio/after-0.61.2
```

Kiểm thêm: ananicy (`/etc/ananicy.d/tre.rules`, tre là `LowLatency_RT`) không đặt lại lớp lập lịch của tre về TS
sau vài phút (chạy lại lệnh `ps` ở trên). Tắt cả hai cơ chế khi cần so: `TRE_NO_RT=1` trong môi trường của phiên.

## Phiên thật lúc làm (16/12, 15:07–17:30)

Swap zram đầy (31/31 GB), `jevk5-bench.service` (llama-server) chạy ~960% CPU. Từ lúc đăng nhập 15:07,
`session.log` có 51 dòng "Dựng cảnh lâu", ba dạng:

- **Nạp lại buffer GPU từ swap ở khung đầu sau lúc rảnh**: 30–216 ms, nhiều nhất.
- **Chờ tới lượt CPU**: 85–101 ms. llama-server ở `user@1000.service/app.slice`, tre ở `session-4.scope`: nice
  của ananicy (tre −12) chỉ so trong cùng cgroup, nên không giúp được.
- **Lật khung ghim framebuffer** (`i915_fb_pin_ggtt_pin`): 24–226 ms.

## Trace 5 phút (16:15–16:20)

Ghi bằng `tools/gpu-pin-trace.sh` (kprobe trên `__i915_gem_object_get_pages` và `i915_fb_pin_ggtt_pin`, cùng
`sched_switch`/`sched_waking` của luồng chính kèm stack). Kết quả ở `~/.cache/tre-stress/idle-161501/`; đọc lại
bằng `tools/gpu-pin-trace.py ~/.cache/tre-stress/idle-161501`:

- Luồng chính nạp lại 2058 buffer GPU, tổng 366 ms. Lâu nhất là các buffer 40 MiB (buffer chia theo cỡ của iris:
  của chính tre hay của app gửi sang) và 35,5 MiB (ảnh swapchain Vulkan 4K của app, bị ghim lên màn hình).
- Hai lần ghim lâu nhất, kèm app đánh thức tre (app vừa nhả khoá buffer):

  | Giờ trace | Ghim | Buffer | App giữ khoá | App đang làm gì lúc giữ khoá |
  |---|---|---|---|---|
  | 4069.758 | 239 ms | 35,5 MiB scanout | tre-filemanager | lệnh gửi GPU nạp lại khối 128 MiB + 2 ảnh swapchain 35,5 MiB, ~200 ms |
  | 4075.622 | 269 ms | 35,5 MiB scanout | claude-sessions | nạp lại 8 MiB + 2 ảnh swapchain 35,5 MiB, ~157 ms |

- Trong lúc tre nạp trang, llama-server chen ngang luồng chính (trạng thái R+, chờ tới lượt CPU).

**Gốc của dạng "chờ khoá":** driver Vulkan của Mesa trên i915 (anv) cho **mọi buffer app sở hữu** vào mỗi lần
gửi lệnh GPU và giữ khoá tất cả trong lúc gửi. App ngồi yên lâu thì buffer bị i915 đẩy ra zram, lần gửi kế tiếp
nạp lại hết trong khi giữ khoá; compositor cần đúng buffer cửa sổ của app (để ghim lên plane hay để vẽ) nên đứng
chờ theo. Driver GL (iris) chỉ cho vào lần gửi những buffer lệnh đó dùng. Lúc trace, các tiến trình dùng
`libvulkan_intel`: claude-sessions, tre-filemanager (eframe 0.37 mặc định wgpu), tiến trình GPU của Brave, Slack.

**Vì sao không làm luồng KMS / đưa khung lên riêng** (bước v2 cũ của kế hoạch): khung mới cần đúng buffer đang bị
khoá, nên luồng riêng cũng không đưa được khung mới lên trong lúc chờ; con trỏ đã chạy trên luồng input từ 0.57.
Sửa tận gốc ở phía compositor là không giữ buffer của app khi vẽ (chép sang buffer riêng trên luồng phụ: tốn chép
mỗi khung, việc lớn, chưa làm); phía app là cho app vẽ bằng GL (hướng 2 dưới đây).

## 0.61.0 / 0.61.1: compositor đi trước app khi máy bận

- `backend/udev/realtime.rs`: luồng chính SCHED_RR 1, luồng `tre:input` SCHED_RR 2, cả hai với
  `SCHED_RESET_ON_FORK` (luồng và tiến trình tạo sau, kể cả app mở từ launcher, về TS). Cần `CAP_SYS_NICE`
  (PKGBUILD: `setcap cap_ipc_lock,cap_sys_nice+ep`); máy này còn có RLIMIT_RTPRIO 99 qua nhóm audio nên RR chạy
  được cả khi thiếu setcap. Thất bại thì ghi log, phiên vẫn chạy.
- Context EGL ưu tiên cao (`EGLContext::new_with_priority(High)`): i915 cho phép mức trên mặc định chỉ khi có
  `CAP_SYS_NICE`. 0.61.1: driver từ chối thì tạo context thường (trước đó `?` làm TRE không khởi động được).
- Không bỏ `CAP_SYS_NICE` sau khi dùng (review gợi ý): capability nằm riêng ở từng luồng, các luồng Mesa và watchdog
  tạo trước đó vẫn giữ nó.

**Baseline 0.60.1** (`tools/frame-bench.sh`, kết quả ở `~/.cache/tre-stress/prio/base2-0.60.1/`, ba cửa sổ 10 s
mỗi kịch bản, vkcube 960×720 trên màn 60 Hz):

| Kịch bản | Khung / 10 s | Lỡ nhịp / 10 s | Ghi chú |
|---|---|---|---|
| idle | 132–309 | 0–19 | một cửa sổ có giật ghim/swap tới 212 ms (lúc cửa sổ vkcube vừa mở) |
| cpu (12 vòng lặp bận) | 599–600 | 0–1 | chờ CPU không còn lộ ra khi vkcube có CPUWeight cao |
| gpu (gpuhog ~21 ms/lệnh vẽ) | 523–599 | 2–77 | phần GPU của TRE xong sau 16–21 ms (GPU p95 14,7–19,4 ms): xếp hàng sau gpuhog |
| both | 133–599 | 0–5 | một lần dựng 376 ms (swap) |

Kỳ vọng sau 0.61, **chưa đo**: kịch bản gpu ít lỡ nhịp hơn (lệnh vẽ của TRE được chen trước lệnh của gpuhog), các lần
"chờ tới lượt CPU" 85–101 ms trên phiên thật biến mất. Lỡ nhịp do nạp lại từ swap thì 0.61 không chữa.

## Hướng 2: app của user vẽ bằng OpenGL

claude-sessions và tre-filemanager (egui, eframe 0.37) bật feature `glow` riêng cho Linux
(`[target.'cfg(target_os = "linux")'.dependencies]`), chọn `Renderer::Glow`; macOS giữ wgpu. Đặt `WGPU_BACKEND`
thì về wgpu như cũ. claude-sessions có đường lùi: GL chỉ có phần mềm (llvmpipe, softpipe: kiểm `GL_RENDERER` lúc tạo
app, vì `HardwareAcceleration::Required` của glutin không loại được llvmpipe) thì dùng wgpu (Vulkan, rồi GL của nó).

So A/B (`~/.cache/tre-stress/glow/`: `ab.sh` chạy xen kẽ mỗi renderer 3 lần ở chế độ chụp màn hình, 4K, tỉ lệ
2,25; `measure.py` đọc RSS, DRM fdinfo; trung vị):

| | claude-sessions glow / Vulkan | tre-filemanager glow / Vulkan |
|---|---|---|
| CPU | 0,24 / 0,29 s | 0,65 / 0,67 s |
| RSS đỉnh | 157 / 118 MB | 158 / 118 MB (driver GL nạp LLVM) |
| Bộ nhớ GPU (RAM hệ thống) | 133 / 254 MB | 177 / 429 MB |
| Thời gian GPU | 262 / 329 ms | 814 / 708 ms (dao động 369–821 / 455–1022, không phân hơn kém) |
| Ảnh | ngoài chữ số đổi theo thời gian (RAM, CPU) chỉ lệch làm tròn | lệch ≤ 2 bậc màu, một điểm 3–4 bậc (làm tròn khử răng cưa) |

Đây mới là giả thuyết cho chuyện giật: sau khi hai app chạy bản mới (user tự mở lại), ghi trace bằng
`tools/gpu-pin-trace.sh` lúc máy thiếu RAM và xem các lần ghim lâu còn do claude-sessions hay tre-filemanager đánh
thức không. Còn Brave (tiến trình GPU) và Slack (Electron) dùng Vulkan, chưa đụng tới: xem cờ của chúng trước,
`~/.config/brave-flags.conf` hiện không bật Vulkan.

## Lỡ nhịp vì chờ GPU khi máy rảnh (17/12)

Phiên 0.61.2 (đăng nhập 08:07), màn "mini" 3840×2400 60 Hz qua HDMI, không thiếu RAM. Đã kiểm: luồng
chính `RR 1`, `tre:input` `RR 2`, context GPU `priority=Some(High)` (dòng "EGL context created" của Smithay).
Từ 08:07 không có dòng "Dựng cảnh lâu" nào.

- **Hiện tượng:** 09:40–09:44 có 20 lần lỡ 1 nhịp lúc đang vẽ liên tục. Mỗi lần dựng cảnh chỉ 0,2–1,8 ms nhưng
  GPU xong sau 5,6–9 ms; bình thường GPU xong ngay (p50 0, p99 0,2 ms). Ở 60 Hz compositor đợi 10 ms sau vblank
  (`MAX_DELAY` 0,6 trong `domain/pacing.rs`), nên chỉ còn 6,7 ms cho dựng cảnh và GPU. Các lần lỡ đi thành cụm,
  cách nhau 0,5–17 s; đỉnh GPU giảm một nửa mỗi giây (`HALF_LIFE`), nên lần sau đã quên lần trước.
- **Đo bằng tải GPU có kiểm soát** (`gpuhog`, mỗi lệnh vẽ một tam giác lớn): lệnh vẽ của compositor **không chen
  được vào giữa một lệnh vẽ của app**. Context ưu tiên cao chỉ cho nó đi trước các lệnh còn xếp hàng. Gen12 chỉ
  dừng lệnh 3D ở ranh giới lệnh vẽ (object-level preemption).

  | Tải (khung của tre có 9 phần tử, ~10 khung/giây) | GPU của tre p50 / max | Khung lỡ vblank |
  |---|---|---|
  | không | 1,6 / 3,4 ms | 0–6% (phần lớn ngay sau một pha có tải) |
  | lệnh vẽ 2,6 ms liên tục (lúc đó khung chỉ 3 phần tử) | 0 / 0 ms | 0% |
  | lệnh vẽ 8,2 ms liên tục | 5,9 / 10,9 ms | 22% |
  | lệnh vẽ 21,8 ms liên tục | 20,3 / 23,9 ms | 72% |

  Khung 3 phần tử (cửa sổ đặt lên mặt phẳng phủ) gần như không cần GPU ghép nên không phải chờ.
- **Chưa tái hiện được cảnh thật:** hai lần đo sau đó, tổng 340 s, kể cả lúc phiên này đang chạy lệnh làm
  claude-sessions vẽ lại, không có lần lỡ nào do GPU (GPU max 4,5 ms). Lệnh vẽ ngắt quãng 5–10 ms mỗi 0,3–2,5 s cùng
  khung 60 hình/giây (`tick`) cũng không gây lỡ: 0/5397 khung. claude-sessions là app dùng GPU nhiều nhất lúc rảnh
  (~7 ms GPU trong mỗi 17 ms ở 4K), nhưng chưa có số đo nào cho thấy chính nó gây các lần lỡ.
- **Đã sửa (0.62.2, `domain/pacing.rs`):** ngoài đỉnh GPU giảm dần như cũ, chừa thêm cho lần GPU lâu nhất trong 10 s vừa qua (`GPU_HOLD`), tính tới 10 ms (`GPU_HOLD_MAX`). Sau một khung GPU
  chậm, 60 Hz vẽ sớm hơn 3–5 ms trong 10 s đó (trễ thêm chừng đó); lúc thường không đổi gì, vì GPU lâu nhất đo được
  khi rảnh là 4,5 ms, chưa đủ để kéo thời điểm vẽ khỏi mức 10 ms. Với 20 lần lỡ ở trên, giữ 10 s thì 12 lần đã có
  chỗ chừa (giữ 20 s: 17 lần), đếm theo khoảng cách tới lần lỡ trước. Chưa đo trước/sau được vì chưa tái hiện được
  cảnh thật: sau khi đăng nhập lại, xem `tre --stats` mục "Giật gần đây" còn dòng "GPU 5–9 ms" đi thành cụm không.
- **Công cụ, dữ liệu:** `~/.cache/tre-stress/gpu-wait-2026-12-17/`.
  - `sample.py OUT SECS`: lấy mẫu tần số GPU và `drm-engine-render` của từng app ~280 lần/giây; mỗi 2 s lấy 256
    khung gần nhất của tre qua IPC (`{"cmd":"stats","frames":256}`: thời điểm, GPU, số phần tử, độ trễ từng khung).
    Đọc kết quả bằng `analyze.py`, `late.py`, `late2.py`.
  - `tick.c`: một bề mặt layer-shell 4×4 gần như trong suốt, commit mỗi frame callback, để compositor ghép một
    khung mỗi vblank mà không mở cửa sổ nào.
  - `burst.c`: `gpuhog` có thêm thời gian nghỉ ngẫu nhiên giữa hai lệnh vẽ. `exp.sh`, `exp2.sh` là hai kịch bản.
  - Dựng trong thư mục đó: `wayland-scanner` cho `layer.c`/`xdg.c` đã có sẵn; tiếp theo
    `cc -O2 -o tick tick.c layer.c xdg.c $(pkg-config --cflags --libs wayland-client)`,
    `cc -O2 -o burst burst.c -lEGL -lGLESv2` và `cc -O2 -o gpuhog …/tools/gpuhog.c -lEGL -lGLESv2`.

- **Đo lại 22/12 (0.64.10, 300 s, 6818 khung, có xung GPU mỗi 2 ms):** 4 lần lỡ, cả 4 do GPU. Không phải do xung thấp:
  khung GPU quá 4 ms có cả lúc GPU ở 1450 MHz. Tuỳ app: claude-sessions 96% và Slack 100% số khung không cần GPU ghép
  (mặt phẳng phủ); Brave 6%, Telegram 2%, và 1/3 số khung của Telegram mất hơn 4 ms GPU. Brave, Telegram chừa ~10 px
  quanh cửa sổ dù đã được báo sát cạnh (Brave: `set_window_geometry(10, 10, 1280, 766)`), chỗ đó đè lên thanh bar nên
  Smithay không cho lên mặt phẳng phủ. **0.64.11 cắt phần đó** (`render/elements.rs`, `flush`). Dữ liệu và script:
  `~/.cache/tre-stress/gpu-miss-2026-12-22/` (`run.py GIÂY TÊN`, `an.py TÊN`).

## Còn mở

0. Lỡ nhịp vì chờ GPU (mục trên): kiểm 0.64.11 trên phiên thật (khung của Brave, Telegram không cần GPU ghép là được).
   Khung vẫn phải ghép (menu mở đè lên cửa sổ, viền ô đang chọn ở Desktop 2) thì vẫn có thể chờ GPU.
1. Kiểm 0.61.x trên phiên thật (lệnh ở đầu file), so với baseline.
2. Trace lại sau khi hai app chạy bản OpenGL.
3. Compositor không giữ buffer của app khi vẽ (chép trên luồng phụ), nếu 1–2 cho thấy còn chờ khoá nhiều.
4. Cảnh báo RAM cạn trên bar (bước 3 của kế hoạch cũ): chưa làm.
