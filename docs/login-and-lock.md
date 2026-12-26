# Đăng nhập, khoá và tắt màn hình

[← README](../README.md)

<p><img src="images/greeter.png" alt="Màn hình đăng nhập" width="49%"> <img src="images/lock.png" alt="Màn khoá" width="49%"></p>

## Màn hình đăng nhập TRE (tuỳ chọn)

Thay Plasma Login, SDDM… bằng màn hình đăng nhập của TRE, chạy trên greetd: hiện sau vài giây kể cả trên ổ
cứng quay (Plasma Login mất khoảng 30 giây vì phải nạp KWin, Plasma, PipeWire), giao diện giống màn khoá, thêm
biểu tượng TRE phía trên đồng hồ (màn hình quá thấp thì bỏ).

```sh
sudo pacman -S greetd
sudo tre-greeter-setup            # bật; khởi động lại máy để dùng
sudo tre-greeter-setup --undo     # trả lại màn hình đăng nhập cũ
tre-greeter-setup --status
```

`tre-greeter-setup` ghi `/etc/greetd/config.toml` và `/etc/pam.d/greetd` (bản cũ giữ ở `*.tre-backup`; PAM
thêm mở ví KWallet / GNOME Keyring bằng mật khẩu đăng nhập như Plasma Login), tạo `/var/lib/tre-greeter` (nhớ
người dùng và phiên lần trước, bộ đệm font và shader, `greeter.log`), nhớ màn hình đăng nhập đang dùng ở
`/etc/greetd/tre-previous-display-manager` (chỉ root ghi được), tắt nó, bật greetd. `--undo` trả lại đúng cái
đó; trước đó đã dùng greetd (tuigreet…) thì giữ greetd với cấu hình cũ; không biết cái cũ thì cũng giữ greetd,
để máy không bị bỏ lại không có màn hình đăng nhập.

greetd chạy `/usr/lib/tre/greeter-session` bằng tài khoản `greeter`: script mở `tre --greeter
/usr/bin/tre-greeter` (compositor không thanh bar, không app tự khởi động, phím tắt không chạy trừ đổi TTY và
phím âm lượng / độ sáng; màn hình đăng nhập thoát thì compositor thoát theo).

Màn hình đăng nhập cho chọn người dùng (`↑`/`↓` hoặc hai mũi tên cạnh tên, khi máy có nhiều tài khoản), phiên
(`F3` hoặc nút góc dưới bên trái: mọi phiên Wayland trong `wayland-sessions`, TRE đứng đầu), tắt máy và khởi
động lại (góc dưới bên phải, bấm hai lần). Phiên mở qua shell đăng nhập của người dùng
(`/usr/lib/tre/login-shell` đọc `/etc/profile`, `~/.profile`, `~/.zprofile`…; với fish lấy thêm biến môi
trường `config.fish` đặt) như Plasma Login, SDDM.

Compositor hay màn hình đăng nhập không chạy được thì script chuyển sang `agreety` (màn đăng nhập chữ của
greetd), để lúc nào cũng đăng nhập được; xem lỗi ở `/var/lib/tre-greeter/greeter.log`.

Tài khoản không có mật khẩu hay đăng nhập bằng vân tay: bấm Enter hai lần khi ô mật khẩu trống (lần đầu chỉ
hỏi lại, vì với tài khoản có mật khẩu một lần gửi rỗng cũng bị tính là sai); lời PAM nói trong lúc chờ ("Place
your finger…") hiện dưới ô mật khẩu. Người dùng lấy từ `/etc/passwd` (chưa có ô gõ tên cho tài khoản LDAP,
systemd-homed).

Gỡ gói `tre-desktop` khi màn hình đăng nhập TRE đang bật thì gói tự chạy `tre-greeter-setup --undo` trước. Xem
trước không cần greetd: `tre-greeter --preview dn.png [--state
idle|typing|checking|finger|empty|wrong|problem|confirm]`, `tre-greeter --list` (người dùng, phiên sẽ hiện).

### Nền và biểu tượng riêng, từ lúc bật máy tới lúc đăng nhập

Mặc định màn hình đăng nhập có nền xám `#1d1d1d` và biểu tượng TRE ba sắc xanh. Đổi cho cả máy bằng file
`/etc/tre/greeter.conf` (gói không cài file này; ai cũng đọc được, root ghi):

```sh
background = 080808   # nền, chỉ nhận màu tối vì chữ là chữ sáng
logo = ffffff         # tô biểu tượng một màu
```

Có dòng `logo` thì biểu tượng to hơn (96 thay vì 56 px) và cùng khối đăng nhập nằm giữa màn hình; nó đứng ngay
trên đồng hồ chứ không ở chính giữa, vì chỗ đó là đồng hồ và ô mật khẩu. Compositor cũng đọc file này để tô nền
trước khi màn hình đăng nhập kịp vẽ. Thiếu file hay dòng nào sai thì mục đó như mặc định, lý do ghi trong
`greeter.log`. Xem trước: `tre-greeter --preview dn.png --config greeter.conf`.

Màn hình lúc bật máy (Plymouth) có theme cùng kiểu trong `packaging/plymouth/tre`: nền `#080808`, biểu tượng trắng
đứng yên chính giữa, chỉ hiện chữ khi ổ mã hoá hỏi mật khẩu hay fsck báo. Gói không kèm theme này, cài tay:

```sh
sudo cp -r packaging/plymouth/tre /usr/share/plymouth/themes/
sudo plymouth-set-default-theme tre    # ghi Theme=tre vào /etc/plymouth/plymouthd.conf
sudo mkinitcpio -P                     # Arch; Debian: sudo update-initramfs -u
```

Menu GRUB cũng có theme cùng kiểu, `packaging/grub/tre`: biểu tượng ở đúng chỗ Plymouth sẽ vẽ nó, danh sách mục ngay
dưới. Trong `/etc/default/grub` chỉ đổi dòng `GRUB_THEME`; sinh ra file tạm rồi so với bản đang dùng trước khi thay:

```sh
sudo cp -r packaging/grub/tre /usr/share/grub/themes/
# /etc/default/grub: GRUB_THEME='/usr/share/grub/themes/tre/theme.txt'
sudo grub-mkconfig -o /boot/grub/grub.cfg.new && sudo diff /boot/grub/grub.cfg /boot/grub/grub.cfg.new
sudo mv /boot/grub/grub.cfg.new /boot/grub/grub.cfg
```

Ảnh sinh từ `packaging/icons/tre-symbolic.svg` bằng `packaging/plymouth/make-logos.sh` và
`packaging/grub/make-assets.sh`; file sau còn đổi Google Sans sang phông của GRUB (giấy phép OFL để cạnh phông).

## Khoá màn hình

`Super+L`, nút ổ khoá cạnh đồng hồ, hoặc tự khoá sau 10 phút không dùng (trừ khi app đang hiện xin giữ màn
hình, như trình xem video). Gõ mật khẩu đăng nhập rồi Enter; `Esc` xoá những gì đã gõ. Màn khoá kiểm tra mật
khẩu qua PAM (`/etc/pam.d/tre-lock`, giống swaylock). Lúc khoá, compositor không vẽ gì của app và không gửi
phím chuột cho app; chương trình khoá có chết thì màn hình vẫn che, bấm một phím bất kỳ để mở lại nó.

## Tắt màn hình

Nút màn hình gạch chéo trong hàng nút nguồn (bảng điều khiển), `Super+Shift+L`, hoặc lệnh IPC
`{"cmd":"screen_off"}` (chạy cả khi đang khoá): khoá màn hình, khoá xong thì tắt hẳn màn hình kể cả đèn nền
(DPMS off), máy vẫn chạy (`state/screen_power.rs`). Bấm phím, rê hay bấm chuột, chạm bàn di, gập mở máy thì
sáng lại ở màn khoá; phím bấm để đánh thức không gõ vào ô mật khẩu. Chuột, bàn di chỉ làm sáng lại sau 2 giây
kể từ lúc tắt: bấm nút bằng bàn di thì lúc nhấc ngón tay nó còn báo chuyển động. Phím âm lượng và phím trình
phát nhạc vẫn chạy mà không bật màn hình, để nghe nhạc lúc tắt màn hình.
