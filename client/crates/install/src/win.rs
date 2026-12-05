//! 安装树的 DACL：校验「普通用户改不动它」，以及把新装出来的树收成部署约定的样子。
//!
//! 客户端以管理员身份运行，它将要执行的程序必须只有管理员能改。判据放在这里而不是
//! 状态模块：启动器在 exec 之前要用它，而启动器不该为这一个判据把整个状态模块拖进来。
//! `config/` 的 DACL 用的是同一批原语，但主体不同（那里放行当前用户）。

use std::ffi::OsStr;
use std::io;
use std::os::windows::ffi::OsStrExt;
use std::path::Path;

use windows_sys::Win32::Foundation::{LocalFree, ERROR_SUCCESS};
use windows_sys::Win32::Security::Authorization::{
    ConvertStringSidToSidW, GetNamedSecurityInfoW, SetNamedSecurityInfoW, SE_FILE_OBJECT,
};
use windows_sys::Win32::Security::{
    AclSizeInformation, AddAccessAllowedAceEx, CreateWellKnownSid, EqualSid, GetAce,
    GetAclInformation, GetTokenInformation, InitializeAcl, TokenUser, WinBuiltinAdministratorsSid,
    WinBuiltinUsersSid, WinLocalSystemSid, ACCESS_ALLOWED_ACE, ACE_HEADER, ACL, ACL_REVISION,
    ACL_SIZE_INFORMATION, CONTAINER_INHERIT_ACE, DACL_SECURITY_INFORMATION, OBJECT_INHERIT_ACE,
    PROTECTED_DACL_SECURITY_INFORMATION, SECURITY_MAX_SID_SIZE, TOKEN_QUERY, TOKEN_USER,
};
use windows_sys::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};

/// 目录与文件的完全控制权限（FILE_ALL_ACCESS 的数值）。
pub const FILE_ALL_ACCESS: u32 = 0x001F_01FF;
/// 允许型 ACE 的 AceType（winnt.h 的 ACCESS_ALLOWED_ACE_TYPE）。
const ACE_TYPE_ALLOW: u8 = 0;
/// `INHERIT_ONLY_ACE`：这一条只继承给子对象，对当前对象本身不生效。
const INHERIT_ONLY_ACE: u8 = 0x08;
/// 目录上的写掩码。数值来自 winnt.h，不用 win32 常量是为了不让 storage 那一整组
/// feature 只为一个数字进来。
const FILE_WRITE_DATA: u32 = 0x0000_0002;
const FILE_ADD_SUBDIRECTORY: u32 = 0x0000_0004;
const FILE_DELETE_CHILD: u32 = 0x0000_0040;
const DELETE: u32 = 0x0001_0000;
const WRITE_DAC: u32 = 0x0004_0000;
const WRITE_OWNER: u32 = 0x0008_0000;
/// 文件上的追加数据（与目录上的 FILE_ADD_SUBDIRECTORY 同值，语义不同）。
const FILE_APPEND_DATA: u32 = 0x0000_0004;

/// 单个文件的写权限：能改内容、能删、能改权限，就等于能换掉这个可执行文件。
const FILE_WRITE: u32 = FILE_WRITE_DATA | FILE_APPEND_DATA | DELETE | WRITE_DAC | WRITE_OWNER;

/// 只读执行：FILE_GENERIC_READ | FILE_GENERIC_EXECUTE。
const READ_EXECUTE: u32 = 0x0012_00A9;

/// 用给定的 (SID, 访问掩码) 序列初始化一块 ACL，然后交给 `body` 去套用。
///
/// 缓冲区用 u64 数组而不是 Vec<u8>：ACL 要求 4 字节对齐，而 Vec<u8> 只保证 1 字节，
/// 今天能跑只是分配器恰好给了对齐的地址。
fn with_acl(
    entries: &[(&[u8], u32)],
    body: impl FnOnce(*mut ACL) -> io::Result<()>,
) -> io::Result<()> {
    let mut acl_buf = [0u64; 64];
    let acl = acl_buf.as_mut_ptr() as *mut ACL;
    // SAFETY: 缓冲区至少 512 字节且 8 字节对齐；SID 由 CreateWellKnownSid /
    // GetTokenInformation 分配，活得比 acl 长。
    unsafe {
        if InitializeAcl(acl, std::mem::size_of_val(&acl_buf) as u32, ACL_REVISION) == 0 {
            return Err(io::Error::last_os_error());
        }
        for (sid, access) in entries {
            let ok = AddAccessAllowedAceEx(
                acl,
                ACL_REVISION,
                OBJECT_INHERIT_ACE | CONTAINER_INHERIT_ACE,
                *access,
                sid.as_ptr() as *mut _,
            );
            if ok == 0 {
                return Err(io::Error::last_os_error());
            }
        }
    }
    body(acl)
}

/// 把 acl 套到 path 上并切断继承。
fn set_dacl(path: &Path, acl: *mut ACL) -> io::Result<()> {
    let mut wide = wide_path(path);
    // SAFETY: wide 是 NUL 结尾的 UTF-16 缓冲，acl 由 with_acl 保证在调用期间有效。
    let rc = unsafe {
        SetNamedSecurityInfoW(
            wide.as_mut_ptr(),
            SE_FILE_OBJECT,
            DACL_SECURITY_INFORMATION | PROTECTED_DACL_SECURITY_INFORMATION,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            acl,
            std::ptr::null(),
        )
    };
    if rc != ERROR_SUCCESS {
        return Err(io::Error::from_raw_os_error(rc as i32));
    }
    Ok(())
}

/// 把 path 的 DACL 换成 entries 给的那几个主体，并切断继承。
pub fn replace_dacl(path: &Path, entries: &[(&[u8], u32)]) -> io::Result<()> {
    with_acl(entries, |acl| set_dacl(path, acl))
}

/// 校验安装树：祖先链、安装根、`bin/`、槽目录与槽内每个文件。
///
/// 装到 `%ProgramFiles%\hiromuraki\mesh` 之后这一步什么都不用改：整条祖先链由
/// 系统判定为管理员所有，普通用户连 `DELETE_CHILD` 都没有。所以这里只校验、不收紧——
/// 收紧要 `WRITE_DAC`，而那正是「装在了自己可写的地方」才会出现的情况。
///
/// 判据分两档：安装根、`bin/`、槽与槽内文件看写数据、创建、删除、改权限；祖先只看
/// 删除子项、删除自身、改权限与改属主。祖先能被创建新条目伤不到已有的安装根，而卷根给
/// `Authenticated Users` 的 `FILE_ADD_SUBDIRECTORY` 正是这一档，不能当失败。
///
/// 主体用白名单而不是「普通用户 SID 黑名单」：放行 SYSTEM、Administrators 与
/// TrustedInstaller，其余一律算可写。黑名单永远少一个 SID，白名单漏一个只会挡下
/// 启动、不会放过目录。`config/` 的 DACL 放行当前用户是另一回事——那里存的是本用户
/// 的私钥，而这里要保护的是「下一次以管理员身份执行的程序」。
pub fn verify_install(root: &Path, slot: &Path) -> io::Result<()> {
    let root = canonical(root)?;
    let slot = canonical(slot)?;
    let privileged = install_privileged();
    check_ancestors(&root, &privileged)?;
    check_dacl(&root, DIR_WRITE, &privileged)?;
    if let Some(bin) = slot.parent() {
        if bin != root {
            check_dacl(bin, DIR_WRITE, &privileged)?;
        }
    }
    check_dacl(&slot, DIR_WRITE, &privileged)?;
    for path in files(&slot)? {
        check_dacl(&path, FILE_WRITE, &privileged)?;
    }
    Ok(())
}

/// 把安装树收成部署约定的 DACL：SYSTEM、Administrators、TrustedInstaller 完全控制，
/// `Users` 只读执行，继承切断。
///
/// 解包与安装包创建的文件会继承父目录的 `CREATOR OWNER`，于是在自己名下长出一条
/// 完全控制的显式 ACE——那正是普通用户进程能改写管理员程序的那条路。这里把每个对象
/// 的 DACL 换成固定的一份，重复执行无副作用；装到 `%ProgramFiles%` 之外时这是唯一
/// 能把它变成合格安装的动作。
pub fn harden_install(root: &Path, slot: &Path) -> io::Result<()> {
    let root = canonical(root)?;
    let slot = canonical(slot)?;
    let system = well_known_sid(WinLocalSystemSid)?;
    let admins = well_known_sid(WinBuiltinAdministratorsSid)?;
    let trusted = string_sid(TRUSTED_INSTALLER)?;
    let users = well_known_sid(WinBuiltinUsersSid)?;
    let acl = [
        (system.as_slice(), FILE_ALL_ACCESS),
        (admins.as_slice(), FILE_ALL_ACCESS),
        (trusted.as_slice(), FILE_ALL_ACCESS),
        (users.as_slice(), READ_EXECUTE),
    ];
    let mut targets = vec![root.clone()];
    if let Some(bin) = slot.parent() {
        if bin != root {
            targets.push(bin.to_path_buf());
        }
    }
    targets.push(slot.clone());
    targets.extend(files(&slot)?);
    for path in targets {
        replace_dacl(&path, &acl)?;
    }
    Ok(())
}

fn canonical(path: &Path) -> io::Result<std::path::PathBuf> {
    path.canonicalize()
        .map_err(|err| io::Error::new(err.kind(), format!("{}: {err}", path.display())))
}

/// 祖先链：从安装根的父目录一路到卷根。
fn check_ancestors(root: &Path, privileged: &[Vec<u8>]) -> io::Result<()> {
    let mut current = root.parent();
    while let Some(dir) = current {
        check_dacl(dir, ANCESTOR_WRITE, privileged)?;
        current = dir.parent();
    }
    Ok(())
}

/// 槽内的文件。清单授权的是一组普通文件；子目录、链接与设备都不能出现在这里。
fn files(slot: &Path) -> io::Result<Vec<std::path::PathBuf>> {
    let mut out = Vec::new();
    for entry in std::fs::read_dir(slot)? {
        let entry = entry?;
        let path = entry.path();
        let meta = std::fs::symlink_metadata(&path)?;
        if !meta.is_file() {
            return Err(io::Error::other(format!("{} 不是普通文件", path.display())));
        }
        out.push(path);
    }
    Ok(out)
}

/// 安装树的受信主体。与 `config/` 那份的区别是**没有当前用户**：登录用户的普通令牌
/// 与管理员令牌不是同一档权限，而这里保护的是管理员将要执行的程序。
fn install_privileged() -> Vec<Vec<u8>> {
    let mut sids: Vec<Vec<u8>> = PRIVILEGED_SIDS
        .iter()
        .filter_map(|kind| well_known_sid(*kind).ok())
        .collect();
    if let Ok(trusted) = string_sid(TRUSTED_INSTALLER) {
        sids.push(trusted);
    }
    sids
}

/// 目录自身的写权限：能写文件、能创建、能删除、能改权限，都等于能换掉安装根。
const DIR_WRITE: u32 =
    FILE_WRITE_DATA | FILE_ADD_SUBDIRECTORY | FILE_DELETE_CHILD | DELETE | WRITE_DAC | WRITE_OWNER;

/// 祖先目录只关心「能不能把它挪走、删掉或改权限」。
///
/// 能创建新条目不算：安装根已经存在，同名创建会失败。
const ANCESTOR_WRITE: u32 = DELETE | FILE_DELETE_CHILD | WRITE_DAC | WRITE_OWNER;

/// 允许写安装根的主体。`TrustedInstaller` 不在 well-known 枚举里，它的 SID 字面量
/// 写在下面——`Program Files` 上每台机器都有这一条完全控制（Windows 模块安装器用的）。
const PRIVILEGED_SIDS: [i32; 2] = [WinLocalSystemSid, WinBuiltinAdministratorsSid];
const TRUSTED_INSTALLER: &str = "S-1-5-80-956008885-3418522649-1831038044-1853292631-2271478464";

/// 读一个目录的 DACL，找出对 `bits` 有授予、主体又不在白名单里的 ACE。
///
/// 只看不允许继承给子项的 ACE：带 `INHERIT_ONLY_ACE` 的条目此刻对这个目录本身
/// 不生效（`CREATOR OWNER` 就是这一种，它在 `Program Files` 上带完全控制）。
/// 拒绝 ACE 不看——判断「谁能写」要以最终有效权限为准，这里只做保守的上界检查。
fn check_dacl(dir: &Path, bits: u32, privileged: &[Vec<u8>]) -> io::Result<()> {
    let mut wide = wide_path(dir);
    let mut dacl: *mut ACL = std::ptr::null_mut();
    let mut sd: *mut core::ffi::c_void = std::ptr::null_mut();
    // SAFETY: wide 是 NUL 结尾的 UTF-16 缓冲；返回的 sd 由 LocalFree 释放。
    let rc = unsafe {
        GetNamedSecurityInfoW(
            wide.as_mut_ptr(),
            SE_FILE_OBJECT,
            DACL_SECURITY_INFORMATION,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            &mut dacl,
            std::ptr::null_mut(),
            &mut sd,
        )
    };
    if rc != ERROR_SUCCESS {
        return Err(io::Error::from_raw_os_error(rc as i32));
    }
    let verdict = unsafe { scan_dacl(dacl, bits, privileged) };
    unsafe { LocalFree(sd) };
    match verdict? {
        Some(mask) => Err(io::Error::other(format!(
            "{} 的 DACL 允许普通用户写入（访问掩码 {mask:#x}）",
            dir.display()
        ))),
        None => Ok(()),
    }
}

/// 扫一遍 DACL。返回第一个命中 `bits` 的普通用户 ACE 的访问掩码。
///
/// NULL DACL 表示「没有限制」，直接判失败。
unsafe fn scan_dacl(
    dacl: *const ACL,
    bits: u32,
    privileged: &[Vec<u8>],
) -> io::Result<Option<u32>> {
    if dacl.is_null() {
        return Ok(Some(u32::MAX));
    }
    let mut info = std::mem::zeroed::<ACL_SIZE_INFORMATION>();
    if GetAclInformation(
        dacl,
        &mut info as *mut _ as *mut core::ffi::c_void,
        std::mem::size_of::<ACL_SIZE_INFORMATION>() as u32,
        AclSizeInformation,
    ) == 0
    {
        return Err(io::Error::last_os_error());
    }
    for index in 0..info.AceCount {
        let mut ace: *mut core::ffi::c_void = std::ptr::null_mut();
        if GetAce(dacl, index, &mut ace) == 0 {
            return Err(io::Error::last_os_error());
        }
        let header = &*(ace as *const ACE_HEADER);
        // 只认允许项。对象 ACE 的 SID 偏移随 GUID 变化，目录 DACL 上见不到，跳过。
        if header.AceType != ACE_TYPE_ALLOW || header.AceFlags & INHERIT_ONLY_ACE != 0 {
            continue;
        }
        let allowed = &*(ace as *const ACCESS_ALLOWED_ACE);
        let mask = allowed.Mask & bits;
        if mask == 0 {
            continue;
        }
        let sid = (ace as *mut u8).add(std::mem::offset_of!(ACCESS_ALLOWED_ACE, SidStart))
            as *mut core::ffi::c_void;
        if privileged
            .iter()
            .any(|known| EqualSid(sid, known.as_ptr() as *mut _) != 0)
        {
            continue;
        }
        return Ok(Some(mask));
    }
    Ok(None)
}

/// 把 SID 字面量（`S-1-5-...`）转成字节形态。
///
/// `CreateWellKnownSid` 只认枚举里的那几个；`TrustedInstaller`、应用包这些服务 SID
/// 只能从字符串转。
fn string_sid(text: &str) -> io::Result<Vec<u8>> {
    let wide: Vec<u16> = OsStr::new(text)
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();
    let mut sid: *mut core::ffi::c_void = std::ptr::null_mut();
    // SAFETY: wide 是 NUL 结尾；返回的 SID 由 LocalFree 释放，copy_sid 先复制出来。
    let ok = unsafe { ConvertStringSidToSidW(wide.as_ptr(), &mut sid) };
    if ok == 0 {
        return Err(io::Error::last_os_error());
    }
    let copy = copy_sid(sid);
    unsafe { LocalFree(sid) };
    copy
}

/// 进程令牌里的用户 SID。
pub fn current_user_sid() -> io::Result<Vec<u8>> {
    let mut token = std::ptr::null_mut();
    unsafe {
        if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) == 0 {
            return Err(io::Error::last_os_error());
        }
    }
    let mut needed = 0u32;
    unsafe {
        GetTokenInformation(token, TokenUser, std::ptr::null_mut(), 0, &mut needed);
    }
    let mut buf = vec![0u8; needed as usize];
    let ok = unsafe {
        GetTokenInformation(
            token,
            TokenUser,
            buf.as_mut_ptr() as *mut _,
            needed,
            &mut needed,
        )
    };
    unsafe { windows_sys::Win32::Foundation::CloseHandle(token) };
    if ok == 0 {
        return Err(io::Error::last_os_error());
    }
    let user = buf.as_ptr() as *const TOKEN_USER;
    copy_sid(unsafe { (*user).User.Sid })
}

pub fn well_known_sid(kind: i32) -> io::Result<Vec<u8>> {
    let mut buf = vec![0u8; SECURITY_MAX_SID_SIZE as usize];
    let mut len = buf.len() as u32;
    let ok = unsafe {
        CreateWellKnownSid(
            kind,
            std::ptr::null_mut(),
            buf.as_mut_ptr() as *mut _,
            &mut len,
        )
    };
    if ok == 0 {
        return Err(io::Error::last_os_error());
    }
    buf.truncate(len as usize);
    Ok(buf)
}

/// SID 自带长度字段：第二字节是 SubAuthorityCount，总长 = 8 + 4×n。
fn copy_sid(sid: *mut core::ffi::c_void) -> io::Result<Vec<u8>> {
    if sid.is_null() {
        return Err(io::Error::other("令牌里没有用户 SID"));
    }
    let bytes = unsafe { std::slice::from_raw_parts(sid as *const u8, 8) };
    let len = 8 + 4 * bytes[1] as usize;
    Ok(unsafe { std::slice::from_raw_parts(sid as *const u8, len) }.to_vec())
}

fn wide_path(path: &Path) -> Vec<u16> {
    OsStr::new(path)
        .encode_wide()
        .chain(std::iter::once(0))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 默认安装位置必须通过：这是安装包唯一会装到的目录，误报会让所有机器起不来。
    ///
    /// 这里只查 `Program Files` 自身的 DACL（祖先那一档）：往它下面真装一个槽属于
    /// 安装事务，测试不该在系统目录里建东西。
    #[test]
    fn the_default_install_location_passes() {
        let dir = Path::new(r"C:\Program Files");
        if !dir.is_dir() {
            return;
        }
        check_dacl(dir, ANCESTOR_WRITE, &install_privileged())
            .expect("Program Files 应对管理员之外的主体不可写");
    }

    /// 用户自己的目录必须判失败：它下面的子项由这个用户创建，DACL 里有他自己。
    #[test]
    fn a_user_writable_location_is_refused() {
        let dir = std::env::temp_dir();
        let verdict = check_dacl(&dir, DIR_WRITE, &install_privileged());
        assert!(verdict.is_err(), "{} 应被判为可写", dir.display());
    }
}
