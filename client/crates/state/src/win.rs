//! Windows 上只能靠 API 做的事：用 DPAPI 加密凭据私钥，收紧 `config/` 的 DACL。
//!
//! 安装树的 DACL 判据在 `mesh_install::win`：启动器与客户端都要它，而启动器不该为了
//! 这一个判据把整个状态模块拖进去。这里只留「本用户的私钥」与「本用户可写的目录」
//! 那一档——两者放行的主体不同，所以是两个函数。

use std::io;
use std::path::Path;

use mesh_install::win::{current_user_sid, replace_dacl, well_known_sid, FILE_ALL_ACCESS};
use windows_sys::Win32::Foundation::LocalFree;
use windows_sys::Win32::Security::Cryptography::{
    CryptProtectData, CryptUnprotectData, CRYPTPROTECT_UI_FORBIDDEN, CRYPT_INTEGER_BLOB,
};
use windows_sys::Win32::Security::{WinBuiltinAdministratorsSid, WinLocalSystemSid};

/// 把 `config/` 的 DACL 换成「当前用户 + SYSTEM + Administrators 完全控制」，并切断继承。
///
/// 不带这一步时，`config/` 会继承安装根所在卷的默认 ACL——在数据盘或用户目录下
/// 就是 `Users: 读取` 与 `Authenticated Users: 修改`，两个私钥对所有本地账户可读。
pub fn harden_dir(dir: &Path) -> io::Result<()> {
    let user = current_user_sid()?;
    let system = well_known_sid(WinLocalSystemSid)?;
    let admins = well_known_sid(WinBuiltinAdministratorsSid)?;
    let acl = [
        (user.as_slice(), FILE_ALL_ACCESS),
        (system.as_slice(), FILE_ALL_ACCESS),
        (admins.as_slice(), FILE_ALL_ACCESS),
    ];
    replace_dacl(dir, &acl)?;
    // 目录换了 DACL 不会回头改已有的子项：逐个再盖一次，否则旧安装里的
    // client.key / secure.key 仍然带着继承来的宽权限。
    let mut last_error: Option<io::Error> = None;
    if let Ok(entries) = std::fs::read_dir(dir) {
        for entry in entries.flatten() {
            if let Err(err) = replace_dacl(&entry.path(), &acl) {
                // 改不动不算致命：目录本身已经切断继承。由调用方记日志。
                last_error = Some(err);
            }
        }
    }
    match last_error {
        Some(err) => Err(err),
        None => Ok(()),
    }
}

/// 用当前用户的 DPAPI 密钥加密一段字节。解密的只有同一台机器上的同一用户。
pub fn protect(plain: &[u8]) -> io::Result<Vec<u8>> {
    let input = CRYPT_INTEGER_BLOB {
        cbData: plain.len() as u32,
        pbData: plain.as_ptr() as *mut u8,
    };
    let mut output = CRYPT_INTEGER_BLOB {
        cbData: 0,
        pbData: std::ptr::null_mut(),
    };
    let ok = unsafe {
        CryptProtectData(
            &input,
            std::ptr::null(),
            std::ptr::null_mut(),
            std::ptr::null(),
            std::ptr::null(),
            CRYPTPROTECT_UI_FORBIDDEN,
            &mut output,
        )
    };
    if ok == 0 {
        return Err(io::Error::last_os_error());
    }
    let blob =
        unsafe { std::slice::from_raw_parts(output.pbData, output.cbData as usize).to_vec() };
    unsafe { LocalFree(output.pbData as *mut _) };
    Ok(blob)
}

/// protect 的逆操作。blob 不是本机本账户产生的（或已被改过）时报错，不返回垃圾。
pub fn unprotect(blob: &[u8]) -> io::Result<Vec<u8>> {
    let input = CRYPT_INTEGER_BLOB {
        cbData: blob.len() as u32,
        pbData: blob.as_ptr() as *mut u8,
    };
    let mut output = CRYPT_INTEGER_BLOB {
        cbData: 0,
        pbData: std::ptr::null_mut(),
    };
    let ok = unsafe {
        CryptUnprotectData(
            &input,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            std::ptr::null(),
            std::ptr::null(),
            CRYPTPROTECT_UI_FORBIDDEN,
            &mut output,
        )
    };
    if ok == 0 {
        return Err(io::Error::last_os_error());
    }
    let plain =
        unsafe { std::slice::from_raw_parts(output.pbData, output.cbData as usize).to_vec() };
    unsafe { LocalFree(output.pbData as *mut _) };
    Ok(plain)
}
