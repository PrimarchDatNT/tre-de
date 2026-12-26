# Ghi chú cho người (và agent) làm tiếp trên tre-de

## Bài học: UI tự vẽ bằng CPU phải vẽ lại theo thành phần

Bar, trung tâm điều khiển, menu, bảng mức vẽ bằng CPU (textrender) rồi gửi ảnh wl_shm. Vẽ cả một bảng
tốn ~16 ms trên desktop nhưng ~35–51 ms trên máy yếu (HP i5-2450M), dài hơn khoảng cách giữa hai sự
kiện rê chuột. Vụ thanh âm lượng lag trên HP (0.44.1) cho thấy:

- **Dựng lại từ state, chỉ vẽ phần đổi, như Compose** (trung tâm điều khiển từ 0.51.0; thanh bar,
  bảng mức từ 0.52.0). `panel::compose`, `bar::compose`, `osd::compose` dựng từ state thành danh sách
  `Part` (props + vùng vẽ của từng phần, chưa vẽ gì, ~0,02 ms); `ui_kit::retained::Frame::update` so
  với lần trước theo vị trí và chỉ vẽ lại phần có props đổi, rồi app chỉ báo compositor đổi các vùng đó
  (`damage_buffer`). Sau mỗi `dispatch` app gọi `render_panel`, `render_bar`, `render_osd`; handler chỉ
  đổi state, không gọi vẽ, không khai báo phần nào cần vẽ: state đọc ở hai chỗ (nhiệt độ Night Light ở
  thanh trượt lẫn dòng "On · 4500K") nằm trong props của cả hai phần nên tự vẽ lại cả hai. Menu ứng
  dụng (`launcher`, từ 0.66.0) cũng vậy; chỉ còn cửa sổ Super+P vẽ cả, gọi tay.
- **Bảng gộp (`ui::hub`, 0.66.0) ghép bốn khung, không vẽ lại chúng.** Đầu bảng, khung cửa sổ
  (`ui::hub_windows`, từ 0.67.0), danh sách app, cột điều khiển mỗi thứ một `Frame` như khi đứng riêng;
  `Hub::render` chỉ chép các vùng vừa vẽ lại vào ảnh chung.
  Ảnh giữ lại sau khi đóng và được vẽ sẵn 0,4 giây sau khi thanh bar ẩn, nên bấm Super chỉ vẽ phần khác
  lần trước. Thanh bar đang ẩn thì `render_bar` không làm gì, trừ
  khung đầu (compositor chờ nó mới mở app tự khởi động).
- **Dựng chạy sau mỗi loạt sự kiện nên phải rẻ:** thứ tính đắt từ state thì nhớ lại (`remember` của
  Compose), đừng tính lại mỗi lần dựng. Đã làm: chữ bỏ dấu và mã QR của mục clipboard
  (`model::clipboard::Memo`; lọc 20 mục 512 KB 50 ms → 0,2 ms), bề rộng chữ thanh bar đo
  (`bar::Fonts::width`, `fit`; 30 tab 0,36 ms → 0,02 ms).
- **Rê chuột cũng là state.** Phần hỏi `p.hovered(hit)` lúc vẽ được ghi lại; chuột đổi chỗ thì chỉ phần
  có câu trả lời đổi được vẽ lại (bảng chính ở tỉ lệ 2: ~3 ms thay vì ~45 ms vẽ cả).
- **Vẽ một lần sau loạt sự kiện đang chờ** (`render_panel` sau `dispatch`), không vẽ trong từng handler.
- **Giá trị người dùng đang kéo là nguồn đúng.** Mức đọc lại từ máy (`wpctl`) hay compositor báo lại giữa
  lúc kéo là mức của lần đặt trước: giữ mức đang kéo thêm 1 giây (`media_hold`, `night_hold`), không để
  nó kéo thanh lùi. Backend báo về không có gì mới thì không vẽ gì.
- **Chỉ vẽ phần thật sự đổi ở mọi nơi** (nay tự có, không còn điều kiện viết tay): kéo âm lượng thì thanh
  bar chỉ vẽ lại biểu tượng loa khi nó đổi nấc; compositor chỉ đổi Night Light (thanh bar không hiện nó)
  thì thanh bar không có gì để vẽ.

Thêm một phần mới vào bảng:
- thêm biến thể vào `Part` mang **mọi thứ hàm vẽ đọc** (trừ tỉ lệ, màu nhấn, chỗ rê chuột);
- trong hàm dựng trang, `put(c, x, y, w, h, Part::X {..})` với vùng **bao hết mọi điểm ảnh nó vẽ**
  (vòng sáng khi rê, viền...); vùng được chồng lên phần khác;
- vẽ nó trong `draw_part`, dùng `p.hovered(hit)` để tô khi rê chuột, `p.region(..)` cho vùng bấm.

Test `parts_draw_inside_their_rect` bắt phần vẽ tràn vùng; `hover_redraw_matches_full_draw` và
`state_redraw_matches_full_draw` bắt phần đọc thứ không có trong props (thêm ca cho state mới vào test
sau). Mẫu state của mọi trang nằm ở `panel::sample` (dùng chung cho `--preview-panel` và test). Thanh bar
(`ui::bar`, mẫu `tests::Sample`) có ba test cùng tên; bảng mức có `update_matches_full_draw`. tre-taskman
(0.71.0, `taskman::draw::compose`, mẫu `taskman::demo`) có `parts_draw_inside_their_rect`, `update_matches_full_draw`,
`hover_redraws_only_what_it_touches`; số phần không được đổi theo dữ liệu (dòng trống vẫn là một phần), không thì mỗi
giây đọc lại là vẽ cả cửa sổ.

## Bàn phím trong bảng (0.66.0)

- **Nút mới tự đi tới được bằng phím.** `ui::focus` tính đường đi (mũi tên, Tab, chỗ vào trang) từ danh
  sách vùng bấm của lần vẽ gần nhất; không khai thứ tự ở đâu. Vẽ nút bằng `p.button(..)` (hay `p.ring` cho
  hình khác, `p.ring_polygon` cho hình mép chéo) thì có luôn vùng bấm lẫn khung chọn. Chỉ phải sửa
  `ui::focus` khi: nút nhỏ nằm trong ô khác (`is_stop`, và cho nó một phím ở `press` / `delete`), nút
  thuộc khối Tab mới (`block`), trang mới (`origin`: lùi về ô nào). Test `every_button_is_reachable` bắt nút
  không phím nào tới được.
- **Trang chưa vẽ thì chưa biết có nút nào:** handler ghi `Bar::goal`, `settle_focus` chọn chỗ dừng sau lần
  dựng đầu rồi dựng lại lần hai (hai lần vẽ phần đổi, không phải hai lần vẽ cả). Nút đang chọn biến mất
  (đóng cửa sổ, xoá mục) thì sang nút gần chỗ đó nhất.
- Phím lặp (`repeat`) không được bấm nút: giữ Enter trên nút tắt máy sẽ thành bấm hai lần. Phím đã bấm một
  nút (`activate`, `Bar::key_spent`) thì lặp của nó bị bỏ tới khi nhả, không chạy vào trang vừa mở.
- Thử cả phiên không cần máy thật: `Xvfb` + `xdotool`, chạy `compositor --mod super --bar target/release/bar`
  với `TRE_FAKE_SYSTEM=1` và `HOME`, `XDG_RUNTIME_DIR` riêng (không có `--bar` thì nó dùng bar đã cài; không có
  `--mod super` thì phím tắt là Alt). Mỗi phiên một số màn hình riêng, không thì phím lọt sang phiên kia.

## Kiểm và đo

- **Đổi gì dính kéo đổi cỡ cửa sổ** (grab, `arrange`, configure, app tự vẽ như tre-perf): chạy
  `tools/resize-check.py` (mặc định tre-perf, `--app foot` cho app ngoài). Kéo chậm bằng tay ở tỉ lệ 1 không
  lộ lỗi: tre-perf 0.62.2 vẽ cho từng configure, ở máy thật (chuột nhiều trăm lần/giây, tỉ lệ 2,25) tụt lại
  sau chuột tới khi bị ngắt. Từ 0.62.4 lúc kéo mép compositor chỉ gửi cỡ mới khi app đã commit cỡ trước
  (`state::surface::awaiting_configure`).
- **Test đối chiếu từng điểm ảnh:** vẽ lại phần đổi lên ảnh cũ phải ra đúng như vẽ lại cả bảng (cả ảnh
  BGRA đã bo góc và vùng bấm), ở tỉ lệ 1; 1,25; 1,5; 2, với mọi chỗ rê chuột của mọi trang.
- **Refactor phần vẽ:** so từng byte ảnh `--preview-panel` của mọi trang (`panel::sample::PAGES`),
  `--preview` (vài `--desk`, `--windows`, `--focus`, `--loading`, `--width`) và `--preview-osd` ở vài tỉ
  lệ giữa bản cũ và bản mới; phải ra 0 ảnh khác. Ảnh `--preview` có đồng hồ giờ thật: chạy bản cũ và
  bản mới liền nhau từng ca, lệch thì xem có phải phút vừa đổi không.
- **Luồng chính của bar không đụng ổ đĩa (0.70.3).** Nó đang chờ ổ thì lệnh Super của compositor nằm chờ trong
  kênh. Vụ HP 25-12-2026: mở Brave lần đầu, bar tìm biểu tượng tab cho app mới trên luồng chính trong khoảng
  9 giây, và 4 lần bấm Super không thấy gì. Việc đọc ghi file mới thì gửi cho luồng `bar-disk`
  (`services::disk::Job`) hay một luồng nền, kết quả về qua `loaded_tx`. Đừng gọi `std::fs`, `IconFinder`
  trong handler hay trong vòng dựng. Desktop dùng NVMe nên không lộ: kiểm bằng `tools/bar-busy-check.py`
  (theme giả làm lần tìm biểu tượng tốn ~1 s cả khi nằm trong RAM). Trên máy thật, lấy mẫu
  `/proc/<tre-bar>/task/<tid>/syscall` của luồng chính mỗi 20 ms để biết nó kẹt ở lời gọi nào khi ra khỏi
  poll lâu.
- **Log cũng là ghi đĩa (0.71.2).** stderr của compositor, bar, tre-taskman là `session.log` trên ổ; ổ đang ghi dồn
  thì một `eprintln!` bắt luồng gọi chờ `balance_dirty_pages` hay đọc inode từ ổ (HP 26-12-2026: luồng chính của
  compositor đứng 60–240 ms mỗi dòng log). Từ 0.71.2 `platform::logpipe::detach` đổi stderr thành pipe 1 MB có luồng
  riêng ghi vào file; app mở từ TRE vẫn ghi thẳng vào file (`child_stdio` trong `pre_exec` của `normal_priority`).
  Chương trình TRE mới có stderr là file thì gọi `detach` đầu `run`. Đo: lấy mẫu `/proc/PID/task/TID/{stat,syscall,wchan}`
  mỗi 10 ms, luồng ở D trong `write session.log` là dấu hiệu.
- **Đo trên máy yếu, không chỉ desktop.** Desktop nhanh gấp ~3 lần HP nên lag không lộ ra ở đây. Cách đo
  đã dùng: thêm tạm vòng lặp có `TRE_BENCH` vào `preview_panel` (`crates/bar/src/main.rs`), dựng
  `cargo build --release -p bar`, chép `target/release/bar` sang HP, chạy
  `TRE_BENCH=60 ./bar --preview-panel /tmp/p.png --scale 1`, xong thì bỏ đoạn đo (không commit).
- Số đo ở 0.44.1 trên HP: vẽ cả bảng ~35 ms, vẽ riêng thanh âm lượng 1,6 ms (gồm chép ảnh gửi
  compositor), bo góc cả bảng 1,5 ms (trước là 16,8 ms vì tính khoảng cách cho từng điểm ảnh).
- Số đo ở 0.51.0 trên desktop (p50, tỉ lệ 1 / 2): bảng chính vẽ cả 10,9 / 42,7 ms; rê chuột qua mọi nút
  0,9 / 3,2 ms (trước là vẽ cả); kéo âm lượng 0,23 / 0,85 ms như cũ; state không đổi 0,00 ms (không gửi
  gì). Hàng Wi-Fi đang mở ô mật khẩu tự nó tốn ~12 ms ở tỉ lệ 2.
- Số đo ở 0.52.0 trên desktop (p50, tỉ lệ 1 / 2): thanh bar vẽ cả 0,7 / 2,2 ms; rê chuột 0,22 / 0,79 ms;
  đồng hồ đổi phút 0,06 / 0,18 ms; state không đổi 0,01 ms. Bảng mức khi bấm phím âm lượng 0,19 /
  0,74 ms (vẽ cả 0,22 / 0,84 ms).

- Số đo ở 0.66.0 trên desktop (p50, tỉ lệ 1 / 2): bảng gộp vẽ cả 4,4 / 16,8 ms; mở lại 0,31 / 1,1 ms; đi một
  dòng app 0,31 / 1,1 ms; Tab sang cột phải 0,51 / 1,9 ms; âm lượng 0,18 / 0,65 ms; gõ một chữ (cả danh sách
  đổi) 1,3 / 4,5 ms; chép ảnh gửi compositor 0,07 / 0,35 ms. Menu ứng dụng đi một dòng 1,16 → 0,27 ms (tỉ lệ
  2: 4,2 → 0,93 ms). Chưa đo trên HP (máy tắt lúc làm).

## Giật cả màn hình do kernel (0.53.0)

- **Dựng cảnh kẹt trong kernel thì cả màn hình đứng** (compositor vẽ mọi thứ trên một luồng; con trỏ
  từ 0.57.0 vẫn chạy nhờ luồng input, `backend/udev/input_thread.rs`). Vụ 14-12-2026 (Telegram "lag"
  trên màn 4K, UHD 730): dựng cảnh 40–264 ms vì luồng chính chờ khoá buffer GPU
  (`i915_gem_ww_ctx_backoff`) mà app khác giữ trong lệnh gửi GPU của nó (lúc Telegram, lúc
  claude-sessions). Gốc: THP `defrag=defer+madvise` (mặc định CachyOS) làm kswapd thức
  dậy kiếm khối 2 MB (`order=9`) dù còn ~10 GB trống nhưng vụn, rồi ép i915 nhả buffer GPU ra zram
  (~39 lần/giây, swap đầy); dùng lại buffer thì phải nạp lại từ swap trong lúc giữ khoá. Không phải lỗi
  của app nào, không sửa được ở compositor; ưu tiên app đang focus không giúp (người giữ khoá có thể là
  app bị che).
- **Dòng "Giật hình" có lý do** (`domain::stall`, luồng canh `backend/udev/watchdog.rs`): xem nó trước.
  Từ 0.57.2 nó ghi cả đường vào kernel phổ biến nhất của lần chờ (`/proc/self/task/TID/syscall`):
  `trong page fault ở LIB` (chạm trang chưa có; LIB tra bằng `/proc/self/maps`) hay `trong ioctl DRM 0xNN`
  (i915: 0x40 + `DRM_I915_*`, vd 0x69 GEM_EXECBUFFER2, 0x5b GEM_CREATE, 0x6c GEM_WAIT). `try_to_free_pages`,
  compaction xếp là "tự dọn bộ nhớ" (direct reclaim): chính compositor đang xin trang mới, đường vào cho
  biết ai xin. Lần 2,2 s ở đợt 5 trên HP (`tools/stress-hp-2026-12-15.md`) là loại này, chưa rõ chỗ xin.
  `syscall` chỉ đọc được khi luồng đang ngủ; đang chạy (chờ CPU, "chạy trong kernel") thì nó chỉ báo
  `running` (đợt 8). Vì vậy từ 0.57.3 dòng có thêm số page fault của luồng chính từ mẫu đầu (mốc 10 ms)
  tới lúc lần vẽ xong: `12 page fault (2 nạp từ swap hay ổ)` hay `không page fault nào`. Luồng canh đọc
  minflt/majflt ở mỗi mẫu; lúc xong luồng chính đọc lại bằng `getrusage(RUSAGE_THREAD)`, chỉ khi lần vẽ
  đã bị lấy mẫu, nên lần vẽ bình thường vẫn không gọi hệ thống nào.
  Cần biết *ai* giữ khoá thì dùng `trace-cmd` (cần root): `sched_switch` lọc `prev_pid==<tid của tre>`
  và `sched_waking` lọc `pid==<tid của tre>`, cả hai với `-T`: stack của kẻ đánh thức `tre` sau lần chờ
  là kẻ vừa nhả khoá. `trace-cmd report` chỉ in 8 tầng stack; muốn đủ thì đọc `report -R` (mảng địa chỉ
  đầy đủ) với kallsyms lưu sẵn trong trace.dat (`trace-cmd dump --kallsyms`). Ghi trace ra ổ đĩa, đừng
  ra `/tmp` (tmpfs nằm trong RAM, làm máy thiếu RAM thêm).
- **Thiếu RAM thì compositor bị đẩy khỏi RAM (0.54.0).** `tools/stress.sh` trên HP (ổ HDD) với hai bản
  build và 4 GB bị giữ (RAM còn 0,4 GB): compositor còn 24 MB trong RAM, dựng cảnh đứng 0,2–3,4 s chờ
  đọc lại code / thư viện từ swap hay ổ (`folio_wait_bit_common`, `blk_mq_get_tag`); ưu tiên CPU (nice,
  ananicy) không giữ được bộ nhớ. Từ 0.54.0 compositor `mlockall` (`platform::memlock`, cần `cap_ipc_lock`
  đặt trong PKGBUILD): cùng phép thử nặng hơn (áp lực RAM 78%) không còn lần nào chờ ổ, lâu nhất 68 ms
  (chờ CPU); giá là ~75 MB RAM luôn bị giữ (`VmLck` báo lớn hơn nhiều vì tính cả vùng mới đặt chỗ).
- **Khoá theo trang chưa đủ: code chạy lần đầu vẫn đọc từ ổ (0.71.3).** `MCL_ONFAULT` chỉ khoá trang đã chạm; HP
  26-12-2026 compositor vừa mở, ghi đĩa + thiếu RAM: luồng chính đứng tới 393 ms (`folio_wait_bit_common`). Từ 0.71.3
  `platform::memlock::preload` (luồng nền, gọi sau khi driver đồ hoạ đã nạp và biến môi trường đã đặt) khoá nguyên
  binary và thư viện ≤ 4 MB: 38 MB trong ~1 s, giữ thêm ~14 MB. Sau 60 s ép mức C: binary còn 14,7/14,7 MB trong
  RAM, `TRE_NO_PRELOAD=1` chỉ còn 10,1 MB. Bài A/B RTT IPC (`nested-round.sh` mức C, 2 đợt mỗi bên) không đứng ở cả
  hai bên: cú đứng do chạm code lần đầu hiếm và khó tái hiện, đo độ phủ (`maps.py`: Rss/Locked theo file) chắc hơn.

- **RAM và swap cùng hết: Super và Ctrl+Shift+Esc vẫn phải chạy (0.70.0).** Vụ 25-12-2026 (`shellcheck` 8 GB trên
  nền Gradle 22 GB, swap còn 148 KB, kernel giết tiến trình hơn một phút): compositor đã khoá nên đứng lâu nhất
  65 ms, nhưng bar có 119 trên 167 MB nằm trong swap và tre-taskman kẹt ngay lúc nạp (2,4 MB trong RAM). Đo trong
  một cgroup cạn RAM: mở tre-taskman mới 20 giây chưa hiện (2.423 lần đọc lại code từ ổ); chỉ giữ file của nó
  trong RAM thì 54–121 ms, nhưng 4–11 giây khi mọi lần xin thêm trang đều bị kernel làm chậm; chạy chờ sẵn thì
  8–13 ms ở cả hai mức. Vì vậy: việc gì phải chạy được lúc hết RAM thì nạp sẵn và khoá trước, không mở tiến trình,
  không xin thêm bộ nhớ lúc cần (`keep_heap`, `warm_up` trong `taskman/src/app.rs`). Bar vào swap: mỗi lần bấm Super nạp
  lại 470–1.800 trang, chậm hơn 5–10 lần. Đo lại trong cgroup (không ép cả máy): `MemoryHigh` thấp hơn phần đang
  dùng thì mọi lần xin trang đều phải chờ, `MemorySwapMax=0` để chỉ còn code bị vứt. File đã nằm sẵn trong bộ nhớ
  đệm vì tiến trình khác thì cgroup không vứt được: chép riêng binary và thư viện rồi mới đo.

- **Thiếu RAM thì cửa sổ bị che vẽ thưa (0.58.0).** Áp lực RAM từ 10% (`stall::memory_low`, thôi dưới
  5%): `send_frames` bỏ qua cửa sổ không được chọn mà bị đè lên quá nửa (0.58.1; đè một góc hay hộp
  thoại giữa cửa sổ cha thì không tính), timer 200 ms
  (`send_covered_frames`, chỉ có lúc thiếu RAM) báo vẽ cho chúng. Báo theo timer chứ không theo lần vẽ:
  giữ lại báo vẽ của lần vẽ thì app bị che có thể chờ mãi khi không còn gì khác làm màn hình vẽ lại (như
  lỗi đứng video của 0.26.5). Đo ở TRE lồng, áp lực thật 27%: foot bị che từ 60 xuống 5 commit/giây. App
  bớt vẽ thì bớt lần compositor chờ khoá buffer GPU: đây là giả thuyết, chưa đo trên phiên thật. Không giúp
  khi áp lực thấp mà buffer của app đã nằm sẵn trong zram (Telegram giật lúc máy rảnh, áp lực 0–7%, sau
  một đợt ép): mở lại app đó.
- **Giữ nóng kho khoá để Brave không mất cookie (0.59.0, nhánh `secret-warm`).** Brave lấy khoá giải mã
  cookie một lần lúc khởi động; ksecretd trả lời quá 3 s là mất mọi cookie cũ (HP 15/12, đợt 9 trong
  `tools/stress-hp-2026-12-15.md`). Vụ 11/12 trên máy này là lỗi khác mà giữ nóng không chặn được: sau khi
  compositor sập, Brave tìm khoá ở Secret Service thay vì KWallet và tạo khoá mới. `services/secret_warm.rs`
  chạy trên luồng `secret-warm` (zbus blocking, không đụng luồng chính); ngưỡng áp lực 1% riêng, không dùng
  `stall::memory_low` (10%): đợt 9, 10 trên HP, ngưỡng 2–10% có khoảng lặng 113–143 s giữa hai lần vượt,
  ngưỡng 1% chỉ 49–87 s. Desktop này lúc rảnh đã 0–7% nên luồng có thể giữ nóng gần như suốt (9 lời gọi
  D-Bus mỗi 2 s). Ngoài khoảng giữ nóng ksecretd vẫn lạnh được: trước khi ép RAM trên máy thật, sao lưu cookie như `tools/stress-keyring.sh`.

- **Compositor đi trước app khi máy bận (0.61.0, 0.61.1).** Luồng chính và luồng input SCHED_RR
  (`backend/udev/realtime.rs`, cần `cap_sys_nice`), context GPU ưu tiên cao. Context đó chỉ chen được hàng chờ của
  GPU, không ngắt được lệnh vẽ app đang chạy dở (đo 17-12: app vẽ mỗi lệnh 8 ms thì 22% khung lỡ vblank), nên
  `domain::pacing` chừa cho lần GPU lâu nhất trong 10 s vừa qua (0.62.2). nice của ananicy không đủ: nó chỉ so
  trong cùng cgroup, mà dịch vụ nặng của user (llama-server) nằm ở `app.slice` còn tre ở `session-N.scope`. Không
  chữa được dạng chờ khoá buffer: driver Vulkan của Mesa (anv) khoá **mọi** buffer của app trong mỗi lần gửi lệnh GPU,
  nạp lại cả những buffer bị đẩy ra zram, compositor cần buffer cửa sổ của app nên chờ theo (trace 16-12: 239 ms
  tre-filemanager, 269 ms claude-sessions); GL (iris) chỉ khoá buffer lệnh đó dùng, nên hai app này chuyển sang
  OpenGL. Luồng KMS riêng cũng không chữa được (khung mới cần đúng buffer bị khoá). Số đo, việc còn mở, cách kiểm:
  `tools/frame-pacing-2026-12-16.md`; đo bằng `tools/frame-bench.sh`, tìm app giữ khoá bằng `tools/gpu-pin-trace.sh`.

## Nhiều màn hình (0.49.1, 0.50.0)

- **Báo vẽ (frame callback) chỉ từ màn hình chính của bề mặt.** `Comp::send_frames(output)` chạy sau
  mỗi lần vẽ của *từng* màn hình. Cửa sổ chỉ nhận báo vẽ từ màn hình chính của nó
  (`surface_primary_scanout_output`, Smithay ghi lại sau mỗi lần vẽ ở `presentation_feedback`), cửa sổ
  không hiện ở đâu thì mỗi giây một lần (`send_idle_frames` trong `every_second`: màn hình đứng yên thì
  không có lần vẽ nào để báo theo, app bị che kín chờ báo vẽ mãi). Cửa sổ ẩn (tab khác, desktop khác, thu nhỏ) bị `arrange` gỡ khỏi
  space nên chỉ được báo ở đây; trước 0.61.2 `send_idle_frames` chỉ duyệt space, cửa sổ ẩn không được báo
  lần nào: Telegram ép Vulkan fifo (Mesa chờ frame callback không hạn, vẽ mọi cửa sổ trên một luồng) treo
  cả app khi media viewer toàn màn hình che cửa sổ chính. Kiểm: `tools/hidden-frames.sh`. Trước 0.49.1 mọi cửa sổ được báo sau lần vẽ của mọi màn hình:
  laptop 60 Hz + màn ngoài 75 Hz thì video trên màn ngoài nhận ~135 lần báo/giây lệch nhịp, Brave vẽ theo
  nhịp đó và video giật (trace 13-12: commit của Brave cách nhau 0–10 ms khi cả hai màn bật, đều 13,4 ms
  khi tắt màn laptop). Tắt một màn hình thì phải `forget_primary_output`, không thì cửa sổ đang "thuộc"
  màn hình 75 Hz đã tắt chỉ còn 1 khung/giây (Smithay chỉ đổi sang màn hình tần số thấp hơn khi diện
  tích hiện ở đó gấp đôi). Backend lồng (winit) phải tự `update_primary_outputs` sau mỗi lần vẽ.
- **Mở bảng không được làm lỡ nhịp (0.68.0).** Ảnh đầu tiên của bề mặt lớn chép ngoài lần vẽ (`Udev::import_ahead`,
  `upload::first_big`), vì nhịp vẽ không đoán trước được nó; bảng tới lúc màn hình đang vẽ liên tục thì để lại khung
  sau (`Scene::held`). Phía bar: lớp `*-catcher` gắn ảnh cùng lượt với bảng (`fill_catchers`), vì calloop gửi đi
  ngay sau khi xử lý xong sự kiện, trước khi `render_*` chạy. Đo trên phiên thật 23-12-2026, mở từ lúc ảnh app đang
  được đưa thẳng lên màn hình: 0.67.1 lỡ 2 nhịp (4/4 lần); 0.68.0 lỡ 1 nhịp trên app thường (10/10), 0 nhịp trên mpv
  toàn màn hình 60 khung/giây (10/10). Nhịp còn lại khớp với việc kernel Intel (gen 10+) chờ một vblank để tắt FBC
  (`intel_fbc.c`, WA #1198); mpv không bị, có lẽ vì buffer của nó không dùng FBC (chưa kiểm, debugfs cần root).
- **Đừng đổi định dạng ảnh báo cho app khi chỉ có bảng mở đè lên (0.68.1).** Mỗi lần nhận linux-dmabuf feedback mới,
  Mesa EGL bỏ mọi bộ đệm của app rồi cấp phát lại (`platform_wayland.c`, `received_dmabuf_feedback`). Trước đó mở bảng
  là báo `render`, đóng là báo lại `scanout`: 5–6 khung đầu sau khi đóng mỗi khung tốn 2–4 ms (tạo framebuffer cho bộ
  đệm mới) và app vẽ chậm (claude-sessions 24-12-2026: 18 nhịp lỡ trong 10 lần đóng). Giờ `frames::keep_scanout` giữ
  `scanout` thêm 30 giây nếu app còn nguyên cỡ ảnh, cỡ trên màn hình và tỉ lệ; lâu hơn thì về `render`.
- **Cảnh đổi mà chuột đứng yên** (bảng mở, đóng, đổi desktop): `Comp::sync_pointer` chạy cuối mỗi vòng sự kiện, so
  thứ nằm dưới con trỏ (`under_pointer`) với lần báo trước. Thứ gì mới nhận chuột thì thêm vào `under_pointer`,
  đừng gọi tay ở từng chỗ. Bấm lên bảng (`panel_under`) không chọn cửa sổ ở dưới; lớp `*-catcher` thì có.
- **Màn hình chính và màn hình phụ (0.50.0).** Màn hình chính giữ ba desktop và thanh bar; mỗi màn hình
  khác đang bật là một **màn hình phụ**: vùng cửa sổ tự do riêng theo luật Desktop 3 (`Desks::sides`,
  mỗi màn hình một `Floating`), luôn hiện, không theo desktop đang xem. Cửa sổ mới mở trên màn hình có
  con trỏ (`Comp::place_new`); hộp thoại theo cửa sổ cha; lớp nổi (taskman) theo con trỏ. Thả cửa sổ
  sang màn hình khác thì nó đổi chỗ lúc thả (`end_grab`: `drop_to_side` / `drop_to_main`, ô của
  Desktop 2 kéo sang màn hình phụ qua `tile_to_side`); Super+Shift+4 chuyển bằng phím. Màn hình phụ
  rút, tắt, soi gương hay thành màn hình chính: cửa sổ dồn về Desktop 3 (`exiled`), có lại thì về chỗ
  cũ (`Desks::set_screens`, gọi ở mỗi `arrange`). Cửa sổ màn hình phụ gửi bar với `desk: 0` và
  `screen: Some(tên cổng)`; bar vẽ thành nhóm riêng sau tab của desktop (`bar::ui::bar::strip`).
- **Màn hình chính được nhớ.** `Comp::refresh_primary` (mỗi `outputs_changed`): màn hình chọn trong phiên
  (`primary_choice`), không thì màn hình có `"primary": true` trong `~/.config/tre/outputs.json` (theo
  EDID, `domain::displays::pick_primary`), không thì màn hình laptop (eDP/LVDS/DSI), không thì giữ màn
  hình chính hiện tại hay màn hình cắm trước nhất (luôn có màn hình chính, không đổi theo màn hình đang
  bật: vòng Super+P và soi gương cần một màn hình chính cố định). Bấm ngôi sao ở trang
  Display ghi vào file đó; chọn laptop thì xoá cờ. Gập nắp khi cắm màn hình ngoài: tắt màn hình laptop
  (`apply_lid`, `lid_off`), màn hình ngoài tạm làm chính; mở nắp hay rút màn hình ngoài thì bật lại.
- **Desktop 1, 2 nằm trên màn hình chính, không trải qua nhiều màn hình.** `usable_rect` là màn hình
  chính trừ thanh bar. Đừng gộp mọi màn hình thành một hình chữ nhật: hai màn khác cỡ (1366×768 cạnh
  1920×1080) thì cửa sổ vắt qua ranh giới và phần dưới lọt xuống khe không có màn hình nào. Cửa sổ tự do
  (Desktop 3, lớp nổi) ở trên màn hình chứa tâm của nó: `float_areas` (từng màn hình, chính trước),
  `Floating::visible_in`, `layout::area_for`; kéo dùng `float_drag_area` (bao mọi màn hình), chạm mép /
  phóng to theo màn hình dưới con trỏ (`float_area_at`) hay của cửa sổ (`float_area_of`). Toàn màn hình
  phủ màn hình của cửa sổ (`Desks::fullscreen_screen`), thanh bar chỉ ẩn khi nó phủ màn hình chính.
- **Thanh bar đi theo màn hình chính.** Bề mặt layer-shell không xin màn hình (bar, bảng, menu, cửa sổ
  chọn Super+P) được chuyển sang màn hình chính mỗi lần `outputs_changed` (`rehome_layers`,
  `layer_target`), *sau* `refresh_primary` và `apply_lid` (làm trước thì bar ở lại màn hình chính cũ,
  gập nắp làm mất bar). Bề mặt xin riêng một màn hình (`layer_homes`: hình nền, dock) tạm nằm ở màn
  hình chính khi màn hình đó tắt, bật lại thì về.
  Chuột chỉ dò layer-shell của màn hình chính (`surface_under`), nên bar nằm lại màn hình cũ là không
  bấm được.
- **Soi gương:** màn hình phụ đổi tỉ lệ cho cỡ logic vừa chứa màn hình chính
  (`domain::display_modes::mirror_scale`, tỉ lệ cũ nhớ ở `mirror_scales`) và vẽ thêm layer-shell của
  màn hình chính (`Scene::mirror_of`). Màn hình đang tắt xếp sau các màn hình đang bật, không chồng lên.

## Chữ: hinting dọc (0.63.0)

- **Font không có chỉ dẫn hinting vẫn có thể bị coi là "có hinting".** Google Sans, RobotoMono Nerd Font
  có bảng `prep` 7 byte của `gftools fix-unhinted` mà không có chỉ dẫn nào; Skrifa (như FreeType) thấy
  `prep` thì chạy bộ chỉ dẫn thay cho bộ hinting tự động, nên `Hinting::Full` ra y như không hinting.
  Vì vậy kiểu mặc định là `Settings::UI_LCD` (`Hinting::Light`: hinting dọc tự động cho mọi font), đừng
  đổi về `Full` vì nghe "đầy đủ hơn". Xem font có chỉ dẫn thật không: `maxp.maxSizeOfInstructions`,
  bảng `fpgm` (fontTools). So kiểu bằng `cargo run -p font-lab --release` (kiểu 7 là Zed, kiểu 9 là mặc định).
- `Settings::ZED_LCD` giữ đúng như Zed để `tests/zed_parity.rs` so được với ảnh chụp Zed; muốn đổi gì
  ở chữ giao diện thì đổi `UI_LCD`, `UI_GRAY`.
