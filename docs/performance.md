# Hiệu năng

[← README](../README.md)

TRE được giữ mượt cả khi máy bận hay hết RAM. Trang này nói cách làm, cách đo, và số đo.

## Đo hiệu năng

Compositor luôn ghi số liệu khung hình ~20 giây gần nhất (bộ đệm vòng cấp sẵn, mỗi khung tốn ~90 ns, không ghi
file) và đếm số lần mỗi app vẽ; chỉ tính khi hỏi:

```sh
tre --stats              # 10 giây gần nhất: khung/giây, lỡ nhịp, thời gian dựng cảnh (phần chép ảnh
                         # của app lên GPU, MB/giây), GPU xong sau CPU bao lâu, độ trễ, direct
                         # scanout, con trỏ phần cứng, app vẽ nhiều nhất, các lần giật
tre --stats --watch      # cập nhật mỗi giây (số liệu của giây vừa qua)
tre --stats --frames 50  # kèm 50 khung gần nhất
tre --stats --json       # dữ liệu thô
```

Thấy giật thì chạy ngay: số liệu của lúc giật vẫn còn. Giật nặng (lỡ từ 2 nhịp khi đang vẽ liên tục) còn được
ghi một dòng vào session.log (tối đa một dòng mỗi 5 giây). "Lỡ nhịp" chỉ tính khi compositor còn thời gian:
thay đổi tới khi chỉ còn dưới 2 ms tới lần làm mới kế tiếp (app gửi khung muộn) thì không khung nào kịp, không
tính.

### Lý do của một lần giật

Lần vẽ nào kéo dài quá 10 ms thì một luồng canh đọc vài ms một lần luồng chính đang chờ gì (trạng thái và
`wchan` trong `/proc`) và áp lực RAM của máy (`/proc/pressure/memory`), nên dòng giật (cả trong `tre --stats`)
ghi kèm lý do, ví dụ "lúc dựng: chờ khoá buffer GPU mà app khác đang giữ (i915_gem_ww_ctx_backoff, 40/42 mẫu),
áp lực RAM 35%". Các loại: chờ khoá buffer GPU, chờ GPU, chờ đọc bộ nhớ từ swap hay ổ đĩa, chờ màn hình nhận
khung, chỗ khác trong kernel; luồng đang chạy thì tách theo bộ đếm thời gian của nó (`stat`, `schedstat`):
chạy code của compositor, chờ tới lượt CPU, chạy trong kernel, hay nạp lại bộ nhớ từ swap (zram giải nén ngay
trong luồng nên luồng vẫn "đang chạy"). Lần kẹt của một màn hình làm màn hình khác hiện muộn thì dòng giật của
màn hình kia mang lý do đó. Lần vẽ kẹt từ 2 chu kỳ trở lên lúc máy đang rảnh (như lần bấm chuột đầu tiên)
không tính là lỡ nhịp nhưng vẫn ghi một dòng "Dựng cảnh lâu" kèm lý do. Không cần root hay công cụ ngoài; chỉ
backend phần cứng có. Thử trên máy thật bằng `tools/stress.sh` (ép CPU, RAM bằng build thật, xem
[tools/README.md](../tools/README.md)).

## Nhịp vẽ

![Đường đi của một khung hình](images/frame.svg)

Còn thay đổi chưa vẽ lúc màn hình vừa làm mới thì compositor đợi một lúc rồi mới vẽ khung kế tiếp (để app kịp
gửi khung mới), nhưng luôn chừa ít nhất 6 ms trước lần làm mới sau, nhiều hơn nếu gần đây có lần dựng cảnh lâu
hay GPU vẽ lâu (lần dựng lâu nhất cộng lần GPU lâu nhất sau khi CPU xong cộng 1 ms, giảm một nửa mỗi giây; GPU
đo bằng fence của khung; driver không xuất được fence thì Smithay chờ GPU xong ngay trong lần dựng cảnh, nên
phần GPU đã nằm trong thời gian dựng; chưa đo khung nào thì chừa 3 ms): 60 Hz đợi 10 ms như trước, 100 Hz đợi
4 ms, 144 Hz gần như vẽ ngay.

App vẽ bằng CPU (Telegram, Konsole và app Qt Widgets, app GTK3) gửi ảnh trong bộ nhớ thường: compositor chép
phần đã đổi lên GPU đầu lần vẽ, một lần cho mọi lần app gửi từ lần vẽ trước, phần trùng nhau chỉ chép một lần
(Telegram mở chat có emoji động gửi ~90 lần/giây, không theo nhịp màn hình; trước đây lần nào cũng chép, có
lần chép không bao giờ được hiện), và thời gian chép tính vào thời gian dựng cảnh. Cửa sổ ở desktop khác không
chép tới khi hiện.

Ảnh đầu tiên của một bảng hay cửa sổ lớn vừa mở (bảng gộp ở màn 4K: 14 MB, 3–9 ms) thì chép trong lúc chờ
vblank rồi vẽ ngay sau đó; bảng tới lúc màn hình đang chuyển động mà không kịp thì khung đó ra đúng nhịp không
có nó, bảng hiện ở khung sau.

Cảnh y hệt khung đang hiện (app chỉ gửi tin không đổi gì trên màn hình, như trả lời frame callback) thì không
vẽ lại: trước đây mỗi khung video bị đưa lên hai lần (video 24 khung/giây thành 48 lần/giây). Sau một lần xét
cảnh không có gì đổi, compositor nghỉ tới lần làm mới kế tiếp rồi mới báo app vẽ tiếp, để app vẽ mà không đổi
gì trên màn hình (cửa sổ bị che) không làm nó xét cảnh liên tục; app gửi khung mới, hay có phím, chuột trong
lúc nghỉ thì vẽ ngay, trừ khi các lần xét trong nhịp đó đã tốn 1 ms (0.64.10; trước đó khung mới phải chờ trọn
một chu kỳ, 38–49% số khung hiện trễ một nhịp khi Brave vẽ liên tục).

Compositor báo cho từng app định dạng ảnh nào màn hình hiện thẳng được (linux-dmabuf feedback, khi phần tử của
app được hoặc suýt được đưa thẳng lên màn hình): video, game toàn màn hình đổi sang định dạng đó và lên thẳng
màn hình (direct scanout), không qua bước dựng cảnh. Bảng hay thông báo mở đè lên chưa quá 30 giây thì app vẫn
giữ định dạng đó (0.68.1; trước đó mỗi lần mở, đóng là app phải cấp phát lại bộ đệm ảnh, khựng vài khung).

App gửi buffer GPU mà GPU chưa vẽ xong thì compositor chưa nhận khung đó, chờ vẽ xong mới nhận (như anvil,
niri): app vẽ chậm chỉ làm khung của chính nó hiện trễ một nhịp, con trỏ và cửa sổ khác vẫn đúng nhịp.

Cửa sổ không đè lên gì (thanh bar, cửa sổ khác) thì card màn hình đọc thẳng ảnh của app (mặt phẳng phủ), GPU
không phải ghép. Brave, Telegram được báo là đang sát cạnh vẫn chừa ~10 px trong suốt quanh cửa sổ cho bóng
đổ, chỗ đó đè lên bar nên trước 0.64.11 khung nào của chúng cũng phải ghép bằng GPU, có lúc chờ lệnh vẽ của
app và lỡ nhịp; giờ compositor cắt phần thừa đó của cửa sổ sát cạnh, phóng to hay toàn màn hình.

## TRE Performance (tre-perf)

Xem số liệu đó dạng biểu đồ, theo thời gian thật. Cửa sổ nổi như tre-taskman (hộp công cụ kiểu JetBrains
Toolbox): nổi trên mọi desktop, không theo luật xếp ô, mở trên màn hình có con trỏ, mở nhỏ
(680×520, cũng là cỡ nhỏ nhất); kéo mép hay phóng to để đổi cỡ tới cả màn hình. Lúc nhỏ có dòng tóm tắt,
*Frame interval*, *System* và bốn dòng app; cao hơn thì lần lượt thêm *Render and present*, *Frames per
second*, rồi thêm dòng app; rộng hơn thì dòng tóm tắt thêm upload, GPU, con trỏ phần cứng.

- *Frame interval*: mỗi khung là một cột phủ đúng khoảng thời gian từ khung trước tới nó, cao bằng
  khoảng cách đó; xanh là đúng nhịp, đỏ là lỡ nhịp (khối đỏ rộng, cao gấp đôi), vạch xám thấp là khung
  vẽ sau lúc rảnh hoặc thay đổi tới quá muộn (máy chỉ vẽ khi có thay đổi, không tính là giật). Vạch
  ngang ở 1 và 2 chu kỳ màn hình.
- *Render and present*: CPU dựng cảnh (cột xanh dương; phần chép ảnh của app lên GPU màu cam ở chân
  cột), GPU vẽ xong sau đó bao lâu (nối trên cột, xanh sẫm) và từ lúc đưa khung lên tới lúc màn hình
  hiện (chấm vàng). *Frames per second*: số khung mỗi giây.
- *System*: cả máy, bốn dòng 0–100% cùng trục thời gian, bên trái là số mới nhất. **CPU**: bận (xanh
  dương) và chờ đĩa (iowait, cam) của cả máy, chấm trắng là lõi bận nhất (một luồng chạy hết một lõi
  thì cả máy vẫn có thể chỉ vài phần trăm). **Memory**: RAM đang dùng (tổng trừ `MemAvailable`), vạch
  đỏ ở đáy là phần trăm thời gian có tác vụ phải chờ RAM (PSI của kernel). **Disk**: phần trăm thời gian
  ổ bận nhất có việc, bên trái là tốc độ đọc / ghi của mọi ổ thật (không tính zram, loop). **GPU**:
  i915 là phần trăm thời gian GPU thức (không ngủ sâu RC6) kèm tần số, amdgpu là `gpu_busy_percent`;
  driver khác (NVIDIA…) chưa có dòng GPU. Rê chuột lên các dòng này: dòng dưới cùng hiện đủ số lúc đó
  (cả swap đọc / ghi). Các số này đọc từ /proc, /sys ngay sau mỗi lần hỏi compositor (~0,05 ms mỗi
  lần), nên chỉ có từ lúc mở `tre-perf` (khung hình thì compositor giữ sẵn ~30 giây).
- *Apps drawing*: mỗi app (cửa sổ) một dòng, mỗi lần app vẽ (commit) một vạch, thẳng hàng với biểu đồ
  phía trên: nhìn là biết lần giật nào trùng với lúc app nào vẽ. Bên phải là số lần vẽ mỗi giây.
- Rê chuột lên biểu đồ: dòng dưới cùng hiện chi tiết khung gần nhất (lúc nào, cách khung trước, lỡ mấy
  nhịp, CPU, chép bao nhiêu ảnh trong bao lâu, GPU, lúc hiện, số phần tử, con trỏ phần cứng / direct scanout, app nào vẽ ngay trước nó).
- Chọn màn hình (nút tên màn hình), khoảng 10 / 30 giây (hoặc phím `1` / `3`), `Space` tạm dừng để soi
  một lần giật, `Ctrl+S` / Save lưu 60 giây gần nhất ra `~/.local/state/tre/perf/trace-<giờ>.json` (định dạng trả lời
  của lệnh `trace`, thêm mảng `system` cho số liệu máy).
- `tre-perf --record giat.png` (hoặc `.json`): không mở cửa sổ, lấy ~30 giây gần nhất của phiên đang
  chạy rồi vẽ ra ảnh / lưu tệp, tiện gửi kèm khi báo lỗi.
- Tải giả của một app vẽ bằng CPU, để đo mà không cần màn hình lớn:
  `cargo run --release -p perf --example shm_load -- --scale 2 --rate 90 --damage full|row|emoji`
  (`--scale 2` trên màn 1080p cho ảnh cỡ 4K).

Cửa sổ chỉ vẽ lại khi có dữ liệu mới (4 lần mỗi giây; số liệu máy đi chung tin với khung hình nên không thêm
lần vẽ) hay khi rê chuột, và chờ compositor hiện xong ảnh trước mới vẽ tiếp (bị che, ở desktop khác hay đang
tạm dừng thì không vẽ). Mỗi lần vẽ cả cửa sổ cỡ 1100×880 tốn ~4,6 ms ở tỉ lệ 1, ~21 ms ở tỉ lệ 2,25 (i5-12400,
p50), nên gần như không làm lệch số liệu đang đo; chính nó cũng hiện trong danh sách app vẽ (`tre-perf`).
Compositor trả lệnh `trace` mỗi lần tối đa 256 khung và 512 lần commit (app hỏi tiếp nếu còn), để lúc mở app
vòng lặp của compositor không phải ghi một khối dữ liệu lớn.

![tre-perf với dữ liệu mẫu](images/perf.png)

## Khi máy bận hay thiếu RAM

### Compositor giữ bộ nhớ của nó trong RAM

Dùng `mlockall` (`crates/platform/src/memlock.rs`): máy thiếu RAM thì kernel không đẩy code, thư viện đồ hoạ hay
dữ liệu của compositor ra swap / khỏi bộ nhớ đệm, nên màn hình không đứng vài giây chờ đọc lại từ ổ (đo trên
HP có ổ HDD lúc build Rust và RAM còn 0,4 GB). Gói đặt quyền `cap_ipc_lock` cho `/usr/bin/tre` (`getcap
/usr/bin/tre` để xem); thiếu quyền thì log phiên ghi một dòng và compositor chạy như cũ. `TRE_NO_MLOCK=1` để
tắt. Thanh bar cũng vậy (0.70.0): RAM và swap cùng hết thì bấm Super vẫn hiện bảng, không phải chờ nạp lại từ
swap. Ảnh biểu tượng menu được đọc ở luồng nền rồi giữ trong bộ nhớ của bar, lúc vẽ không mở file nào.

`mlockall` chỉ khoá trang đã dùng tới, nên code chạy lần đầu (lệnh IPC hay bảng mở lần đầu) vẫn phải đọc từ ổ.
Từ 0.71.3 compositor và thanh bar nạp sẵn cả file chương trình cùng các thư viện nhỏ (mỗi file không quá 4 MB)
trên một luồng nền ưu tiên thấp, ngay khi mở (`platform::memlock::preload`). Driver đồ hoạ và LLVM (50–150 MB,
phần lớn là code cho GPU khác) vẫn khoá theo trang dùng tới. Trên HP: nạp 38 MB trong khoảng 1 giây, RAM bị giữ
thêm khoảng 14 MB vì phần lớn thư viện vốn đã nằm sẵn trong RAM. `TRE_NO_PRELOAD=1` để tắt riêng phần này.

### Trình quản lý tiến trình mở được cả khi hết RAM

`tre-taskman` mở bằng Ctrl+Shift+Esc: từ 0.70.0 nó chạy chờ sẵn từ lúc vào phiên (`--standby`,
`crates/compositor/src/services/taskman.rs`), đã nạp font, vẽ thử và khoá hết trong RAM; phím tắt chỉ bảo nó
hiện cửa sổ, đóng cửa sổ thì nó về chờ tiếp. Mở một chương trình mới lúc đó có khi không bao giờ xong: kernel
vứt code của nó khỏi RAM trước khi nó kịp chạy.

Từ 0.71.0 cửa sổ đó (980×680) cũng là chỗ xem máy đang chậm vì đâu, không cần mở thêm gì:
- câu kết luận trên cùng (`taskman::sys::verdict`), tô đỏ khi máy đứng: "The disk is the bottleneck" khi "full"
  của /proc/pressure/io từ 20% (vụ 26-12-2026 trên desktop: CPU rảnh, I/O full 56%, swap 12 GB), "Out of
  memory" khi full của bộ nhớ từ 10%, rồi các mức nhẹ hơn;
- thẻ CPU (từng lõi, iowait), Memory (đang dùng / bộ nhớ đệm / còn dùng được), Swap (vào / ra mỗi giây, tiến
  trình chiếm swap nhiều nhất), Disk (% bận của ổ bận nhất, đọc / ghi), GPU, mỗi thẻ một biểu đồ 60 giây;
  ba ô áp lực (PSI) của CPU, bộ nhớ, ổ đĩa;
- danh sách tiến trình thêm cột Swap (VmSwap), Read / Write (/proc/<pid>/io, chỉ tiến trình của mình), GPU
  (fdinfo DRM), bấm đầu cột để sắp.

Máy cắm thêm màn hình tỉ lệ lớn hơn lúc nó đang chờ thì nó vẽ thử lại.

### Khoá và mở khoá được khi hết RAM

`tre-lock` cũng chạy chờ từ lúc vào phiên (`--standby`, `crates/lock/src/app/mod.rs`): font, tên người dùng, PAM
(`pam_start` một lần, dùng lại cho mọi lần kiểm) đã nạp, vẽ thử ở cỡ của từng màn hình, rồi `mlockall` cả bộ
nhớ. Nó giữ thêm `unix_chkpwd` và thư viện của chương trình đó trong RAM (pam_unix chạy nó ở mỗi lần kiểm).
Mỗi bề mặt khoá là một ảnh 1×1 phóng ra cả màn cùng hai mảnh nhỏ có chữ, nên bộ nhớ phải giữ chỉ vài MB thay vì
hai ảnh cả màn hình. Gói đặt `cap_ipc_lock` cho `/usr/bin/tre-lock`; thiếu quyền thì vẫn chạy chờ, chỉ không giữ
được trong RAM. Compositor che màn hình ngay khi bảo khoá, bản chờ chết hay không trả lời thì mở bản mới.
Ô mật khẩu (của cả màn đăng nhập) được `mlock` nên không bao giờ ra swap.

### Compositor không chờ ổ đĩa

- Mở chương trình (app, terminal, chụp màn hình, màn khoá, trình quản lý tiến trình, Xwayland, autostart) làm ở
  luồng `spawn`; luồng chính chỉ xếp việc.
- Ghi cấu hình (`accent`, số tab, màn hình, đèn đêm) làm ở luồng `disk`; `outputs.json` giữ bản trong RAM.
- Font thanh tiêu đề nạp ở luồng nền lúc vào phiên.
- Trả lời IPC cho client đọc chậm nằm trong hàng chờ và gửi tiếp khi socket ghi được (quá 4 MB thì ngắt).
- `fcitx5` và Xwayland chạy trong scope riêng với `MemorySwapMax=0`, code của chúng và của
  `xwayland-satellite` được giữ trong RAM: gõ tiếng Việt và app X11 không phải chờ nạp lại từ swap.

GPU: thẻ lấy phần trăm thời gian GPU thức từ thời gian ngủ RC6 (i915) / gtidle (xe) hay `gpu_busy_percent`
(amdgpu), ai cũng đọc được; cột GPU lấy bộ nhớ và thời gian bận của từng client trong fdinfo DRM (chỉ tiến trình
của mình; compositor có file capability nên không đọc được). i915 của HD 3000 (HP) chỉ báo bộ nhớ, không báo
thời gian bận (`drm-engine-*`): cột chỉ hiện MB. i915 PMU cần CAP_PERFMON (perf_event_paranoid là 2): không dùng.

Chỉ đọc khi cửa sổ đang mở (bản chạy chờ không tốn gì). Đo 26-12-2026 ở tỉ lệ 1: HP vẽ cả 13 ms, mỗi giây
(số đổi) 5,6 ms, rê chuột qua một dòng 0,8 ms; đọc /proc ~9 ms mỗi giây (66 tiến trình). Desktop: vẽ cả 4,8 ms,
mỗi giây 1,9 ms; cả cửa sổ tốn 2,1% một lõi khi mở (0.70.3: 1,2%), 0 khi ẩn (`kwin_wayland --virtual`).

### Buffer GPU của app và của TRE ở lại trong RAM

Máy thiếu RAM thì driver i915 đẩy buffer GPU của app (dmabuf, mỗi cái 10–64 MB) ra zram, và lần dựng cảnh sau
chính luồng vẽ của compositor phải nạp lại chúng trong lệnh vẽ (30–300 ms mỗi buffer). Từ 0.72.1 các buffer app
đang dùng để vẽ được map và `mlock` (`crates/compositor/src/services/gpu_hold/`). Chỉ giữ buffer sống được ít
nhất 1 giây, tổng không quá 1/32 RAM và không quá 1 GB; vượt trần thì buffer đang giữ mà vừa được gửi trong 5
giây không bị đẩy ra, còn lại ưu tiên buffer gửi gần nhất. App bỏ buffer thì trả (chậm nhất vài giây). Khoá hỏng
(hết bộ nhớ lúc đó) thì thử lại mỗi 5 giây. Chỉ bật trên phần cứng với GPU tích hợp Intel chạy i915, khi
compositor có quyền `cap_ipc_lock`; session.log ghi đang bật (trần bao nhiêu) hay vì sao tắt. `TRE_NO_GPU_HOLD=1`
để tắt.

Từ 0.74.0 buffer của chính compositor (khung màn hình, texture, vùng nhớ riêng của Mesa) cũng được giữ, tối đa một
nửa trần trên. Compositor rảnh vài giây lúc thiếu RAM thì i915 đẩy cả chúng ra swap: vết ghi 29-12-2026 có những lệnh
vẽ mất 12–32 ms chỉ để nạp lại khung màn hình 6 MB và vài vùng 2 MB. Mesa không cho biết nó đang có buffer nào, nên
tiến trình phụ cầm một bản sao fd card của compositor và cứ 2 giây hỏi kernel từng số handle GEM, giữ cái mới, trả
cái đã đóng. Một lượt quét 220 buffer mất 1–2 ms ở tiến trình phụ; quét dày gấp 40 lần, cả lúc ép RAM, vẫn không làm
lệnh GEM của luồng khác chậm đi. Buffer app (compositor ghi tên `tre-app` lên dma-buf trước khi nhập) không tính vào
phần này.

Việc giữ nằm ở tiến trình phụ `tre-gpu-hold` (chính binary `tre`, compositor gửi fd cho nó qua socket): trang
đang map tính vào bộ nhớ của tiến trình map, nên nếu nằm trong `tre` thì hết RAM kernel dễ chọn tắt compositor,
mất cả phiên. Tắt `tre-gpu-hold` (hay bị kernel tắt) vô hại: 30 giây sau compositor mở lại. Tên tiến trình khác
`tre` nên `pgrep -x tre` vẫn chỉ ra compositor. Thử riêng tiến trình này: `tools/gpu-hold-check.py`.

Không phủ được:
- bộ nhớ GPU riêng của app (texture, bộ đệm trong app): app phải nạp lại nó trong lúc đang giữ khoá buffer thì
  compositor vẫn phải chờ;
- buffer compositor vừa tạo chưa tới 2 giây;
- amdgpu và xe: buffer của chúng không nằm ở bộ nhớ mà `mlock` giữ được.

### Thanh bar không chờ ổ đĩa

Luồng chính của tre-bar chỉ nhận sự kiện và vẽ. Việc đọc ghi ổ nằm ở luồng khác: danh sách app và biểu tượng
menu ở luồng nền, biểu tượng tab và số lần mở app ở luồng `bar-disk` (`crates/bar/src/services/disk.rs`, từ
0.70.3). Compositor gửi lệnh Super ngay, nhưng luồng chính của bar đang chờ ổ thì chưa đọc lệnh đó. Vụ trên HP
(ổ HDD 5400 vòng/phút, 25-12-2026): mở Brave lần đầu, bấm Super bốn lần trong 9 giây không thấy gì, bảng hiện
30 ms sau lần bấm thứ năm. Compositor không chậm (dựng cảnh dưới 1 ms). Cửa sổ Brave vừa hiện thì bar tìm
biểu tượng tab cho app mới ngay trên luồng chính, hỏi khoảng 2.000 đường dẫn trong các thư mục theme, đúng
lúc Brave đang đọc ổ.

Các lần bấm dồn lại trong lúc bar bận được tính một lần (`queue_toggle`). Trước đó chúng chạy liền nhau khi bar
rảnh lại: bảng mở, đóng, mở…, nên bảng hiện hay không tuỳ số lần bấm là chẵn hay lẻ.

Kiểm bằng `tools/bar-busy-check.py`. Công cụ chạy trong KWin ảo, đóng vai compositor và dùng một theme biểu
tượng giả rất lớn nên lần tìm biểu tượng chậm cả khi nằm trong RAM. Kết quả:

- Cửa sổ app mới rồi bấm Super: bar 0.70.2 mở bảng sau 0,8–1,1 s, bar 0.70.3 mở sau 0 ms.
- Bấm hai lần trong lúc luồng chính bị dừng: bar 0.70.2 để bảng đóng (3/3 lần), bar 0.70.3 để bảng mở (3/3 lần).
- Bấm hai lần lúc bar rảnh, cách nhau 300 ms: bar 0.70.2 hỏng 2/3 lần. Mở bảng làm bar đọc lại danh sách app,
  rồi bar tìm lại biểu tượng của mọi tab ngay trên luồng chính, nên lần bấm thứ hai chờ 2,3 s.

### Compositor đi trước app khi máy bận

Như KWin (`crates/compositor/src/backend/udev/realtime.rs`): luồng chính chạy SCHED_RR mức 1, luồng input mức
2, và context GPU xin mức ưu tiên cao, nên app chạy hết mọi nhân CPU hay vẽ nặng trên GPU không làm compositor
lỡ nhịp. nice của ananicy không đủ: nice chỉ so trong cùng một cgroup, mà app mở qua `systemd-run` hay dịch vụ
của user nằm ở cgroup khác, chia đều CPU với cả phiên. App mở từ compositor không thừa kế
(SCHED_RESET_ON_FORK). Gói đặt thêm quyền `cap_sys_nice` cho `/usr/bin/tre`; thiếu quyền thì log phiên ghi một
dòng. `TRE_NO_RT=1` để tắt.

### Chuột vẫn chạy khi compositor kẹt

Mã ở `crates/compositor/src/backend/udev/input_thread.rs`. Bàn phím, chuột, touchpad (libinput) đọc trên luồng
riêng `tre:input` rồi gửi sang luồng chính. Luồng chính kẹt hơn 30 ms (thường là kẹt trong kernel lúc gửi lệnh
GPU, xem "Giật cả màn hình do kernel" trong [CLAUDE.md](../CLAUDE.md)) mà chuột đang di thì luồng input tự dời
mặt phẳng con trỏ của màn hình (KMS cursor plane) tới đúng chỗ luồng chính sẽ tính: nội dung màn hình đứng
nhưng con trỏ vẫn theo tay. Sự kiện được giữ theo thứ tự và luồng chính xử lý hết khi chạy lại. Chỉ khi con
trỏ đang nằm trên mặt phẳng con trỏ (màn hình không xoay); lần kẹt có dời con trỏ ghi một dòng "Luồng chính
kẹt ít nhất … ms" vào session.log. Con trỏ lên mặt phẳng con trỏ cả ở tỉ lệ lẻ như 2,25 (Smithay vẽ ảnh đã co
giãn vào đó bằng pixman): trước 0.57.1 nó luôn bị vẽ chung vào khung, nên mỗi lần rê chuột là vẽ lại khung 4K
(`tre --stats`: "con trỏ phần cứng").

### Thiếu RAM thì cửa sổ bị che vẽ thưa

Mã ở `crates/compositor/src/state/frame.rs`. Mỗi giây compositor đọc áp lực RAM (`/proc/pressure/memory`, avg10).
Từ 10% (thôi khi xuống dưới 5%), cửa sổ đang hiện, không được chọn mà bị cửa sổ khác đè lên quá nửa (thường ở
Desktop 3; các ô ở Desktop 1, 2 không đè nhau) chỉ được báo vẽ 5 lần/giây. App vẽ theo báo vẽ (GTK, Qt,
Chromium, foot) vẽ thưa theo: foot bị che từ 60 xuống 5 khung/giây; mpv tự vẽ theo đồng hồ riêng nên không
đổi. session.log ghi "Thiếu RAM (áp lực …%)" và "Hết thiếu RAM". Cửa sổ ẩn (tab khác, desktop khác, thu nhỏ)
luôn được báo vẽ mỗi giây một lần, để app chờ báo vẽ không đứng hẳn (từ 0.61.2; `tools/hidden-frames.sh`).

### Brave không mất đăng nhập khi máy thiếu RAM

Mã ở `crates/compositor/src/services/secret_warm.rs`. Brave, Chrome và app Electron hỏi kho khoá (Secret Service,
trên KDE là ksecretd) lấy khoá giải mã cookie lúc khởi động, mỗi lời gọi chỉ chờ 3 giây; quá hạn thì chúng bỏ
hết cookie cũ và người dùng bị đăng xuất khỏi mọi trang. Một luồng riêng hỏi kho khoá đúng chuỗi lời gọi của
Chromium mỗi 2 giây: trong 90 giây sau khi vào phiên, mở khoá màn hình hay mở app từ menu, và suốt lúc áp lực
RAM từ 1% (tới 5 phút sau khi xuống dưới). Đo trên HP dưới tải (`tools/stress-hp-2026-12-15.md`, đợt 10): giữ
nóng thì cả chuỗi dưới 0,1 s, bỏ lạnh thì lời gọi lâu nhất 1,5–10,7 s. Kho đang khoá thì thôi, không bao giờ
mở hộp thoại mở khoá. session.log ghi "Kho khoá (Secret Service) trả lời chậm" khi cả chuỗi quá 0,5 s.

Máy có ổ cứng quay: xem thêm [Đọc trước](prefetch.md).
