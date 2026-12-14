# Ghi chú cho người (và agent) làm tiếp trên tre-de

## Bài học: UI tự vẽ bằng CPU phải vẽ lại theo thành phần

Bar, trung tâm điều khiển, menu, bảng mức vẽ bằng CPU (textrender) rồi gửi ảnh wl_shm. Vẽ cả một bảng
tốn ~16 ms trên desktop nhưng ~35–51 ms trên máy yếu (HP i5-2450M), dài hơn khoảng cách giữa hai sự
kiện rê chuột. Vụ thanh âm lượng lag trên HP (0.44.1) cho thấy:

- **Mỗi thành phần có state riêng, như composable của Compose.** State nào đổi thì chỉ vẽ lại vùng của
  thành phần đọc state đó và chỉ báo compositor đổi vùng đó (`damage_buffer`). Không vẽ lại cả bảng
  theo mỗi sự kiện. Cách làm sẵn ở `crates/bar/src/ui/panel/mod.rs`: `Component`, `Slot`,
  `redraw_component`; app giữ ảnh đang hiện (`PanelFrame`) và `PanelDirty` (Clean / Components / Full).
- **Một state có thể được đọc ở nhiều chỗ.** Nhiệt độ Night Light hiện ở cả thanh trượt lẫn dòng trạng
  thái "On · 4500K": đổi nhiệt độ phải vẽ lại cả hai thành phần.
- **Vẽ một lần sau loạt sự kiện đang chờ** (`flush_panel` sau `dispatch`), không vẽ trong từng handler.
- **Giá trị người dùng đang kéo là nguồn đúng.** Mức đọc lại từ máy (`wpctl`) hay compositor báo lại giữa
  lúc kéo là mức của lần đặt trước: giữ mức đang kéo thêm 1 giây (`media_hold`, `night_hold`), không để
  nó kéo thanh lùi. Backend báo về không có gì mới thì không vẽ gì.
- **Chỉ vẽ phần thật sự đổi ở mọi nơi:** thanh bar chỉ vẽ lại khi biểu tượng loa đổi nấc; compositor
  chỉ đổi Night Light (thanh bar không hiện nó) thì không vẽ lại thanh bar.

Thêm một thành phần mới: vẽ nó bằng một hàm riêng gọi `p.component(Component::X, y)`, thêm vùng của nó
vào `Slot::rect` (không chạm hàng trên dưới), thêm vào `redraw_component`, và thêm ca vào test
`redrawn_component_matches_full_draw`.

## Kiểm và đo

- **Test đối chiếu từng điểm ảnh:** vẽ riêng một thành phần lên ảnh cũ phải ra đúng như vẽ lại cả bảng
  (cả ảnh BGRA đã bo góc), ở tỉ lệ 1; 1,25; 1,5; 2. Test này bắt được state đọc ở hai chỗ nói trên.
- **Đo trên máy yếu, không chỉ desktop.** Desktop nhanh gấp ~3 lần HP nên lag không lộ ra ở đây. Cách đo
  đã dùng: thêm tạm vòng lặp có `TRE_BENCH` vào `preview_panel` (`crates/bar/src/main.rs`), dựng
  `cargo build --release -p bar`, chép `target/release/bar` sang HP, chạy
  `TRE_BENCH=60 ./bar --preview-panel /tmp/p.png --scale 1`, xong thì bỏ đoạn đo (không commit).
- Số đo ở 0.44.1 trên HP: vẽ cả bảng ~35 ms, vẽ riêng thanh âm lượng 1,6 ms (gồm chép ảnh gửi
  compositor), bo góc cả bảng 1,5 ms (trước là 16,8 ms vì tính khoảng cách cho từng điểm ảnh).

## Nhiều màn hình (0.49.1, 0.50.0)

- **Báo vẽ (frame callback) chỉ từ màn hình chính của bề mặt.** `Comp::send_frames(output)` chạy sau
  mỗi lần vẽ của *từng* màn hình. Cửa sổ chỉ nhận báo vẽ từ màn hình chính của nó
  (`surface_primary_scanout_output`, Smithay ghi lại sau mỗi lần vẽ ở `presentation_feedback`), cửa sổ
  không hiện ở đâu thì mỗi giây một lần (`send_idle_frames` trong `every_second`: màn hình đứng yên thì
  không có lần vẽ nào để báo theo, app bị che kín chờ báo vẽ mãi). Trước 0.49.1 mọi cửa sổ được báo sau lần vẽ của mọi màn hình:
  laptop 60 Hz + màn ngoài 75 Hz thì video trên màn ngoài nhận ~135 lần báo/giây lệch nhịp, Brave vẽ theo
  nhịp đó và video giật (trace 13-12: commit của Brave cách nhau 0–10 ms khi cả hai màn bật, đều 13,4 ms
  khi tắt màn laptop). Tắt một màn hình thì phải `forget_primary_output`, không thì cửa sổ đang "thuộc"
  màn hình 75 Hz đã tắt chỉ còn 1 khung/giây (Smithay chỉ đổi sang màn hình tần số thấp hơn khi diện
  tích hiện ở đó gấp đôi). Backend lồng (winit) phải tự `update_primary_outputs` sau mỗi lần vẽ.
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
