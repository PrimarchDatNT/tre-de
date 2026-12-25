# Phát triển

[← README](../README.md)

## Chạy

```sh
cargo test --workspace              # chạy toàn bộ test
cargo run -p bar -- --preview bar.png --scale 2            # ảnh xem trước thanh bar (cả trên macOS)
cargo run -p bar -- --preview-panel bang.png --page wifi   # trung tâm điều khiển
cargo run -p lock -- --preview khoa.png --state wrong      # màn khoá
cargo run -p compositor -- --no-bar -c foot                # compositor lồng trong desktop đang chạy
cargo run -p font-lab --release     # xuất ảnh so sánh vào target/font-lab/
cargo run -p font-lab --release -- --font duong/dan/font.ttf   # thêm font khác
```

Chạy thử compositor thật ngay trên Mac (máy ảo Linux, sway không màn hình, bàn phím chuột ảo, chụp màn hình):
xem [tools/README.md](../tools/README.md).

## Chạy compositor lồng trong desktop đang dùng

Trên Linux, cần một phiên desktop đồ hoạ và một terminal Wayland như foot hoặc alacritty):

```sh
cargo build -p bar && cargo run -p compositor   # phím chính là Alt, vì desktop bên ngoài giữ Super
cargo run -p compositor -- --mod super          # dùng phím Super
cargo run -p compositor -- -c foot              # mở sẵn một app
cargo run -p compositor -- --no-bar             # không mở thanh bar
```

## Kiểm tra và xem trước trên Mac

Kiểm tra biên dịch cho Linux ngay trên Mac:

```sh
rustup target add aarch64-unknown-linux-gnu
cargo check -p compositor -p bar -p lock --target aarch64-unknown-linux-gnu
cargo run -p bar -- --preview target/bar.png --scale 1.5    # xem bar trông thế nào, không cần Linux
cargo run -p bar -- --preview-panel target/panel.png --page tray --scale 2   # trung tâm điều khiển
cargo run -p lock -- --preview target/lock.png --state wrong # xem màn khoá
cargo run -p compositor -- --preview-titlebar target/title.png 2   # xem thanh tiêu đề Desktop 3
```
