# Phím tắt

[← README](../README.md)

| Phím | Việc |
|---|---|
| `Super` (bấm rồi thả, không kèm phím nào) | Mở / đóng menu ứng dụng (như nút `+` trên thanh bar). Khi thanh bar đang ẩn: mở / đóng bảng gộp giữa màn hình |
| `Super+Shift+F` | Ẩn / hiện thanh bar ở cả ba desktop ([chế độ không thanh bar](bar.md#chế-độ-không-thanh-bar)) |
| `Super+Space` | Không dùng: để cho bộ gõ (fcitx5 đổi tiếng Việt / tiếng Anh, như bên KDE) |
| `Super+Enter` hoặc `Ctrl+Alt+T` | Mở terminal: tre-term ([Terminal](session.md#terminal)); không mở được thì konsole (`terminal =` trong cấu hình để chọn khác) |
| `Super+E` | Mở trình quản lý tệp: tre-filemanager |
| `Super+1` / `Super+2` / `Super+3` | Desktop 1 / 2 / 3; một viên nhỏ ghi desktop vừa sang hiện một giây |
| `Super+Shift+1` / `2` / `3` | Chuyển cửa sổ đang chọn sang Desktop 1 / 2 / 3 |
| `Super+Shift+4` | Chuyển cửa sổ đang chọn sang màn hình khác (khi cắm nhiều màn hình) |
| `Super+M` | Chuyển cửa sổ sang desktop kế tiếp (1 → 2 → 3 → 1) |
| `Super+W` hoặc `Super+Q` | Đóng cửa sổ |
| `Alt+Tab` | Về cửa sổ vừa dùng trước đó trên desktop đang xem; giữ Alt bấm Tab tiếp để lùi xa hơn, `Alt+Shift+Tab` đi ngược lại |
| `Super+mũi tên` | Chuyển tab (Desktop 1), chuyển ô (Desktop 2), cửa sổ trước/sau (Desktop 3) |
| `Super+kéo chuột trái` | Desktop 2: kéo cửa sổ sang ô khác (thả giữa ô để đổi chỗ, sát mép ô để chia ô đó). Desktop 3: di chuyển cửa sổ (nắm ở đâu cũng được) |
| `Super+Shift+kéo chuột trái` | Desktop 3: chia đôi màn hình như KDE: cửa sổ vào nửa có con trỏ, cửa sổ dưới con trỏ sang nửa kia (thả lên cửa sổ đang nửa màn hình thì chia đôi nửa đó). Kéo thanh tiêu đề rồi giữ Shift cũng được |
| `Super+kéo chuột phải` | Desktop 3: đổi cỡ từ góc/mép gần con trỏ nhất |
| `Super+Shift+mũi tên` | Desktop 2: đổi chỗ cửa sổ với ô bên cạnh. Desktop 3: xếp cửa sổ nửa trái/phải, phóng to, ghép thành một phần tư, thôi xếp |
| `Super+Ctrl+mũi tên` | Desktop 2: đổi cỡ ô đang chọn (khe gần nhất dời theo mũi tên, mỗi lần 5%) |
| `Super+R` | Desktop 2: chia đều các ô |
| `Super+T` | Desktop 2: đổi kiểu chia (thông minh / một ô chính và một cột) |
| `Super+F` | Desktop 2: ô đang chọn tạm chiếm cả màn hình, bấm lại để về các ô như cũ. Desktop 3: phóng to / thu về |
| `Super+V` | Mở / đóng lịch sử clipboard (như KDE) |
| `Super+L` | Khoá màn hình |
| `Super+Shift+L` | Khoá rồi tắt màn hình (chạy cả khi đang ở màn khoá) |
| `Print` | Mở Spectacle (trình chụp màn hình của KDE) |
| `Shift+Print` / `Super+Print` | Chụp cả màn hình / cửa sổ đang chọn |
| `Super+Shift+S` | Chụp một vùng (kéo chọn) |
| `Super+Ctrl+=` / `Super+Ctrl+-` / `Super+Ctrl+0` | Phóng to / thu nhỏ / về tỉ lệ mặc định |
| `Super+P` | Chọn chế độ khi cắm nhiều màn hình |
| `Ctrl+Shift+Esc` | Trình quản lý tiến trình (`tre-taskman`) |
| `Super+Shift+E` hoặc `Ctrl+Alt+Backspace` | Thoát phiên (không dùng được khi đang khoá) |
| `Ctrl+Alt+F2`… | Sang TTY khác (khi bị kẹt, kể cả lúc đang khoá) |

Khi chạy lồng trong một desktop khác, phím chính là `Alt` thay cho `Super` (`--mod super` để giữ `Super`).
`Alt+Tab` thì phím nào cũng được.

Phím trong bảng gộp và trung tâm điều khiển: [Thanh bar](bar.md#chế-độ-không-thanh-bar). Phím âm lượng, độ
sáng, phát nhạc: [Trung tâm điều khiển](control-center.md#phím-âm-lượng-và-độ-sáng).

## Đổi phím tắt

Thêm dòng `bind.<tổ hợp> = <việc>` vào `~/.config/tre/config` ([Cấu hình](config.md)):

```text
bind.Super+B = run brave            # chạy lệnh, như mở app từ menu ứng dụng
bind.Super+G = zoom                 # một việc có sẵn, theo tên trong bảng dưới
bind.Super+M = none                 # bỏ phím tắt có sẵn, phím gửi cho app
```

Lưu file là ăn ngay, không cần đăng nhập lại. Dòng sai bị bỏ qua và ghi vào `session.log`; lúc lưu file thì
TRE còn báo bằng thông báo trên màn hình.

- **Phím bổ trợ:** `Super`, `Ctrl` (hay `Control`), `Alt`, `Shift`; hoa thường, thứ tự tuỳ ý. `Super` là phím
  chính (chạy lồng thì là `Alt`). Phải khớp đúng: phím đặt cho `Super+B` không chạy khi bấm `Super+Alt+B`.
- **Tên phím:** tên XKB (`b`, `4`, `F5`, `Print`, `Left`, `space`, `XF86Calculator`…), thêm `Enter` và `Esc`;
  hoa thường như nhau. Dấu `=` viết là `equal`. Ký hiệu phải giữ Shift mới gõ ra thì ghi cách nào cũng được:
  `Super+plus`, `Super+Shift+plus` hay `Super+Shift+equal`. Phím số bên phải khi bật NumLock: `KP_1`…
- **Việc:** một tên trong bảng dưới, `run <lệnh>`, hoặc `none`. Lệnh chạy qua `sh -c`; dấu `#` trong dòng là
  bắt đầu ghi chú.
- Hai dòng cùng tổ hợp thì dòng sau thắng. Đặt một việc cho phím mới không bỏ phím cũ của nó: muốn bỏ thì
  thêm dòng `none` cho phím cũ. Vài phím có sẵn chạy cả khi giữ thêm Shift hay Alt (`Super+Shift+M` như
  `Super+M`): muốn bỏ hẳn thì thêm một dòng `none` cho mỗi tổ hợp.
- `switch-window` đi xa hơn hai cửa sổ chỉ khi tổ hợp có `Super` hay `Alt` (giữ phím đó, bấm tiếp).

| Tên | Việc | Phím có sẵn |
|---|---|---|
| `desk-1`, `desk-2`, `desk-3` | Sang Desktop 1 / 2 / 3 | `Super+1` `2` `3` |
| `move-to-desk-1`, `move-to-desk-2`, `move-to-desk-3` | Chuyển cửa sổ sang Desktop 1 / 2 / 3 | `Super+Shift+1` `2` `3` |
| `move-to-next-desk` | Chuyển cửa sổ sang desktop kế tiếp | `Super+M` |
| `move-to-screen` | Chuyển cửa sổ sang màn hình khác | `Super+Shift+4` |
| `terminal` | Mở terminal | `Super+Enter`, `Ctrl+Alt+T` |
| `files` | Mở trình quản lý tệp | `Super+E` |
| `taskman` | Trình quản lý tiến trình | `Ctrl+Shift+Esc` |
| `close` | Đóng cửa sổ | `Super+W`, `Super+Q` |
| `focus-left`, `focus-right`, `focus-up`, `focus-down` | Chuyển tab / ô / cửa sổ | `Super+mũi tên` |
| `move-left`, `move-right`, `move-up`, `move-down` | Đổi chỗ ô (Desktop 2), xếp cửa sổ (Desktop 3) | `Super+Shift+mũi tên` |
| `resize-left`, `resize-right`, `resize-up`, `resize-down` | Đổi cỡ ô (Desktop 2) | `Super+Ctrl+mũi tên` |
| `zoom` | Ô chiếm cả màn hình / phóng to | `Super+F` |
| `toggle-bar` | Ẩn / hiện thanh bar | `Super+Shift+F` |
| `switch-window`, `switch-window-back` | Về cửa sổ vừa dùng / đi ngược lại | `Alt+Tab`, `Alt+Shift+Tab` |
| `equalize` | Chia đều các ô | `Super+R` |
| `toggle-tiling` | Đổi kiểu chia ô | `Super+T` |
| `lock` | Khoá màn hình | `Super+L` |
| `screen-off` | Khoá rồi tắt màn hình | `Super+Shift+L` |
| `scale-up`, `scale-down`, `scale-reset` | Phóng to / thu nhỏ / tỉ lệ mặc định | `Super+Ctrl+=` `-` `0` |
| `display-mode` | Chọn chế độ nhiều màn hình | `Super+P` |
| `clipboard` | Lịch sử clipboard | `Super+V` |
| `screenshot`, `screenshot-screen` | Mở Spectacle / chụp cả màn hình | `Print`, `Shift+Print` |
| `screenshot-window`, `screenshot-area` | Chụp cửa sổ đang chọn / một vùng | `Super+Print`, `Super+Shift+S` |
| `quit` | Thoát phiên | `Super+Shift+E` |

Không đổi được:

- `Ctrl+Alt+F1`…`F12` và `Ctrl+Alt+Backspace` (lối thoát khẩn cấp).
- Phím gõ ra ký tự (chữ, số, dấu, `space`, `Enter`, `Esc`, `Tab`, `Backspace`) không kèm `Super`, `Ctrl` hay
  `Alt`. `F1`…`F12`, `Print`, phím `XF86…` thì để trần được (mũi tên, `Home`, `End` cũng được, app sẽ mất phím đó).
- `Super` bấm một mình (mở menu ứng dụng) chưa đổi được.
- Lúc màn hình đang khoá và ở màn hình đăng nhập, phím tự đặt không chạy.

Phải đăng nhập lại mới ăn: file cấu hình là liên kết (dotfiles) mà sửa file đích; thư mục `~/.config/tre` bị
đổi tên hay xoá rồi tạo lại; xoá hẳn file cấu hình (muốn bỏ phím tự đặt thì xoá các dòng `bind.`).
