#!/bin/bash
# Cài TRE lên Debian 13 (trixie) amd64 từ các gói .deb nằm cạnh script này: tre-desktop (luôn cài),
# Tre Term và tre-filemanager (hỏi, mặc định có). Mọi gói cài bằng một lệnh apt (Recommends bật) để apt
# giải phụ thuộc cùng lúc; gói nào máy đã có bản bằng hay mới hơn thì bỏ qua (không bao giờ hạ cấp).
#
#   ./install-tre.sh                    cài (hỏi Tre Term, tre-filemanager)
#   ./install-tre.sh -y | --yes         cài cả ba, không hỏi
#   ./install-tre.sh --no-term          không cài Tre Term (không hỏi)
#   ./install-tre.sh --no-filemanager   không cài tre-filemanager (không hỏi)
#   ./install-tre.sh --uninstall [-y]   gỡ hẳn (purge) các gói TRE và các gói apt kéo theo lúc cài
#   ./install-tre.sh --force            cài cả trên máy không phải Debian 13 amd64, hay bằng root
#   ./install-tre.sh --help
#
# Chạy bằng tài khoản thường: script gọi sudo cho apt. Không tải gì ngoài apt. Stdin không phải terminal
# (chạy từ script khác) mà không có --yes thì dùng câu trả lời mặc định.
# Gói apt kéo theo lúc cài (mako-notifier, mate-polkit…) được ghi vào /var/lib/tre-installer/pulled-packages
# để --uninstall gỡ cùng, chỉ khi không gói nào khác của máy còn cần chúng.

set -euo pipefail

here=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)
pulled_list=/var/lib/tre-installer/pulled-packages
packages=(tre-desktop tre-term tre-filemanager)

say() { printf '%s\n' "$*"; }
warn() { printf 'Chú ý: %s\n' "$*" >&2; }
die() { printf 'Lỗi: %s\n' "$*" >&2; exit 1; }

usage() { sed -n '2,18p' "${BASH_SOURCE[0]}" | sed 's/^# \{0,1\}//'; }

mode=install
yes=0
force=0
want_term=ask
want_fm=ask
while [ $# -gt 0 ]; do
    case "$1" in
        -y | --yes) yes=1 ;;
        --no-term) want_term=no ;;
        --no-filemanager) want_fm=no ;;
        --uninstall) mode=uninstall ;;
        --force) force=1 ;;
        -h | --help) usage; exit 0 ;;
        *) die "không hiểu tham số: $1 (xem ./install-tre.sh --help)" ;;
    esac
    shift
done

interactive=0
if [ "$yes" -eq 0 ] && [ -t 0 ]; then
    interactive=1
fi

# --- Máy này có đúng là Debian 13 amd64 không -------------------------------------------------------

check_system() {
    local id="" version="" name="" arch="?"
    if [ -r /etc/os-release ]; then
        # shellcheck source=/dev/null
        id=$(. /etc/os-release && printf '%s' "${ID:-}")
        # shellcheck source=/dev/null
        version=$(. /etc/os-release && printf '%s' "${VERSION_ID:-}")
        # shellcheck source=/dev/null
        name=$(. /etc/os-release && printf '%s' "${PRETTY_NAME:-}")
    fi
    if command -v dpkg >/dev/null; then
        arch=$(dpkg --print-architecture)
    fi
    if [ "$id" != debian ] || [ "$version" != 13 ] || [ "$arch" != amd64 ]; then
        if [ "$force" -eq 0 ]; then
            die "các gói này dành cho Debian 13 (trixie) amd64; máy này là ${name:-không rõ} ($arch). Vẫn muốn thử: thêm --force."
        fi
        warn "máy này là ${name:-không rõ} ($arch), không phải Debian 13 amd64; tiếp tục vì có --force."
    fi
    local tool
    for tool in apt-get dpkg dpkg-deb dpkg-query; do
        command -v "$tool" >/dev/null || die "thiếu $tool: script cần apt và dpkg của Debian."
    done
}

# sudo cho các lệnh cần root; chạy bằng root (chỉ với --force) thì không cần.
sudo_cmd=()
check_user() {
    if [ "$(id -u)" -eq 0 ]; then
        [ "$force" -eq 1 ] || die "đừng chạy bằng root: chạy bằng tài khoản thường, script tự gọi sudo khi cần (hoặc thêm --force)."
        return 0
    fi
    command -v sudo >/dev/null ||
        die "máy chưa có sudo. Cài sudo và thêm tài khoản vào nhóm sudo (su -c 'apt install sudo; adduser $(id -un) sudo', rồi đăng nhập lại), hoặc chạy bằng root với --force."
    sudo_cmd=(sudo)
}

# --- Gói -----------------------------------------------------------------------------------------------

# Phiên bản đang cài của gói $1 (rỗng nếu chưa cài).
installed_version() {
    dpkg-query -W -f='${db:Status-Status} ${Version}\n' "$1" 2>/dev/null | awk '$1 == "installed" { print $2 }' || true
}

# Tệp .deb mới nhất của gói $1 cạnh script: in "đường_dẫn phiên_bản", hay không in gì.
newest_deb() {
    local pkg=$1 f v best="" best_version=""
    for f in "$here/${pkg}"_*_amd64.deb; do
        [ -f "$f" ] || continue
        [ "$(dpkg-deb --field "$f" Package 2>/dev/null)" = "$pkg" ] || continue
        v=$(dpkg-deb --field "$f" Version 2>/dev/null) || continue
        if [ -z "$best" ] || dpkg --compare-versions "$v" gt "$best_version"; then
            best=$f
            best_version=$v
        fi
    done
    if [ -n "$best" ]; then
        printf '%s %s\n' "$best" "$best_version"
    fi
}

# Dung lượng khi cài của tệp .deb $1, MB.
installed_mb() {
    local kb
    kb=$(dpkg-deb --field "$1" Installed-Size 2>/dev/null || echo 0)
    echo $(((kb + 512) / 1024))
}

# Hỏi có / không. $1: câu hỏi, $2: một dòng mô tả. Enter = có, Ctrl-D = không. Trả 0 (có) hay 1 (không).
ask() {
    local answer
    say ""
    say "$2"
    while :; do
        printf '%s ' "$1"
        if ! IFS= read -r answer; then
            say ""
            return 1
        fi
        case "$answer" in
            "" | c | C | co | Co | CO | có | Có | CÓ | y | Y | yes | Yes) return 0 ;;
            k | K | khong | Khong | không | Không | KHÔNG | n | N | no | No) return 1 ;;
            *) say "Gõ C (có) hay k (không); Enter là có." ;;
        esac
    done
}

# Các gói đang cài (tên), sắp xếp, để biết apt kéo thêm gì.
installed_packages() {
    # Tên không kèm kiến trúc (dpkg-query, apt-mark, apt-get -s ghi "libx11-6:amd64" hay "libx11-6" tuỳ chỗ).
    dpkg-query -W -f='${db:Status-Status} ${Package}\n' | awk '$1 == "installed" { print $2 }' | sort -u
}

display_manager() {
    local dm=""
    if [ -r /etc/X11/default-display-manager ]; then
        dm=$(basename "$(cat /etc/X11/default-display-manager)")
    fi
    if [ -z "$dm" ] && [ -L /etc/systemd/system/display-manager.service ]; then
        dm=$(basename "$(readlink -f /etc/systemd/system/display-manager.service)" .service)
    fi
    printf '%s' "$dm"
}

tmpdir=""
cleanup() {
    if [ -n "$tmpdir" ]; then
        rm -rf -- "${tmpdir:?}"
    fi
}
trap cleanup EXIT

do_install() {
    check_system
    check_user

    # Tệp trong thư mục còn nguyên (chép qua USB, tải về…): kiểm SHA256SUMS nếu có.
    if [ -f "$here/SHA256SUMS" ]; then
        (cd "$here" && sha256sum --check --quiet --ignore-missing SHA256SUMS) ||
            die "tệp trong $here không khớp SHA256SUMS (hỏng hay bị sửa). Giải nén lại tệp tre-debian-*.tar.gz."
    fi

    local -A deb=() version=() label=() about=()
    label[tre-desktop]="TRE (tre-desktop)"
    label[tre-term]="Tre Term (tre-term)"
    label[tre-filemanager]="tre-filemanager"
    local pkg line
    for pkg in "${packages[@]}"; do
        line=$(newest_deb "$pkg")
        if [ -n "$line" ]; then
            deb[$pkg]=${line% *}
            version[$pkg]=${line##* }
        fi
    done
    [ -n "${deb[tre-desktop]:-}" ] || die "không thấy tệp tre-desktop_*_amd64.deb trong $here."

    say "TRE cho Debian 13: cài từ $here"
    say "Luôn cài: TRE (tre-desktop ${version[tre-desktop]}), phiên đăng nhập TRE chạy cạnh desktop đang có, cài khoảng $(installed_mb "${deb[tre-desktop]}") MB."

    # Chọn gói thêm.
    if [ "$yes" -eq 0 ] && [ "$interactive" -eq 0 ]; then
        say "Không có terminal để hỏi (stdin không phải bàn phím): dùng câu trả lời mặc định (có)."
    fi
    local want
    for pkg in tre-term tre-filemanager; do
        if [ "$pkg" = tre-term ]; then want=$want_term; else want=$want_fm; fi
        if [ -z "${deb[$pkg]:-}" ]; then
            say "Không có tệp ${pkg}_*_amd64.deb cạnh script: bỏ qua $pkg."
            unset "deb[$pkg]"
            continue
        fi
        if [ "$want" = no ]; then
            say "Bỏ qua ${label[$pkg]} (theo tham số --no-*)."
            unset "deb[$pkg]"
            continue
        fi
        if [ "$interactive" -eq 1 ]; then
            if [ "$pkg" = tre-term ]; then
                about[$pkg]="Tre Term: terminal của TRE, chữ vẽ như terminal của Zed, mở bằng Super+Enter (cài khoảng $(installed_mb "${deb[$pkg]}") MB)."
                ask "Cài thêm Tre Term (terminal của TRE)? [C/k]" "${about[$pkg]}" || unset "deb[$pkg]"
            else
                about[$pkg]="tre-filemanager: quản lý tệp có cây thư mục, và là hộp mở / lưu tệp của mọi app trong phiên TRE (cài khoảng $(installed_mb "${deb[$pkg]}") MB)."
                ask "Cài thêm tre-filemanager (quản lý tệp, hộp chọn tệp)? [C/k]" "${about[$pkg]}" || unset "deb[$pkg]"
            fi
        fi
    done

    # Không hạ cấp: gói đã có bản bằng hay mới hơn thì bỏ qua.
    local -a files=() plan=()
    local current
    for pkg in "${packages[@]}"; do
        [ -n "${deb[$pkg]:-}" ] || continue
        current=$(installed_version "$pkg")
        if [ -n "$current" ] && dpkg --compare-versions "$current" ge "${version[$pkg]}"; then
            say "${label[$pkg]}: máy đã có bản $current (gói ở đây: ${version[$pkg]}), bỏ qua."
            continue
        fi
        if [ -n "$current" ]; then
            plan+=("  $pkg ${version[$pkg]} (nâng từ $current)")
        else
            plan+=("  $pkg ${version[$pkg]}")
        fi
        files+=("${deb[$pkg]}")
    done

    if [ ${#files[@]} -eq 0 ]; then
        say ""
        say "Không có gì cần cài: máy đã có các gói này, bản bằng hay mới hơn."
        next_steps
        return 0
    fi

    say ""
    say "Sẽ cài:"
    printf '%s\n' "${plan[@]}"
    if [ "$interactive" -eq 1 ]; then
        say "apt cài thêm vài gói phụ thuộc nhỏ nếu máy chưa có (không kéo Qt hay KDE); nó liệt kê và hỏi lại trước khi cài."
    else
        say "apt cài thêm vài gói phụ thuộc nhỏ nếu máy chưa có (không kéo Qt hay KDE)."
    fi

    # apt đọc tệp .deb bằng tài khoản _apt: thư mục nhà (quyền 700) nó không vào được, apt vẫn cài nhưng
    # in thông báo "Download is performed unsandboxed…" dễ làm người dùng lo. Chép tạm ra /tmp.
    tmpdir=$(mktemp -d /tmp/tre-install.XXXXXX)
    chmod 755 "$tmpdir"
    local -a apt_files=()
    local f
    for f in "${files[@]}"; do
        cp "$f" "$tmpdir/"
        chmod 644 "$tmpdir/$(basename "$f")"
        apt_files+=("$tmpdir/$(basename "$f")")
    done

    say ""
    say "Cập nhật danh sách gói (apt-get update)…"
    if ! "${sudo_cmd[@]}" apt-get update -q; then
        warn "apt-get update lỗi (mất mạng?); vẫn thử cài với danh sách gói đang có."
    fi

    local before
    before=$(installed_packages)
    # Danh sách "gói tự cài không còn cần" của apt nói về gói khác của máy, không phải TRE: ẩn đi.
    local -a apt_env=() apt_args=(-o APT::Get::HideAutoRemove=true install --install-recommends)
    if [ "$interactive" -eq 0 ]; then
        apt_args+=(-y)
        # Gói TRE không hỏi gì qua debconf; không có terminal thì đừng để debconf thử từng kiểu hỏi.
        apt_env=(env DEBIAN_FRONTEND=noninteractive)
    fi
    say ""
    say "Cài bằng apt…"
    local apt_status=0
    "${sudo_cmd[@]}" "${apt_env[@]}" apt-get "${apt_args[@]}" "${apt_files[@]}" || apt_status=$?

    # Nhớ các gói apt kéo theo (cả khi apt dừng giữa chừng), để --uninstall gỡ cùng.
    local pulled
    pulled=$(comm -13 <(printf '%s\n' "$before") <(installed_packages) | grep -vxE 'tre-desktop|tre-term|tre-filemanager' || true)
    if [ -n "$pulled" ]; then
        "${sudo_cmd[@]}" install -d -m 755 /var/lib/tre-installer
        { if [ -r "$pulled_list" ]; then cat "$pulled_list"; fi; printf '%s\n' "$pulled"; } | sort -u |
            "${sudo_cmd[@]}" tee "$pulled_list.new" >/dev/null
        "${sudo_cmd[@]}" mv -f "$pulled_list.new" "$pulled_list"
        say "Gói apt cài kèm: $(printf '%s' "$pulled" | tr '\n' ' ')"
    fi
    [ "$apt_status" -eq 0 ] || die "apt không cài được (hay bạn đã huỷ); xem thông báo của apt ở trên."

    # Kiểm lại.
    local ok=1
    for pkg in "${packages[@]}"; do
        [ -n "${deb[$pkg]:-}" ] || continue
        current=$(installed_version "$pkg")
        if [ -z "$current" ] || dpkg --compare-versions "$current" lt "${version[$pkg]}"; then
            warn "$pkg chưa cài được (đang có: ${current:-chưa cài})."
            ok=0
        fi
    done
    [ "$ok" -eq 1 ] || die "cài chưa xong; xem thông báo của apt ở trên."
    say ""
    say "Đã cài xong."
    next_steps
}

next_steps() {
    local dm
    dm=$(display_manager)
    say ""
    say "Tiếp theo:"
    case "$dm" in
        gdm3 | gdm) say "1. Đăng xuất, bấm tên mình, chọn phiên \"TRE\" ở nút bánh răng góc dưới bên phải màn hình đăng nhập, rồi nhập mật khẩu." ;;
        lightdm) say "1. Đăng xuất, nhập tên, chọn phiên \"TRE\" ở biểu tượng phiên góc trên bên phải màn hình đăng nhập, rồi nhập mật khẩu." ;;
        *) say "1. Đăng xuất rồi chọn phiên \"TRE\" ở màn hình đăng nhập." ;;
    esac
    if [ -n "$dm" ]; then
        say "   Không thấy TRE trong danh sách thì khởi động lại máy, hay: sudo systemctl restart $dm (đóng mọi cửa sổ đang mở)."
    fi
    say "2. Gõ tiếng Việt trong TRE cần fcitx5 (ibus không chạy trong TRE): sudo apt install fcitx5 fcitx5-unikey"
    say "3. Tuỳ chọn, màn hình đăng nhập của TRE thay ${dm:-màn hình đăng nhập đang dùng}: sudo apt install greetd && sudo tre-greeter-setup"
    say "   Trả lại màn hình đăng nhập cũ: sudo tre-greeter-setup --undo"
    say "4. Gỡ TRE: $here/install-tre.sh --uninstall (hay sudo apt purge tre-desktop tre-term tre-filemanager)"
}

# --- Gỡ ------------------------------------------------------------------------------------------------

do_uninstall() {
    check_system
    check_user

    local -a ours=()
    local pkg status
    for pkg in tre-filemanager tre-term tre-desktop; do
        status=$(dpkg-query -W -f='${db:Status-Abbrev}' "$pkg" 2>/dev/null || true)
        # ii (đã cài), rc (đã gỡ, còn cấu hình), hay đang dở: đều purge.
        case "$status" in
            "" | un* | pn*) ;;
            *) ours+=("$pkg") ;;
        esac
    done

    # Gói apt kéo theo lúc cài, còn cài và vẫn đánh dấu "tự động".
    local -a extra=()
    if [ -r "$pulled_list" ]; then
        local auto
        auto=$(apt-mark showauto 2>/dev/null | sed 's/:.*//' || true)
        while IFS= read -r pkg; do
            [ -n "$pkg" ] || continue
            if [ -z "$(installed_version "$pkg")" ] || ! grep -qxF "$pkg" <<<"$auto"; then
                continue
            fi
            # Gói nền của hệ thống (Essential, Protected, Priority required / important) thì không đụng tới,
            # kể cả khi chính lần cài TRE kéo nó vào (máy tối giản không có systemd).
            case "$(dpkg-query -W -f='${Essential} ${Protected} ${Priority}' "$pkg" 2>/dev/null)" in
                yes\ * | *\ yes\ * | *\ required | *\ important) continue ;;
            esac
            extra+=("$pkg")
        done <"$pulled_list"
    fi

    if [ ${#ours[@]} -eq 0 ] && [ ${#extra[@]} -eq 0 ]; then
        say "Máy chưa cài gói TRE nào: không có gì để gỡ."
        remove_record
        return 0
    fi

    # Gỡ gói kèm chỉ khi apt không phải gỡ thêm gói nào khác của máy (gói người dùng cài sau cần chúng).
    if [ ${#extra[@]} -gt 0 ]; then
        local simulated removed unexpected
        if simulated=$(LC_ALL=C apt-get -s purge "${ours[@]}" "${extra[@]}" 2>&1) && ! grep -qi essential <<<"$simulated"; then
            removed=$(awk '$1 == "Purg" { sub(/:.*/, "", $2); print $2 }' <<<"$simulated" | sort -u)
            unexpected=$(comm -23 <(printf '%s\n' "$removed") <(printf '%s\n' "${ours[@]}" "${extra[@]}" | sort -u))
        else
            unexpected="apt không gỡ thử được"
        fi
        if [ -n "$unexpected" ]; then
            say "Giữ lại ${#extra[@]} gói apt cài kèm lúc cài TRE: máy còn cần chúng ($(printf '%s' "$unexpected" | head -n 5 | tr '\n' ' '))."
            extra=()
        fi
    fi

    say "Sẽ gỡ hẳn (purge):"
    [ ${#ours[@]} -eq 0 ] || say "  gói TRE: ${ours[*]}"
    [ ${#extra[@]} -eq 0 ] || say "  gói apt cài kèm lúc cài TRE: ${extra[*]}"
    if [ "${XDG_CURRENT_DESKTOP:-}" = TRE ] || [[ ":${XDG_CURRENT_DESKTOP:-}:" == *:TRE:* ]]; then
        warn "bạn đang ở trong phiên TRE: gỡ xong thì đăng xuất ngay, phiên này sẽ không chạy tiếp được."
    fi
    if [ "$interactive" -eq 1 ]; then
        ask "Gỡ? [C/k]" "Cài đặt riêng của từng người (~/.config/tre…) giữ nguyên." || { say "Đã huỷ, không gỡ gì."; return 0; }
    fi

    # Màn hình đăng nhập TRE đang bật: trả lại màn hình đăng nhập cũ trước (prerm của tre-desktop cũng làm
    # việc này, làm ở đây để thấy rõ từng bước).
    if grep -qs '/usr/lib/tre/greeter-session' /etc/greetd/config.toml && command -v tre-greeter-setup >/dev/null; then
        say "Màn hình đăng nhập TRE đang bật: trả lại màn hình đăng nhập cũ."
        "${sudo_cmd[@]}" tre-greeter-setup --undo
    fi

    say "Gỡ bằng apt…"
    local -a purge=(env DEBIAN_FRONTEND=noninteractive apt-get -o APT::Get::HideAutoRemove=true purge -y)
    if ! "${sudo_cmd[@]}" "${purge[@]}" "${ours[@]}" "${extra[@]}"; then
        [ ${#extra[@]} -gt 0 ] && [ ${#ours[@]} -gt 0 ] || die "apt không gỡ được; xem thông báo ở trên."
        warn "apt không gỡ được cùng các gói cài kèm; chỉ gỡ các gói TRE."
        "${sudo_cmd[@]}" "${purge[@]}" "${ours[@]}" || die "apt không gỡ được; xem thông báo ở trên."
    fi
    remove_record
    # postrm của tre-desktop nhắc gỡ mako-notifier, mate-polkit khi chúng còn lúc nó chạy, kể cả khi chính
    # lệnh apt này gỡ chúng ngay sau đó.
    if [[ " ${extra[*]} " == *" mako-notifier "* ]] && [ -z "$(installed_version mako-notifier)" ]; then
        say "(mako-notifier, mate-polkit cũng đã gỡ cùng: bỏ qua lời nhắc của tre-desktop ở trên.)"
    fi

    local left=()
    for pkg in tre-desktop tre-term tre-filemanager; do
        status=$(dpkg-query -W -f='${db:Status-Abbrev}' "$pkg" 2>/dev/null || true)
        case "$status" in "" | un* | pn*) ;; *) left+=("$pkg") ;; esac
    done
    [ ${#left[@]} -eq 0 ] || die "vẫn còn: ${left[*]}"
    say ""
    local dm
    dm=$(display_manager)
    say "Đã gỡ TRE.${dm:+ Màn hình đăng nhập: $dm.}"
    if grep -qs '/usr/lib/tre/greeter-session' /etc/greetd/config.toml; then
        warn "/etc/greetd/config.toml vẫn chạy màn hình đăng nhập TRE: sửa tệp đó trước khi khởi động lại máy."
    fi
    if [ -n "$(installed_version greetd)" ] && [ "$dm" != greetd ]; then
        # Gói greetd của Debian 13 xoá /etc/systemd/system/display-manager.service khi purge, kể cả khi nó
        # đang trỏ tới GDM / LightDM (đã thử 2026-12-26): máy khởi động ra màn hình chữ. dpkg-reconfigure
        # của màn hình đăng nhập đang dùng tạo lại liên kết đó.
        say "greetd vẫn cài (cài cho màn hình đăng nhập TRE). Không dùng nữa thì gỡ bằng:"
        say "  sudo apt purge greetd && sudo dpkg-reconfigure ${dm:-gdm3}"
        say "  (purge greetd xoá cả liên kết tới ${dm:-màn hình đăng nhập}; dpkg-reconfigure tạo lại, không thì máy khởi động ra màn hình chữ.)"
    fi
}

remove_record() {
    if [ -e "$pulled_list" ] || [ -d /var/lib/tre-installer ]; then
        "${sudo_cmd[@]}" rm -f /var/lib/tre-installer/pulled-packages /var/lib/tre-installer/pulled-packages.new
        "${sudo_cmd[@]}" rmdir --ignore-fail-on-non-empty /var/lib/tre-installer
    fi
}

case "$mode" in
    install) do_install ;;
    uninstall) do_uninstall ;;
esac
