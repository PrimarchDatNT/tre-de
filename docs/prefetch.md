# Đọc trước (tre-prefetch)

[← README](../README.md)

Chỉ có tác dụng trên máy có ổ cứng quay; ổ SSD thì dịch vụ thôi ngay.

## Đọc trước lúc vào phiên

Dịch vụ `tre-prefetch.service`, bật sẵn. Máy có ổ cứng quay vào phiên lần đầu sau khi bật
chậm vì đĩa còn nguội: compositor, thanh bar, app tự khởi động, font… mỗi thứ đọc vài chục file rải khắp đĩa,
mỗi lần nhảy đầu đọc mất 10–20 ms. Còn lúc màn đăng nhập chờ gõ mật khẩu thì đĩa rảnh.

Lần khởi động đầu, dịch vụ ghi lại (fanotify) các file được mở từ lúc các ổ đĩa đã gắn (trước 0.42.0: từ lúc
màn đăng nhập lên) tới 90 giây sau khi vào phiên, rồi hỏi `mincore` đoạn nào của mỗi file đang nằm trong bộ
nhớ đệm.

Từ 0.42.0 file do màn hình đăng nhập mở (tiến trình của user màn đăng nhập, trước khi vào phiên) vào một phần
riêng, đọc trước tiên, và dịch vụ chạy ngay khi các ổ đĩa đã gắn (khoảng giây 10 trên lapHP) thay vì sau
display-manager (giây 28): trên lapHP màn đăng nhập chạy ở giây 35 rồi chờ nạp driver đồ hoạ (Mesa, LLVM
khoảng 220 MB, ánh xạ nên đọc từng mẩu khi cần) 16 giây, hiện ở giây 56. Với 0.42.0 (cùng lúc chỉnh riêng trên
lapHP: màn đăng nhập thôi chờ mạng, hai dịch vụ của người dùng chạy sẵn từ lúc bật máy dời ra sau 2 phút): màn
đăng nhập chạy ở giây 30, nạp driver 9 giây, hiện ở giây 40; vào phiên thì thanh bar hiện sau 1,7 giây thay vì
5,2. Từ 0.42.2 phần của màn hình đăng nhập được đọc ở mức ưu tiên đọc đĩa thường (màn đăng nhập đang chờ chính
các file đó), phần còn lại vẫn ở mức thấp nhất.

Bộ nhớ đệm có nhiều hơn phần chương trình cần: kernel đọc dư quanh mỗi chỗ được đọc (file ánh xạ: cả
`read_ahead_kb` quanh trang cần), file đã nằm sẵn trong RAM thì `mincore` thấy cả file. Nên từ 0.40.0, trong
lúc ghi, dịch vụ xem bảng trang của các tiến trình (`/proc/PID/pagemap`): trang thuộc vùng ánh xạ của một file
mà không tiến trình nào chạm tới thì không vào gói (trang đọc bằng `read`, và 64 KB đầu file, giữ như cũ). Đo
trên lapHP: gói Brave cũ 761 MB, các tiến trình của Brave chỉ ánh xạ 362 MB trong đó; `code --list-extensions`
ghi với đĩa nguội (lúc Brave, Zed đang mở): gói cũ 288 MB, gói mới 124 MB, đọc trước xong trong 3,5–4,6 giây
thay vì 7,3–7,6, app xong lúc 5,2–6,3 giây thay vì 7,7–8,1 (không đọc trước: 5,2 giây, app tự đọc 196 MB, phần
lớn tuần tự).

Các lần sau, lúc màn đăng nhập lên, nó đọc trước các đoạn đó: file cần sớm trước (tới 10 giây, 10–30 giây, sau
đó), trong mỗi phần thì mở file theo thứ tự inode và đọc theo vị trí trên đĩa (FIEMAP), để đầu đọc đi một
chiều; ở mức ưu tiên đọc đĩa thấp nhất, từng đợt nhỏ, nên không làm chậm việc khác.

Từ 0.64.0 file đã đổi kể từ lúc ghi vẫn được đọc, theo các đoạn của lần ghi (bản mới của chương trình thường
cùng bố cục); trước đó bị bỏ qua, nên sau khi cài tre-desktop mới `tre` và `tre-bar` (18 MB trên lapHP) bị đọc
nguội ở mọi lần bật máy. Và lúc khởi động dịch vụ vừa đọc trước vừa ghi lại phiên đó: gói có file đã đổi hay
không còn, hoặc cũ hơn 30 ngày, thì lưu luôn bản ghi mới. Trước đó gói chỉ bị xoá khi đổi quá một phần tư, lần
khởi động sau mới ghi mà không có gì để đọc trước: đo trên lapHP, thanh bar hiện sau 3,5 giây (gói cũ) rồi 3,9
giây (lần ghi), có gói mới thì 1,0 giây sau khi compositor chạy; lần khởi động đầu sau khi cài 0.64.0 (30 file
đã đổi, 73,5 MB, vẫn đọc) thì 1,3 giây.

Từ 0.64.1 file do chương trình khác màn hình đăng nhập mở lần đầu hơn 10 giây trước khi vào phiên (dịch vụ
chạy nền từ lúc bật máy) chỉ vào gói nếu được mở lại sau khi vào phiên: trên lapHP, vào phiên 7 phút sau khi
bật máy, Hermes (322 MB), nhật ký hệ thống (106 MB) và tailscaled (29 MB) đã chiếm phần đọc trước tới 10 giây
sau khi vào phiên (675 MB thay vì 198 MB).

Từ 0.64.2: ghi cùng lúc với đọc trước thì với file đọc bằng `read()` không phân biệt được đoạn phiên đọc với
đoạn vừa đọc trước, nên đoạn thừa của gói cũ được ghi lại mãi; gói lớn hơn 1,25 lần cỡ ở lần ghi nguội gần
nhất (`/var/lib/tre/prefetch/cold-bytes`) thì lần khởi động đó không đọc trước mà ghi nguội, từ 0.64.12 nhiều
nhất một lần mỗi 7 ngày: cỡ gói còn tuỳ phiên mở gì (trên lapHP Hermes, ~330 MB, tự chạy ở giây 120: đăng nhập
quanh lúc đó thì gói 598–630 MB, đăng nhập ở giây 480 thì 284 MB), nên trước đó cứ hai lần bật máy lại một lần
không được đọc trước.

Máy tự đăng nhập vẫn ghi được gói lúc khởi động (kiểm "phiên bắt đầu trước lúc ghi" chỉ áp dụng khi máy đã
khởi động xong), và file màn đăng nhập mở trước lần hỏi logind đầu tiên vẫn vào phần của màn đăng nhập.

Phần đọc trước nằm trong bộ nhớ đệm (cột `buff/cache` của `free`), kernel bỏ được bất cứ lúc nào, nên không
chiếm RAM của app; nhưng máy đang thiếu RAM thì đọc thêm chỉ đẩy ra những thứ đang được dùng. Nên từ 0.40.0
mỗi lần đọc trước (lúc vào phiên và lúc mở app) đọc nhiều nhất nửa phần RAM còn dùng được (`MemAvailable`) lúc
bắt đầu, file cần sớm nhất trước; không đọc, hay dừng giữa chừng (kiểm trước mỗi đợt 8 MB), khi RAM còn dùng
được dưới một phần tám RAM hay áp lực RAM (PSI `some avg10`) từ 5% trở lên. Lý do được ghi cuối dòng báo cáo
trong nhật ký của dịch vụ.

Gói lớn nhất một phần tư RAM (tối đa 1,5 GB), ở `/var/lib/tre/prefetch` (chỉ root đọc được). Ổ chứa `/` không
phải ổ quay (SSD) thì dịch vụ thôi ngay. `sudo tre-prefetch status` xem gói và lần đọc trước gần nhất, `sudo
tre-prefetch forget` để lần sau ghi lại; tắt hẳn: `sudo systemctl disable tre-prefetch`.

Trên lapHP (ổ 5400 vòng), giả lập vào phiên với đĩa nguội: thanh bar hiện sau 12,1 giây, có đọc trước thì 2,0
giây; tre-term mở xong lúc 9,2 giây, có đọc trước thì 2,6 giây. Đọc trước 1 GB mất khoảng 30 giây. Cách này
trước đây có ở systemd-readahead, ureadahead (Ubuntu), Windows Prefetch.

Mỗi lần `readahead` kernel chỉ đọc tới `read_ahead_kb` (hay `max_sectors_kb`) của ổ, phần thừa bỏ đi, nên từ
0.39.0 đoạn dài được đọc từng phần (trước đó một file 322 MB chỉ được đọc 8 MB đầu; từng phần 2 MB thì đủ 322
MB trong 4,9 giây trên lapHP).

## Đọc trước lúc mở app

`tre-prefetch apps`, socket `tre-prefetch-apps.socket`, bật sẵn. Gói lúc vào phiên chỉ có những gì được đọc
trong 90 giây đầu; app mở sau đó (trình duyệt, editor) lần đầu sau khi bật máy vẫn đọc nguội hàng trăm MB.

Mở app từ menu ứng dụng thì compositor gửi `launch PID APP` (APP: tên file .desktop) vào
`/run/tre-prefetch.sock`; systemd mở dịch vụ khi có tin, rảnh 10 phút thì nó thoát. App chưa có gói thì dịch
vụ ghi lại các file tiến trình đó và con cháu của nó đọc trong 30 giây đầu (fanotify, cộng file chúng ánh xạ,
xem mỗi giây); có gói thì đọc trước theo gói ngay lúc app đang khởi động, theo thứ tự trên đĩa, ở mức ưu tiên
đọc đĩa bình thường. Gói ở `/var/lib/tre/prefetch/apps/APP`, lớn nhất một phần tám RAM (tối đa 768 MB); app
được cập nhật (quá một phần tư file đổi, tính theo số file hay số byte; file đổi vẫn được đọc theo gói cũ) hay
gói cũ hơn 30 ngày thì lần mở sau ghi lại. Dịch vụ chỉ nhận tin về tiến trình của chính người gửi.

Từ 0.41.0 dịch vụ còn đếm số lần mở mỗi app (`/var/lib/tre/prefetch/launches`, điểm giảm một nửa sau mỗi 7
ngày; gói ghi trước khi có sổ thì tính như một lần mở lúc ghi): lúc khởi động, đọc xong gói lúc vào phiên thì
`tre-prefetch.service` đọc tiếp gói của các app hay mở (điểm từ 0,5, tức mở trong khoảng 7 ngày qua), app hay
mở nhất trước, cùng mức ưu tiên thấp nhất, tổng cộng với gói lúc vào phiên không quá giới hạn của gói lúc vào
phiên.

Từ 0.41.1 gói các app đó được đọc ngay sau phần cần trong 30 giây đầu sau khi vào phiên, trước phần còn lại:
trên lapHP người dùng mở Brave 43 giây sau khi đăng nhập (giây 122 sau khi bật máy), lúc đó 0.41.0 mới đọc
xong gói lúc vào phiên (498 MB), tre-filemanager và Zed, gói Brave (501 MB) vừa bắt đầu, nên Brave vẫn phải
chờ đĩa 32 giây. Gói lúc vào phiên chỉ có những gì được đọc trong 90 giây đầu của lần ghi: lần ghi trên lapHP
Brave mở ở giây 330 nên không vào gói, lần khởi động sau mở Brave ở giây 133 thì phải đọc nguội gói 519 MB của
nó (28 giây) đúng lúc chờ, trong khi gói cũ (có Brave) đã đọc xong từ trước.

Từ 0.44.0 terminal mở bằng phím tắt (Super+Enter, Ctrl+Alt+T) hay nút terminal trên thanh bar cũng được báo,
gói tên theo chương trình (`tre-term`) và gồm cả shell cùng những gì shell nạp lúc mở (tiến trình con của
terminal); trước đó chỉ app mở từ menu mới có gói. Trên lapHP zsh (manjaro-zsh-config, zoxide, fzf) mất
0,7–1,0 giây khi file còn nguội, 0,1 giây khi đã trong RAM; tre-term 28,6 MB.

`sudo tre-prefetch status` liệt kê cả gói của từng app và các app sẽ được đọc trước lúc khởi động, `sudo
tre-prefetch forget APP` (hay `--apps`) để ghi lại; launcher khác báo được bằng `tre-prefetch launch PID APP`.

Trên lapHP, đĩa nguội (file của app đẩy khỏi bộ nhớ đệm trước mỗi lần): Brave headless đọc xong lúc 10,2–11,3
giây, có đọc trước thì 7,3–8,7 giây (Brave tự đọc 112–118 MB thay vì 362 MB); `code --list-extensions` 5,0
giây thành 3,8–4,3 giây. Lợi ít với app mà file lớn đã liền trên đĩa (Brave: 322 MB trong 9 đoạn), vì đọc
nguội cũng gần như tuần tự; đọc trước xong rồi mới mở thì Brave khởi động trong 3,4 giây, nhưng tổng thời gian
không ngắn hơn.
