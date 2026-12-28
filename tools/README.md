# Công cụ chạy thử

Chạy thử compositor thật (không chỉ biên dịch) ngay trên Mac Apple Silicon, trong một máy ảo Linux:
compositor chạy lồng trong một sway không màn hình (headless, vẽ bằng CPU), được điều khiển bằng
bàn phím và chuột ảo, rồi chụp màn hình để xem.

```
vm-test/setup.sh   Dựng máy ảo Lima (Ubuntu LTS ARM), cài thư viện, Rust, font, rồi dựng code.
vm-test/t.sh       Chạy trong máy ảo: bật sway + compositor, mở app, gõ phím, kéo chuột, chụp.
vm-test/fake-mpris.py  Trình phát nhạc giả (MPRIS) in ra mọi lệnh nhận được, để thử phím phát nhạc.
remote-build.sh    Dựng gói Arch trên một máy Arch/Manjaro trong mạng (khoảng 2 phút lần đầu, nhanh
                   hơn GitHub CI nhiều), lấy gói về dist/, cài lên máy thử nếu muốn:
                   tools/remote-build.sh MÁY_DỰNG [MÁY_CÀI]
vkbd/              Bàn phím và chuột ảo (zwp_virtual_keyboard_v1, zwlr_virtual_pointer_v1).
stress.sh          Chạy trên máy thật, trong phiên TRE: ép CPU và RAM bằng vài bản build sạch song song
                   (thêm build Gradle bằng -c để đầy RAM), rồi báo áp lực đạt được và các lần
                   compositor đứng hình kèm lý do. tools/stress.sh -h
                   Kết quả trên HP: stress-hp-2026-12-15.md; trên desktop (buffer GPU của app
                   bị đẩy ra zram): stress-desktop-2026-12-15.md
stress-keyring.sh  Một đợt stress.sh đo kho khoá (Secret Service) như đợt 9–11 của báo cáo HP: sao
                   cookie Brave trước, giữ 4 GB (stress-hog.py), đo bằng secret-probe.py (đúng chuỗi
                   lời gọi của Brave) và ks-sampler.py. tools/stress-keyring.sh SỐ_ĐỢT [--no-warm]
gpu-hold-check.py  Thử tiến trình phụ thật `tre --gpu-hold` (tên, giữ và trả một memfd, tự thoát), không cần
                   phiên TRE. tools/gpu-hold-check.py [binary]
resize-check.py    Compositor lồng trong Xvfb riêng (không hiện gì, không đụng phiên thật): kéo đổi cỡ cửa sổ
                   bằng chuột giả XTest 1000 lần/giây; đạt khi app không bị ngắt, không còn vẽ dồn sau khi
                   thả chuột, và compositor chờ app vẽ xong mới gửi cỡ mới. tools/resize-check.py [--app CMD]
bar-busy-check.py  Thanh bar trong KWin ảo (không hiện gì), script đóng vai compositor: bấm Super lúc có app mới
                   (theme biểu tượng giả rất lớn) phải mở bảng trong 300 ms. Hai lần bấm lúc luồng chính bị dừng
                   tính một lần, lúc rảnh thì tính hai. tools/bar-busy-check.py [BAR]
hidden-frames.sh   Compositor lồng: cửa sổ ẩn (tab khác ở Desktop 1, desktop khác) vẫn được báo vẽ
                   mỗi giây một lần; thoát 1 nếu không. tools/hidden-frames.sh [COMPOSITOR]
frame-bench.sh     Phiên TRE thật: nhịp khung khi máy bận (vkcube vẽ liên tục; ép CPU, GPU bằng gpuhog.c,
                   hay cả hai, ở cgroup riêng), ghi tre --stats. tools/frame-bench.sh THƯ_MỤC [idle cpu gpu both];
                   bảng so: tools/frame-bench-summary.py THƯ_MỤC... Kết quả: frame-pacing-2026-12-16.md
gpu-pin-trace.sh   Phiên TRE thật, cần root: trace luồng chính (nạp lại buffer GPU từ swap, lật khung ghim
                   framebuffer, ai đánh thức nó). pkexec "$PWD/tools/gpu-pin-trace.sh" THƯ_MỤC [GIÂY]; đọc bằng
                   tools/gpu-pin-trace.py THƯ_MỤC [NGƯỠNG_MS]
```

## Dựng máy ảo (một lần)

```sh
brew install lima
tools/vm-test/setup.sh          # tạo máy ảo tên "ld"
```

Thư mục nhà của Mac được gắn vào máy ảo ở chế độ chỉ đọc, cùng đường dẫn. Code được dựng ra
`~/target` bên trong máy ảo. Sửa code trên Mac xong thì dựng lại:
`limactl shell ld -- ~/Desktop/tre-de/tools/vm-test/t.sh build`.

## Chạy thử

```sh
T=~/Desktop/tre-de/tools/vm-test/t.sh
limactl shell ld -- $T start              # màn hình ảo 1600×1000, tỉ lệ 1 (start 1.5: HiDPI)
limactl shell ld -- $T app foot           # mở foot bên trong compositor
limactl shell ld -- $T key alt+3          # phím chính là Alt khi chạy lồng
limactl shell ld -- $T drag 700 270 900 400   # kéo chuột trái
limactl shell ld -- $T keydown XF86AudioRaiseVolume   # giữ phím (keyup để thả)
limactl shell ld -- python3 ~/Desktop/tre-de/tools/vm-test/fake-mpris.py Thu Playing   # trình phát nhạc giả (MPRIS)
limactl shell ld -- $T shot thu           # chụp → ~/ld-test/thu.png trong máy ảo
limactl copy ld:/home/$USER.guest/ld-test/thu.png /tmp/thu.png
limactl shell ld -- $T log                # nhật ký của compositor
```

**Tự tay thử trên Mac.** Bật màn hình cho máy ảo (một lần):
`limactl stop ld && limactl edit ld --set '.video.display = "vz"' && limactl start ld`. Trên Mac hiện
cửa sổ "Lima: ld" là màn hình của máy ảo. Chạy `limactl shell ld -- $T desktop`: compositor chạy
thật trên màn hình đó (DRM/KMS, libinput, logind; như phiên đăng nhập trên máy thật), bấm vào cửa sổ
để dùng chuột và bàn phím, phím chính là Option (Alt). Sửa code xong thì `$T build` rồi `$T desktop`
để chạy bản mới; `$T desktop stop` trả lại màn hình đăng nhập. Máy ảo không có Wi-Fi, Bluetooth,
loa, pin: thêm `TRE_FAKE_SYSTEM=1` trước `$T start` hay `$T desktop` để trung tâm điều khiển
dùng dữ liệu giả (bấm thử mọi nút, không đụng gì tới máy). `limactl screenshot ld -o anh.png`
chụp màn hình máy ảo.

Màn khoá kiểm tra mật khẩu thật qua PAM: đặt một mật khẩu thử cho người dùng trong máy ảo
(`echo "$USER:matkhauthu" | sudo chpasswd`), rồi `key alt+l`, `type matkhauthu`, `key Return`.

## Giới hạn

- Máy ảo không có GPU thật (vẽ bằng CPU). Với `desktop`, đường chạy trên phần cứng (DRM/KMS,
  libinput, logind) được thử trên card màn hình ảo; card thật (NVIDIA, AMD, Intel), nhiều màn
  hình, chuyển TTY vẫn phải thử trên máy thật.
- Máy ảo là ARM (aarch64), gói pacman là x86_64: hai bản dựng riêng, cùng mã nguồn.
- wtype không dùng được (nó tự tạo bảng phím riêng nên compositor lồng hiểu sai phím); lệnh con
  trỏ của sway cũng không (sway không màn hình không có thiết bị chuột). Vì thế mới có `vkbd`.
