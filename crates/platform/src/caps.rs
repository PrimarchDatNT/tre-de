//! Bỏ bớt capability của chương trình có file capability (`setcap` trong `packaging/arch/PKGBUILD`) khi
//! không cần tới nữa.

/// Giữ lại các capability trong `keep` (số bit, như CAP_IPC_LOCK = 14), bỏ mọi cái khác khỏi tập
/// effective, permitted và inheritable của **luồng đang gọi**: bỏ rồi không lấy lại được. Luồng mở trước
/// đó giữ nguyên quyền của nó, nên mỗi luồng như vậy phải tự gọi.
pub fn keep(keep: &[u32]) -> std::io::Result<()> {
    // linux/capability.h, phiên bản 3: hai khối 32 bit.
    #[repr(C)]
    struct Header {
        version: u32,
        pid: libc::c_int,
    }
    #[repr(C)]
    #[derive(Clone, Copy, Default)]
    struct Data {
        effective: u32,
        permitted: u32,
        inheritable: u32,
    }
    const VERSION_3: u32 = 0x2008_0522;
    let mut header = Header { version: VERSION_3, pid: 0 };
    let mut data = [Data::default(); 2];
    // An toàn: header và hai khối data đúng bố cục kernel đòi cho phiên bản 3, sống tới hết lời gọi.
    if unsafe { libc::syscall(libc::SYS_capget, &mut header as *mut Header, data.as_mut_ptr()) } != 0 {
        return Err(std::io::Error::last_os_error());
    }
    let mut mask = [0u32; 2];
    for &bit in keep.iter().filter(|&&b| b < 64) {
        mask[(bit / 32) as usize] |= 1 << (bit % 32);
    }
    if data.iter().zip(mask).all(|(d, m)| (d.effective | d.permitted | d.inheritable) & !m == 0) {
        return Ok(());
    }
    for (d, m) in data.iter_mut().zip(mask) {
        d.effective &= m;
        d.permitted &= m;
        d.inheritable &= m;
    }
    // An toàn: như capget ở trên; capset chỉ thu hẹp quyền của chính luồng này (pid 0).
    if unsafe { libc::syscall(libc::SYS_capset, &header as *const Header, data.as_ptr()) } != 0 {
        return Err(std::io::Error::last_os_error());
    }
    Ok(())
}
