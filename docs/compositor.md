# Compositor

[← README](../README.md)

Compositor là phần quản lý cửa sổ thật: nhận cửa sổ từ app, quyết định vị trí và kích thước, vẽ lên màn hình,
chuyển bàn phím/chuột cho đúng app. Tự viết trên Smithay; khi cần sẽ tham khảo code của niri.

Đã có:

- Hai backend: chạy lồng trong một cửa sổ (winit) để phát triển, hoặc chạy thẳng trên phần cứng
  (udev: DRM/KMS, libinput, libseat) như một desktop thật, tự vẽ con trỏ theo theme xcursor. Phiên
  mở trên một VT chưa hiện thì chờ tới lượt rồi mới lấy màn hình. Đã chạy trên máy thật: laptop HP,
  Intel HD Graphics 3000 (2011), màn 1366×768.
- Gõ tiếng Việt qua input-method v2 + virtual-keyboard (fcitx5 cần cả hai) và text-input v3; app
  X11 qua xwayland-satellite; app vẽ bằng GPU qua dmabuf.
- App X11 mở khi cần, như niri (`services/xwayland.rs`): lúc vào phiên compositor chỉ giữ số DISPLAY
  và mở sẵn socket X11; app X11 đầu tiên kết nối thì mới mở xwayland-satellite (đưa nó socket đã mở,
  `-listenfd`), chép tài nguyên Xft vào rồi bảo fcitx5 nối vào X (D-Bus `OpenX11Connection`, để app
  X11 gõ được qua XIM). fcitx5 vì thế được mở không kèm `DISPLAY`: thấy `DISPLAY` là nó nối vào X ngay
  và Xwayland lại mở luôn lúc vào phiên. Không dùng app X11 thì không tốn RAM cho Xwayland (đo trên
  lapHP: xwayland-satellite và Xwayland khoảng 85 MB). xwayland-satellite thoát thì chờ app X11 kế
  tiếp; bản cũ hơn 0.7 (chưa có `-listenfd`) thì mở ngay lúc vào phiên như trước.
- Gói kèm một bản xwayland-satellite có vá (`/usr/lib/tre/xwayland-satellite`, dùng trước bản trong
  `PATH`; bản vá và lý do ở `packaging/xwayland-satellite/`). Bản gốc bỏ qua yêu cầu phóng to
  (`_NET_WM_STATE_MAXIMIZED_*`) và thu nhỏ (`WM_CHANGE_STATE`) của app X11, nên nút phóng to / thu
  nhỏ do app X11 tự vẽ (Android Studio, app JetBrains…) không làm gì ở Desktop 3. Bản vá chuyển
  chúng thành yêu cầu xdg-shell, báo lại trạng thái phóng to cho app, và đọc trạng thái phóng to app
  ghi sẵn trước khi hiện cửa sổ (Android Studio mở lại phóng to như lần trước).
- presentation-time: báo app khung hình của nó lên màn hình lúc nào và chu kỳ làm mới bao nhiêu, theo
  mốc vblank của phần cứng. Chromium, Electron (Brave, Slack, VS Code…) dựa vào đó để vẽ đúng nhịp
  màn hình; thiếu thì chúng vẽ 60 hình/giây cả trên màn 100 Hz và chuyển động bị giật.
- Chỉ vẽ khi có thay đổi (app vẽ khung mới, bàn phím/chuột, thanh bar ra lệnh, xếp lại cửa sổ…),
  tối đa theo tần số quét của màn hình; không ai làm gì thì compositor không tốn CPU.
- Desktop 1 và Desktop 2 xếp cửa sổ bằng `layout::Tabs` và `layout::TileTree`.
- Nút thu nhỏ của app: cửa sổ tự do (Desktop 3, lớp nổi) ẩn đi, bấm tab trên thanh bar để hiện lại;
  ở Desktop 1 chuyển sang tab dùng gần nhất (tab vẫn ở trên thanh bar); một ô ở Desktop 2 hay tab
  duy nhất thì cửa sổ vẫn hiện. App như Brave, Slack không còn đứng hình sau khi bấm thu nhỏ.
- App xin phóng to trước khi cửa sổ hiện (nhớ lần trước đang phóng to): ở Desktop 3 cửa sổ mở phóng to
  sẵn, bỏ phóng to thì về một cỡ vừa phải (`state/desks.rs`, `maximize_on_place`).
- Desktop 3 xếp bằng `layout::Floating`: cửa sổ chồng lên nhau, bấm để đưa lên trên, kéo di chuyển
  và đổi cỡ (theo yêu cầu của app hoặc phím chính + chuột), kéo mép trái/trên thì mép đối diện đứng
  yên, phóng to / thu nhỏ, nhớ chỗ khi chuyển đi rồi quay lại.
- Thanh tiêu đề và viền do compositor vẽ (`state/decor.rs`, `render/decorations.rs`, `ui/titlebar.rs`)
  cho app dùng xdg-decoration: ảnh
  vẽ bằng textrender đúng tỉ lệ màn hình, chỉ vẽ lại khi tên hay trạng thái đổi; chen vào đúng thứ
  tự chồng khi ghép cảnh (`render/elements.rs`). Con trỏ đổi hình (co giãn, di chuyển) cả trên máy thật, lấy
  từ theme xcursor.
- Xếp cửa sổ tự do vào ô (`layout::Snap`: phóng to, nửa, một phần tư) bằng cách kéo chạm mép hoặc
  bằng phím, có khung xem trước; ô tính lại theo vùng màn hình mỗi lần (đổi tỉ lệ, bar đổi cỡ vẫn
  khít); mép dính; đặt cửa sổ mới vào chỗ ít đè nhất.
- Báo app biết nó đang được xếp sát cạnh (tiled) để app bỏ bóng đổ, bo góc; app vẫn chừa chỗ cho bóng đổ thì cắt phần đó
  (`render/elements.rs`).
- Bấm chuột vào cửa sổ để chọn.
- Kéo khe giữa hai ô ở Desktop 2 để đổi tỉ lệ (vùng bắt rộng 3 px mỗi bên chỗ hai ô giáp nhau):
  con trỏ đổi thành mũi tên co giãn, khe hiện vạch xanh, cửa sổ hai bên co giãn ngay khi kéo (mỗi ô giữ tối thiểu 120 px). Bấm đúp vào khe để chia
  đều hai ô đó. Đổi cỡ bằng phím (`layout::TileTree::resize_dir`), đổi chỗ hai ô (`swap_dir`), kéo
  cửa sổ sang ô khác (`drop_target` / `apply_drop`, kéo bằng `input::grabs::TileMoveGrab`), phóng to
  tạm một ô (`Desks::zoomed`: app được báo trạng thái maximized), viền quanh ô đang chọn
  (`render::decorations::TileRing`, vẽ đè lên mép trong của ô).
- Menu của app (chuột phải, menu thả xuống) giữ chuột và bàn phím: bấm ra ngoài thì menu đóng,
  phím mũi tên và Enter đi vào menu.
- Xin app không tự vẽ thanh tiêu đề và viền (xdg-decoration, chế độ server-side) để các ô gọn.
  App GTK vẫn tự vẽ, nhưng bỏ bóng đổ và bo góc nhờ trạng thái tiled. App nói rõ muốn tự vẽ
  (client-side: Chromium, Brave, Electron có thanh tiêu đề riêng) thì được tự vẽ, như KWin.
- Layer-shell: thanh bar giữ riêng dải trên cùng, cửa sổ xếp vào phần còn lại (tính từ vùng
  bar giữ, không cố định). Không có bar thì cửa sổ dùng cả màn hình.
- IPC cho bar: compositor mở socket `$XDG_RUNTIME_DIR/tre-<wayland>.sock`, đặt đường dẫn
  vào biến `TRE_SOCKET`, gửi danh sách cửa sổ mỗi khi có thay đổi (mở, đóng, đổi tiêu đề,
  đổi desktop) và nhận lệnh từ bar: chuyển desktop, chọn cửa sổ, đóng cửa sổ, mở terminal.
- Tự mở thanh bar nằm cạnh file chạy của compositor. Thanh bar sập (hay bị tắt) thì mở lại ngay;
  sập liên tục ngay sau khi mở thì chờ lâu dần (1, 2, 4… tối đa 30 giây). Chương trình mở từ
  compositor (terminal, màn khoá, autostart) thoát thì được dọn, không thành tiến trình zombie.
- HiDPI: tỉ lệ tự đoán theo cỡ màn hình hoặc đặt trong cấu hình, đổi được lúc đang chạy; báo cho app
  qua fractional-scale (tỉ lệ lẻ) và preferred_buffer_scale (tỉ lệ nguyên); con trỏ và vạch trên
  khe vẽ đúng cỡ ở mọi tỉ lệ.
- Toàn màn hình (xdg-shell fullscreen: video, F11 trong trình duyệt, lớp phủ chọn vùng của
  Spectacle): cửa sổ phủ cả màn hình, che thanh bar (phím Super mở bảng gộp, bảng âm lượng vẫn hiện), các
  cửa sổ khác của desktop đó tạm ẩn mà không bị đổi cỡ, bàn phím vào cửa sổ đó.
- Cửa sổ mới chỉ được xếp vào chỗ ở lần commit đầu, khi đã biết nó là hộp thoại, cửa sổ cỡ cố
  định hay xin toàn màn hình: các ô khác ở Desktop 2 không co lại rồi giãn ra.
- App mở cửa sổ đúng cỡ màn hình (bộ ArtCraft: GridCraft, WordCraft… lấy cỡ màn hình làm cỡ mặc
  định): ở Desktop 3 cửa sổ được phóng to cho vừa phần dưới thanh bar; cửa sổ chỉ to hơn một chiều
  thì được xin thu lại cho vừa, như KWin. Riêng app X11, xwayland-satellite xin toàn màn hình cho
  mọi cửa sổ mở ra đúng cỡ màn hình (kiểu toàn màn hình của game X11 cũ). Như KWin, compositor chỉ
  coi cửa sổ không viền là toàn màn hình; cửa sổ X11 xin có viền thì được phóng to, vẫn có thanh
  tiêu đề và thanh bar (`wayland/xdg_shell.rs`, `keeps_initial_fullscreen`).
- xdg-toplevel-tag: nhận nhãn cửa sổ app gửi (chưa dùng). Phải có vì KWindowSystem 6.31 gửi nhãn
  mà không kiểm compositor có giao thức này không: thiếu nó Spectacle chết lúc mở màn chọn vùng.
- pointer-gestures: chuyển cử chỉ touchpad (vuốt, chụm, giữ của libinput) cho app đang nhận con trỏ
  (0.64.4); TRE không gán cử chỉ nào cho việc riêng. Cử chỉ vừa bật màn hình thì bỏ cả cử chỉ, như phím
  đánh thức màn hình. Phải có global vì Gwenview 26.12 luôn tạo đối tượng của
  giao thức này: thiếu nó Gwenview chết (SIGSEGV) khi đóng cửa sổ hay sang ảnh khác (0.64.3).
- xdg-activation: app xin đưa cửa sổ ra trước thì sang desktop chứa nó và chọn nó, nhưng chỉ khi
  người dùng vừa làm gì cho nó: mở app từ menu ứng dụng, bấm biểu tượng của app ở khay (hay mục
  trong menu của nó), bấm thông báo của nó, hoặc app xin bằng cú bấm / phím trong lúc đang được
  dùng; để app không tự giành bàn phím (`domain/activation.rs`). Bấm khay thì chỉ app có biểu tượng đó
  được ra trước (từ 0.64.12; app X11, Flatpak không khớp được tiến trình thì vẫn cho mọi app trong 3
  giây). Bấm tab hay desktop trên thanh bar
  không cho app nào quyền gì: trước 0.64.5 mọi cú bấm vào thanh bar cho mọi app 3 giây, nên bấm tab
  khác để rời Telegram rồi có tin mới là màn hình nhảy về Telegram. Mỗi lần app xin (cho hay không,
  vì sao) được ghi vào `session.log` (dòng "Kích hoạt: …").
- Khoá màn hình qua ext-session-lock: chỉ báo "đã khoá" khi mọi màn hình đã hiện khung che kín; chỉ
  chương trình đang giữ khoá mới mở được (chương trình khác xin mở hộ hoặc xin hiện màn khoá giả thì
  bị ngắt kết nối); tự khoá khi không dùng máy, tôn trọng idle-inhibit.
- Clipboard: data-device, primary selection (dán bằng nút giữa chuột), ext-data-control và
  wlr-data-control cho trình quản lý clipboard. App giữ clipboard thoát thì báo ngay cho mọi bên là
  clipboard trống (Smithay chỉ biết khi focus đổi), để thanh bar đặt lại thứ mới nhất.
- Night Light: bảng gamma của card cho mọi màn hình (`state/night.rs`, luật ở
  `domain/night_light.rs`: lịch, giờ mặt trời mọc/lặn, màu theo nhiệt độ), đặt lại khi cắm màn
  hình hay quay lại từ TTY khác, trả màu gốc khi nhường màn hình.

Dựng và chạy thử: [Phát triển](development.md). Việc còn lại: [Hạn chế và việc tiếp theo](roadmap.md).
