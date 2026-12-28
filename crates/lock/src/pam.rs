#![cfg(target_os = "linux")]
//! Kiểm tra mật khẩu qua PAM (libpam của Linux-PAM), gọi thẳng bằng FFI.
//!
//! Dùng dịch vụ PAM `tre-lock` (gói cài `/etc/pam.d/tre-lock`, nội dung
//! `auth include login` giống swaylock); không có file đó thì dùng thẳng `login`. Chương trình
//! chạy bằng quyền người dùng thường: pam_unix tự nhờ unix_chkpwd (setuid) đọc mật khẩu.

use std::ffi::{CStr, CString, c_char, c_int, c_void};
use std::path::Path;
use std::ptr;

const PAM_SUCCESS: c_int = 0;
const PAM_BUF_ERR: c_int = 5;
const PAM_PERM_DENIED: c_int = 6;
const PAM_AUTH_ERR: c_int = 7;
const PAM_AUTHINFO_UNAVAIL: c_int = 9;
const PAM_USER_UNKNOWN: c_int = 10;
const PAM_MAXTRIES: c_int = 11;
const PAM_ACCT_EXPIRED: c_int = 13;
const PAM_CONV_ERR: c_int = 19;
const PAM_REFRESH_CRED: c_int = 0x0010;

const PAM_PROMPT_ECHO_OFF: c_int = 1;
const PAM_PROMPT_ECHO_ON: c_int = 2;
const PAM_ERROR_MSG: c_int = 3;
const PAM_TEXT_INFO: c_int = 4;

#[repr(C)]
struct PamMessage {
    msg_style: c_int,
    msg: *const c_char,
}

#[repr(C)]
struct PamResponse {
    resp: *mut c_char,
    resp_retcode: c_int,
}

type ConvFn = extern "C" fn(c_int, *mut *const PamMessage, *mut *mut PamResponse, *mut c_void) -> c_int;

#[repr(C)]
struct PamConv {
    conv: ConvFn,
    appdata_ptr: *mut c_void,
}

#[repr(C)]
struct PamHandle {
    _private: [u8; 0],
}

#[link(name = "pam")]
unsafe extern "C" {
    fn pam_start(service: *const c_char, user: *const c_char, conv: *const PamConv, pamh: *mut *mut PamHandle) -> c_int;
    fn pam_authenticate(pamh: *mut PamHandle, flags: c_int) -> c_int;
    fn pam_setcred(pamh: *mut PamHandle, flags: c_int) -> c_int;
    fn pam_end(pamh: *mut PamHandle, status: c_int) -> c_int;
    fn pam_strerror(pamh: *mut PamHandle, errnum: c_int) -> *const c_char;
}

/// Dữ liệu cho hàm hội thoại: mật khẩu để trả lời, và lời nhắn PAM gửi ra (ví dụ "tài khoản bị
/// tạm khoá vì sai nhiều lần").
struct Conversation {
    password: CString,
    messages: Vec<String>,
}

/// PAM hỏi: câu hỏi nào cũng trả lời bằng mật khẩu, lời nhắn thì giữ lại để hiện lên màn khoá.
extern "C" fn converse(
    count: c_int,
    messages: *mut *const PamMessage,
    responses: *mut *mut PamResponse,
    appdata: *mut c_void,
) -> c_int {
    if count <= 0 || count > 32 || messages.is_null() || responses.is_null() || appdata.is_null() {
        return PAM_CONV_ERR;
    }
    // An toàn: appdata là &mut Conversation do authenticate() truyền vào, còn sống suốt lúc PAM chạy.
    let conv = unsafe { &mut *(appdata as *mut Conversation) };
    // PAM giải phóng mảng trả lời bằng free(), nên phải cấp bằng calloc của libc.
    let replies = unsafe { libc::calloc(count as usize, size_of::<PamResponse>()) } as *mut PamResponse;
    if replies.is_null() {
        return PAM_BUF_ERR;
    }
    for i in 0..count as usize {
        // Linux-PAM: `messages` là mảng các con trỏ tới từng câu.
        let m = unsafe { &**messages.add(i) };
        match m.msg_style {
            PAM_PROMPT_ECHO_OFF | PAM_PROMPT_ECHO_ON => {
                let copy = unsafe { libc::strdup(conv.password.as_ptr()) };
                if copy.is_null() {
                    unsafe { free_replies(replies, i) };
                    return PAM_BUF_ERR;
                }
                unsafe { (*replies.add(i)).resp = copy };
            }
            PAM_ERROR_MSG | PAM_TEXT_INFO => {
                if !m.msg.is_null() {
                    let text = unsafe { CStr::from_ptr(m.msg) }.to_string_lossy().trim().to_string();
                    if !text.is_empty() {
                        conv.messages.push(text);
                    }
                }
            }
            _ => {
                unsafe { free_replies(replies, i) };
                return PAM_CONV_ERR;
            }
        }
    }
    unsafe { *responses = replies };
    PAM_SUCCESS
}

/// Xoá trắng rồi giải phóng `n` câu trả lời đầu và cả mảng.
unsafe fn free_replies(replies: *mut PamResponse, n: usize) {
    for i in 0..n {
        let r = unsafe { (*replies.add(i)).resp };
        if !r.is_null() {
            unsafe {
                let len = libc::strlen(r);
                for j in 0..len {
                    ptr::write_volatile(r.add(j), 0);
                }
                libc::free(r as *mut c_void);
            }
        }
    }
    unsafe { libc::free(replies as *mut c_void) };
}

/// Một phiên PAM giữ sẵn (như swaylock): `pam_start` nạp cấu hình và module một lần, các lần kiểm sau
/// không phải đọc lại từ ổ đĩa.
pub struct Session {
    handle: *mut PamHandle,
    /// Của `Box`, sống tới sau `pam_end`: PAM giữ con trỏ tới nó.
    conv: *mut Conversation,
    /// Kết quả `pam_authenticate` gần nhất (`None`: chưa kiểm lần nào).
    last: Option<c_int>,
}

impl Session {
    pub fn start(user: &str) -> Result<Self, String> {
        let service = if Path::new("/etc/pam.d/tre-lock").exists() { "tre-lock" } else { "login" };
        let service = CString::new(service).expect("tên dịch vụ không có byte 0");
        let user = CString::new(user).map_err(|_| "Invalid user name".to_string())?;
        let conv = Box::into_raw(Box::new(Conversation { password: CString::default(), messages: Vec::new() }));
        let pam_conv = PamConv { conv: converse, appdata_ptr: conv.cast() };
        let mut session = Self { handle: ptr::null_mut(), conv, last: None };
        // An toàn: các chuỗi còn sống suốt lời gọi (PAM chép lại), `conv` sống tới khi `session` bị bỏ.
        let rc = unsafe { pam_start(service.as_ptr(), user.as_ptr(), &pam_conv, &mut session.handle) };
        if rc != PAM_SUCCESS || session.handle.is_null() {
            session.handle = ptr::null_mut();
            return Err(format!("Could not start PAM (code {rc})"));
        }
        Ok(session)
    }

    /// Kiểm tra mật khẩu. Sai thì trả về lý do để hiện lên màn khoá. Sau lần đúng, hay lỗi khác "sai mật
    /// khẩu" ([`Session::reusable`]), phải bỏ phiên này.
    pub fn check(&mut self, password: &str) -> Result<(), String> {
        let password = CString::new(password).map_err(|_| "The password contains invalid characters".to_string())?;
        // An toàn: PAM chỉ đọc `conv` trong lúc pam_authenticate chạy, ngoài lúc đó mình là người dùng duy nhất.
        let conv = unsafe { &mut *self.conv };
        conv.password = password;
        conv.messages.clear();
        let rc = unsafe { pam_authenticate(self.handle, 0) };
        self.last = Some(rc);
        let result = if rc == PAM_SUCCESS {
            // Làm mới chứng chỉ (Kerberos…), như swaylock; lỗi ở bước này không ngăn mở khoá.
            unsafe { pam_setcred(self.handle, PAM_REFRESH_CRED) };
            Ok(())
        } else {
            let fallback = match rc {
                // pam_unix trả MAXTRIES ở lần sai thứ ba trên cùng một phiên: gõ lại được ngay, phiên thì mở mới.
                PAM_AUTH_ERR | PAM_MAXTRIES => "Wrong password".to_string(),
                PAM_USER_UNKNOWN => "Unknown user".to_string(),
                PAM_PERM_DENIED => "Not allowed to unlock".to_string(),
                PAM_ACCT_EXPIRED => "Account expired".to_string(),
                PAM_AUTHINFO_UNAVAIL => "Could not read password information".to_string(),
                _ => {
                    let s = unsafe { pam_strerror(self.handle, rc) };
                    if s.is_null() { format!("PAM error {rc}") } else { unsafe { CStr::from_ptr(s) }.to_string_lossy().into_owned() }
                }
            };
            // Lời nhắn của PAM (nếu có, ví dụ tài khoản đang bị tạm khoá) rõ hơn mã lỗi chung chung.
            Err(unsafe { &*self.conv }.messages.first().cloned().unwrap_or(fallback))
        };
        wipe_password(unsafe { &mut *self.conv });
        result
    }

    /// Dùng tiếp được cho lần gõ sau: mới mở, hay lần trước chỉ sai mật khẩu.
    pub fn reusable(&self) -> bool {
        matches!(self.last, None | Some(PAM_AUTH_ERR))
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        if !self.handle.is_null() {
            unsafe { pam_end(self.handle, self.last.unwrap_or(PAM_SUCCESS)) };
        }
        // An toàn: từ `Box::into_raw` trong `start`, PAM đã kết thúc.
        let mut conv = unsafe { Box::from_raw(self.conv) };
        wipe_password(&mut conv);
    }
}

fn wipe_password(conv: &mut Conversation) {
    let mut bytes = std::mem::take(&mut conv.password).into_bytes();
    platform::secret::wipe(&mut bytes);
}

/// Kiểm tra mật khẩu của `user` một lần (`--check`).
pub fn authenticate(user: &str, password: &str) -> Result<(), String> {
    Session::start(user)?.check(password)
}

/// pam_unix không tự đọc được /etc/shadow: mỗi lần kiểm nó chạy chương trình này.
const HELPERS: [&str; 3] = ["/usr/bin/unix_chkpwd", "/usr/sbin/unix_chkpwd", "/sbin/unix_chkpwd"];

/// Đường dẫn các thư viện trong những dòng `ld.so --list` in ra.
fn listed_libraries(output: &str) -> impl Iterator<Item = &str> {
    output.lines().filter_map(|line| {
        let line = line.trim();
        let path = line.split_once("=> ").map_or(line, |(_, path)| path);
        path.split(" (").next().filter(|p| p.starts_with('/'))
    })
}

/// File cần giữ trong RAM để chạy được unix_chkpwd lúc máy thiếu RAM: chính nó và các thư viện nó cần mà
/// tiến trình này chưa nạp (cái đã nạp thì `mlockall` giữ rồi). Hỏi trình nạp (`ld.so --list` chỉ liệt kê,
/// không chạy chương trình).
pub fn helper_files() -> Vec<platform::memlock::FileSpan> {
    use platform::memlock::whole_file;
    let Some(helper) = HELPERS.into_iter().find(|p| Path::new(p).is_file()) else { return Vec::new() };
    let maps = std::fs::read_to_string("/proc/self/maps").unwrap_or_default();
    let mapped: std::collections::HashSet<&str> = maps.lines().filter_map(|l| l.find('/').map(|at| &l[at..])).collect();
    let loader = mapped.iter().find(|p| p.rsplit('/').next().is_some_and(|name| name.starts_with("ld-")));
    let listed = loader.and_then(|loader| std::process::Command::new(loader).args(["--list", helper]).output().ok());
    let listed = listed.map(|o| String::from_utf8_lossy(&o.stdout).into_owned()).unwrap_or_default();
    let libraries = listed_libraries(&listed)
        .filter_map(|p| std::fs::canonicalize(p).ok()?.into_os_string().into_string().ok())
        .filter(|p| !mapped.contains(p.as_str()));
    std::iter::once(helper.to_string()).chain(libraries).filter_map(|p| whole_file(&p)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_loader_listing() {
        let out = "\tlinux-vdso.so.1 (0x00007f59e7648000)\n\tlibcrypt.so.2 => /usr/lib/libcrypt.so.2 (0x00007f59e75d3000)\n\t/lib64/ld-linux-x86-64.so.2 (0x00007f59e764a000)\n\tlibmissing.so.1 => not found\n";
        assert_eq!(listed_libraries(out).collect::<Vec<_>>(), ["/usr/lib/libcrypt.so.2", "/lib64/ld-linux-x86-64.so.2"]);
    }

    /// Không chạm tới PAM: chỉ liệt kê file (`ld.so --list` không chạy unix_chkpwd).
    #[test]
    fn helper_and_the_libraries_not_yet_loaded() {
        if !HELPERS.into_iter().any(|p| Path::new(p).is_file()) {
            return;
        }
        // Như `tre-lock` (không dump được): vẫn đọc được /proc/self/maps của mình.
        // An toàn: prctl chỉ đổi cờ dump của tiến trình test.
        unsafe { libc::prctl(libc::PR_SET_DUMPABLE, 0 as libc::c_ulong) };
        let files = helper_files();
        unsafe { libc::prctl(libc::PR_SET_DUMPABLE, 1 as libc::c_ulong) };
        assert!(files[0].path.ends_with("unix_chkpwd"), "{files:?}");
        assert!(files.iter().all(|f| f.len > 0 && !f.path.contains("/libc.so")), "libc đã nạp sẵn: {files:?}");
    }
}
