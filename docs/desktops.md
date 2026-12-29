# Ba desktop và cách xếp cửa sổ

[← README](../README.md)

## Desktop 1 (toàn màn hình)

![Desktop 1: mỗi cửa sổ một tab](images/desktop-1.png)

**Desktop 1**: mọi cửa sổ toàn màn hình, chuyển qua lại bằng tab trên thanh bar.

## Desktop 2 (tự chia ô)

Cửa sổ mới tự chia ô ([luật chia](#luật-chia-ô)); ô đang chọn có viền màu nhấn mảnh 0,3 px (khi có từ hai ô).
Các ô nằm sát nhau, không có khe; viền vẽ đè lên mép trong của ô, mảnh hơn một pixel thật thì vẽ một pixel
nhạt theo đúng phần nó phủ (ở tỉ lệ 1 là một pixel đậm 30%). Sắp lại các ô:

- `Super+Shift+mũi tên`: đổi chỗ cửa sổ đang chọn (cả nhóm tab của ô) với ô bên cạnh; các ô giữ
  nguyên cỡ;
- kéo cửa sổ bằng `Super+chuột trái`, hoặc kéo thanh tiêu đề của app tự vẽ (Brave, app GTK…): thả
  vào giữa ô khác để đổi chỗ, thả sát mép một ô (một phần tư phía ngoài) để chia ô đó và vào nửa phía
  mép ấy. Khung xanh mờ cho biết cửa sổ sẽ vào đâu. Kéo một tab ra mép chính ô của nó là tách tab đó
  thành ô riêng;
- `Super+Ctrl+mũi tên`: đổi cỡ ô bằng phím, khe gần nhất dời theo mũi tên (ô nở ra nếu khe ở cạnh
  phía mũi tên, co lại nếu cạnh đó sát mép màn hình); hay kéo khe bằng chuột, bấm đúp khe để chia đều
  (chỗ có hộp thoại hay cửa sổ toàn màn hình nằm trên thì chuột là của cửa sổ đó);
- `Super+F` (hoặc nút phóng to, bấm đúp thanh tiêu đề của app): ô đang chọn tạm chiếm cả màn hình,
  các ô khác ẩn mà không đổi cỡ. Trong lúc đó `Alt+Tab`, mũi tên, tab trên thanh bar chuyển sang cửa
  sổ khác thì cửa sổ đó được phóng to. Bấm `Super+F` lần nữa (hay nút thu lại của app) để về các ô
  như cũ.

![Desktop 2: ba cửa sổ tự chia ô](images/desktop-2.png)

### Luật chia ô

1. Chia đôi ô đang chọn theo cạnh dài hơn: ô ngang thì cửa sổ mới vào bên phải, ô đứng thì vào bên dưới.
2. Ô đang chọn quá nhỏ (ô mới dưới 300×200) thì chia ô lớn nhất.
3. Không còn ô nào đủ lớn thì cửa sổ mới thành tab trong ô đang chọn.
4. Đóng cửa sổ thì ô bên cạnh nở ra lấp chỗ, tỉ lệ đã kéo ở các ô khác giữ nguyên.
5. `Super+mũi tên` sang ô sát cạnh theo hướng đó (có cạnh chung với ô đang chọn), như i3/sway.
   Nhiều ô cùng sát cạnh (ô rộng nằm trên hai ô hẹp) thì về ô vừa ở gần đây nhất (lên rồi xuống là về
   đúng chỗ cũ), chưa ở ô nào thì lấy ô nằm giữa. Cửa sổ thành tab trong một ô: chọn bằng `Alt+Tab`
   hay tab trên thanh bar.
6. `Super+Shift+mũi tên` đổi chỗ với đúng ô mà `Super+mũi tên` sẽ tới; cửa sổ đổi ô, cỡ các ô giữ
   nguyên.

## Desktop 3 (cửa sổ tự do)

App mới mở ở cỡ nó tự chọn, đặt vào chỗ ít đè lên cửa sổ khác nhất (màn hình trống thì ở giữa). Bấm vào cửa sổ
nào thì nó lên trên cùng. Mỗi cửa sổ có thanh tiêu đề mảnh theo màu của distro (foot, alacritty, kitty, app
Qt, Chromium/Brave khi bật "Use system title bar and borders"…). App tự vẽ thanh tiêu đề giữ thanh của chính
chúng, không thêm thanh thứ hai: app GTK, Firefox, Chromium/Brave mặc định, app Electron có thanh tiêu đề
riêng (VS Code…):

- kéo thanh tiêu đề để di chuyển, bấm đúp để phóng to / thu về;
- nút thu nhỏ, phóng to, đóng bên phải; cửa sổ thu nhỏ vẫn có tab mờ trên bar, bấm để hiện lại;
- kéo sát ngoài mép hoặc góc cửa sổ (hay mép trên thanh tiêu đề) để đổi cỡ;
- `Super+kéo` ở bất kỳ đâu trong cửa sổ cũng di chuyển / đổi cỡ được;
- cửa sổ đang chọn có viền xanh mảnh;
- kéo cửa sổ chạm mép trái/phải màn hình: chiếm nửa màn hình; chạm gần góc: một phần tư; chạm mép
  trên (kể cả lên tới thanh bar): phóng to. Trong lúc kéo có khung xanh mờ cho biết cửa sổ sẽ vào
  đâu khi thả chuột;
- kéo một cửa sổ đang phóng to / nửa màn hình đi chỗ khác thì nó về cỡ cũ ngay dưới con trỏ;
- giữ `Shift` trong lúc kéo (`Super+Shift+kéo`, hay kéo thanh tiêu đề rồi nhấn `Shift`, như kéo vào ô
  của KDE): chia đôi màn hình theo cạnh dài hơn (màn hình ngang thì trái / phải), cửa sổ vào nửa có
  con trỏ, cửa sổ dưới con trỏ (nếu có) sang nửa còn lại; con trỏ ở chỗ trống thì chỉ cửa sổ đang
  kéo vào nửa đó. Thả lên một cửa sổ đang xếp (nửa màn hình, một phần tư) thì chia đôi ô của nó:
  đang có hai cửa sổ trái / phải, thả cái thứ ba lên nửa phải thành hai góc phải. Khung xanh mờ cho
  biết cửa sổ sẽ vào đâu (nhấn, nhả `Shift` là đổi ngay). Các cửa sổ vẫn tự do: chồng lên nhau, kéo,
  đổi cỡ như thường; kéo đi thì về cỡ cũ như cửa sổ nửa màn hình. Ô nhỏ quá (mỗi nửa dưới 160 px)
  thì không chia mà như kéo thường;
- `Super+Shift+mũi tên` làm điều tương tự bằng bàn phím, ghép được như KDE: đang nửa trái bấm `↑`
  thành góc trên trái, bấm `→` thành góc trên phải, đang phóng to bấm `↓` thì thu về;
- mép cửa sổ dính vào mép màn hình và mép cửa sổ khác khi kéo tới gần (trong vòng 10 px).

Chuyển cửa sổ sang desktop khác rồi quay lại thì nó về đúng chỗ cũ.

![Desktop 3: cửa sổ chồng lên nhau](images/desktop-3.png)

## Cửa sổ nổi (hộp thoại, cửa sổ cỡ cố định)

Hộp thoại (cửa sổ có cửa sổ cha) và cửa sổ không đổi cỡ được (như JetBrains Toolbox, màn hình chờ của app),
cùng tre-perf, không thành tab hay ô mà nổi lên trên, hiện trên cả ba desktop, luôn ở trên cửa sổ của desktop.
Hộp thoại mở ở giữa cửa sổ cha. Cửa sổ nổi có thanh tiêu đề, kéo, đổi cỡ, xếp nửa màn hình… như ở Desktop 3;
trên thanh bar nó có tab ở desktop đang xem (thu nhỏ rồi thì bấm tab để hiện lại). Bấm vào cửa sổ của desktop
thì bàn phím về cửa sổ đó, cửa sổ nổi vẫn hiện. Cửa sổ nổi không theo desktop nào: `Super+Shift+1` / `2` / `3`, `Super+M` không
đụng tới nó, menu tab và bảng gộp không có nút chuyển desktop cho nó (app cho đổi cỡ trở lại thì chuyển được như thường).
session.log ghi mỗi lần một cửa sổ được cho nổi và vì sao.
