//! 安装目录的权限校验与收紧（Unix）。
//!
//! 客户端以 root 运行时，能改写安装根或槽内可执行文件的人就能换掉下一次启动的
//! 客户端。权限本身由部署决定（安装包 0755、属主 root），这里既核对它没有被放宽，
//! 也把新解包的槽按同一套规则收紧——启动器在 exec 之前调同一份判据，客户端启动后
//! 再确认一次。

use mesh_text::id;
use std::fs;
use std::io;
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};

/// 组或其他用户可写的位。
const SHARED_WRITE: u32 = 0o022;
/// 任一可执行位。
const ANY_EXECUTE: u32 = 0o111;
/// 粘滞位：有它的目录里，用户只能删自己的条目。
const STICKY: u32 = 0o1000;
/// 收紧后目录与文件的模式。
const DIR_MODE: u32 = 0o755;
const FILE_MODE: u32 = 0o755;

/// 权限校验未通过的项。每一项都指向具体的路径与判据。
#[derive(Debug, thiserror::Error)]
pub enum AccessError {
    #[error("{}", mesh_text::format(id::STATE_ERROR_INSTALL_METADATA, &[&path.display(), &source]))]
    Metadata {
        path: PathBuf,
        source: std::io::Error,
    },
    #[error("{}", mesh_text::format(id::STATE_ERROR_INSTALL_OWNER, &[&path.display(), &owner, &euid]))]
    Owner {
        path: PathBuf,
        owner: u32,
        euid: u32,
    },
    #[error("{}", mesh_text::format(id::STATE_ERROR_INSTALL_SHARED_WRITE, &[&path.display(), &format!("{:04o}", mode & 0o777)]))]
    SharedWrite { path: PathBuf, mode: u32 },
    #[error("{}", mesh_text::format(id::STATE_ERROR_INSTALL_ANCESTOR, &[&path.display(), &format!("{:04o}", mode & 0o777)]))]
    Ancestor { path: PathBuf, mode: u32 },
    #[error("{}", mesh_text::format(id::STATE_ERROR_INSTALL_SYMLINK, &[&path.display()]))]
    Symlink { path: PathBuf },
    #[error("{}", mesh_text::format(id::STATE_ERROR_INSTALL_NOT_REGULAR, &[&path.display()]))]
    NotRegular { path: PathBuf },
    #[error("{}", mesh_text::format(id::STATE_ERROR_INSTALL_NOT_EXECUTABLE, &[&path.display()]))]
    NotExecutable { path: PathBuf },
}

/// 校验安装根、祖先链、`bin/`、槽目录与槽内每个文件。
///
/// 属主必须是 root 或当前有效用户；目录与文件都不得被组或其他用户写。祖先链里
/// 带粘滞位的目录（`/tmp`）到此为止：它不允许多人删别人的条目，再往上就与这次
/// 安装无关了。槽内只允许普通文件，符号链接一律拒绝——它能把检查与执行指向两个
/// 不同的地方。
pub fn verify(root: &Path, slot: &Path) -> Result<(), AccessError> {
    let euid = effective_uid();
    check_ancestors(root, euid)?;
    check_path(root, euid, false)?;
    // `bin/` 是根与槽之间的一级：它能被他人写，就能整体换掉槽目录。
    if let Some(parent) = slot.parent() {
        if parent != root && parent.starts_with(root) {
            check_path(parent, euid, false)?;
        }
    }
    check_path(slot, euid, false)?;
    for path in files(slot)? {
        check_path(&path, euid, false)?;
    }
    // 可执行位只对这两项要求：槽里还可能有清单列出的附属文件，它们只需是
    // 普通文件且不被他人改写。
    for name in [crate::platform::client_exe(), crate::platform::core_name()] {
        check_path(&slot.join(name), euid, true)?;
    }
    Ok(())
}

/// 把安装根、`bin/`、槽目录与槽内文件收成部署约定的模式。
///
/// 解包出来的文件可能是按 umask 建的（0775 目录、0755 文件都可能），这里统一成
/// 0755 并去掉 setuid/setgid。属主不动：安装由 root 做，属主不是 root 时 [verify]
/// 会拒绝，收紧不该替部署决定属主。
pub fn harden(root: &Path, slot: &Path) -> io::Result<()> {
    set_mode(root, DIR_MODE)?;
    if let Some(parent) = slot.parent() {
        if parent != root && parent.starts_with(root) {
            set_mode(parent, DIR_MODE)?;
        }
    }
    set_mode(slot, DIR_MODE)?;
    for path in files(slot).map_err(|err| io::Error::other(err.to_string()))? {
        set_mode(&path, FILE_MODE)?;
    }
    Ok(())
}

/// 槽内的文件清单。非普通文件（子目录、链接、设备）直接判失败：清单授权的是一组
/// 普通文件，多一种类型就是「安装根被人动过」。
fn files(slot: &Path) -> Result<Vec<PathBuf>, AccessError> {
    let entries = fs::read_dir(slot).map_err(|source| AccessError::Metadata {
        path: slot.to_path_buf(),
        source,
    })?;
    let mut out = Vec::new();
    for entry in entries {
        let entry = entry.map_err(|source| AccessError::Metadata {
            path: slot.to_path_buf(),
            source,
        })?;
        let path = entry.path();
        let meta = fs::symlink_metadata(&path).map_err(|source| AccessError::Metadata {
            path: path.clone(),
            source,
        })?;
        if meta.file_type().is_symlink() {
            return Err(AccessError::Symlink { path });
        }
        if !meta.is_file() {
            return Err(AccessError::NotRegular { path });
        }
        out.push(path);
    }
    Ok(out)
}

/// 从安装根的父目录一路查到 `/`。带粘滞位的可写目录停下：`/tmp` 允许所有人建条目，
/// 但不允许删别人的，安装根在它下面并不因此不可信。
fn check_ancestors(root: &Path, euid: u32) -> Result<(), AccessError> {
    let mut current = root.parent();
    while let Some(dir) = current {
        let meta = fs::symlink_metadata(dir).map_err(|source| AccessError::Metadata {
            path: dir.to_path_buf(),
            source,
        })?;
        let owner = meta.uid();
        if owner != 0 && owner != euid {
            return Err(AccessError::Owner {
                path: dir.to_path_buf(),
                owner,
                euid,
            });
        }
        let mode = meta.mode();
        // 先看「其他人可写 + 粘滞位」：`/tmp` 的组位也是可写的，顺序反了会把
        // 它当成不合格的祖先。粘滞目录允许所有人建条目、不允许删别人的，安装根
        // 在它下面并不因此不可信。
        if mode & 0o002 != 0 {
            if mode & STICKY != 0 {
                break;
            }
            return Err(AccessError::Ancestor {
                path: dir.to_path_buf(),
                mode,
            });
        }
        if mode & 0o020 != 0 {
            return Err(AccessError::Ancestor {
                path: dir.to_path_buf(),
                mode,
            });
        }
        current = dir.parent();
    }
    Ok(())
}

fn check_path(path: &Path, euid: u32, executable: bool) -> Result<(), AccessError> {
    let meta = fs::symlink_metadata(path).map_err(|source| AccessError::Metadata {
        path: path.to_path_buf(),
        source,
    })?;
    if meta.file_type().is_symlink() {
        return Err(AccessError::Symlink {
            path: path.to_path_buf(),
        });
    }
    let owner = meta.uid();
    if owner != 0 && owner != euid {
        return Err(AccessError::Owner {
            path: path.to_path_buf(),
            owner,
            euid,
        });
    }
    let mode = meta.mode();
    if mode & SHARED_WRITE != 0 {
        return Err(AccessError::SharedWrite {
            path: path.to_path_buf(),
            mode,
        });
    }
    if executable && mode & ANY_EXECUTE == 0 {
        return Err(AccessError::NotExecutable {
            path: path.to_path_buf(),
        });
    }
    Ok(())
}

fn set_mode(path: &Path, mode: u32) -> io::Result<()> {
    fs::set_permissions(path, fs::Permissions::from_mode(mode))
}

/// 有效用户 ID。Unix 上 std 没有对应接口，只能问 libc。
fn effective_uid() -> u32 {
    // SAFETY: geteuid 没有参数与前置条件，失败路径也不存在。
    unsafe { libc::geteuid() }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering};

    fn temp_root(tag: &str) -> PathBuf {
        static N: AtomicU64 = AtomicU64::new(0);
        let dir = std::env::temp_dir().join(format!(
            "mesh-state-permissions-{tag}-{}-{}",
            std::process::id(),
            N.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    /// 一个权限全部合格的安装：root/bin/alice 与两个 0755 的可执行文件。
    fn install(tag: &str) -> (PathBuf, PathBuf) {
        let root = temp_root(tag);
        let slot = root.join("bin").join("alice");
        fs::create_dir_all(&slot).unwrap();
        for name in [crate::platform::client_exe(), crate::platform::core_name()] {
            let path = slot.join(name);
            fs::write(&path, b"").unwrap();
            set_mode(&path, 0o755).unwrap();
        }
        set_mode(&root, 0o755).unwrap();
        set_mode(&root.join("bin"), 0o755).unwrap();
        set_mode(&slot, 0o755).unwrap();
        (root, slot)
    }

    #[test]
    fn a_well_formed_install_passes() {
        let (root, slot) = install("ok");
        verify(&root, &slot).unwrap();
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn a_group_writable_root_is_rejected() {
        let (root, slot) = install("root-group");
        set_mode(&root, 0o775).unwrap();
        assert!(matches!(
            verify(&root, &slot),
            Err(AccessError::SharedWrite { ref path, .. }) if path == &root
        ));
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn a_group_writable_bin_is_rejected() {
        let (root, slot) = install("bin-group");
        let bin = root.join("bin");
        set_mode(&bin, 0o775).unwrap();
        assert!(matches!(
            verify(&root, &slot),
            Err(AccessError::SharedWrite { ref path, .. }) if path == &bin
        ));
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn a_group_writable_slot_is_rejected() {
        let (root, slot) = install("slot-group");
        set_mode(&slot, 0o775).unwrap();
        assert!(matches!(
            verify(&root, &slot),
            Err(AccessError::SharedWrite { ref path, .. }) if path == &slot
        ));
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn an_other_writable_executable_is_rejected() {
        let (root, slot) = install("core-other");
        let core = slot.join(crate::platform::core_name());
        set_mode(&core, 0o757).unwrap();
        assert!(matches!(
            verify(&root, &slot),
            Err(AccessError::SharedWrite { ref path, .. }) if path == &core
        ));
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn a_client_without_execute_bits_is_rejected() {
        let (root, slot) = install("client-noexec");
        let client = slot.join(crate::platform::client_exe());
        set_mode(&client, 0o644).unwrap();
        assert!(matches!(
            verify(&root, &slot),
            Err(AccessError::NotExecutable { ref path }) if path == &client
        ));
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn a_missing_core_is_reported_as_a_metadata_error() {
        let (root, slot) = install("core-missing");
        fs::remove_file(slot.join(crate::platform::core_name())).unwrap();
        assert!(matches!(
            verify(&root, &slot),
            Err(AccessError::Metadata { .. })
        ));
        let _ = fs::remove_dir_all(&root);
    }

    /// 一个额外的文件也走同一道判据：清单之外的文件同样会被加载。
    #[test]
    fn an_extra_readable_file_passes_but_an_extra_directory_is_refused() {
        let (root, slot) = install("extra");
        let extra = slot.join("notes.txt");
        fs::write(&extra, b"x").unwrap();
        set_mode(&extra, 0o644).unwrap();
        verify(&root, &slot).unwrap();
        let nested = slot.join("libs");
        fs::create_dir(&nested).unwrap();
        assert!(matches!(
            verify(&root, &slot),
            Err(AccessError::NotRegular { ref path }) if path == &nested
        ));
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn a_symlinked_file_is_rejected() {
        let (root, slot) = install("symlink");
        let real = root.join("outside");
        fs::write(&real, b"x").unwrap();
        let link = slot.join("linked");
        std::os::unix::fs::symlink(&real, &link).unwrap();
        assert!(matches!(
            verify(&root, &slot),
            Err(AccessError::Symlink { ref path }) if path == &link
        ));
        let _ = fs::remove_dir_all(&root);
    }

    /// 祖先可写等于整棵树可以换掉：`root` 的上一级对所有人可写、又没有粘滞位。
    #[test]
    fn an_other_writable_ancestor_is_rejected() {
        let parent = temp_root("ancestor");
        let root = parent.join("mesh");
        let slot = root.join("bin").join("alice");
        fs::create_dir_all(&slot).unwrap();
        for dir in [&root, &root.join("bin"), &slot] {
            set_mode(dir, 0o755).unwrap();
        }
        for name in [crate::platform::client_exe(), crate::platform::core_name()] {
            let path = slot.join(name);
            fs::write(&path, b"").unwrap();
            set_mode(&path, 0o755).unwrap();
        }
        set_mode(&parent, 0o777).unwrap();
        assert!(matches!(
            verify(&root, &slot),
            Err(AccessError::Ancestor { ref path, .. }) if path == &parent
        ));
        let _ = fs::remove_dir_all(&parent);
    }

    /// 解包按 umask 建的槽（0775 目录）收紧一次就合格。
    #[test]
    fn harden_makes_a_loose_slot_pass() {
        let (root, slot) = install("harden");
        set_mode(&root, 0o775).unwrap();
        set_mode(&slot, 0o775).unwrap();
        let client = slot.join(crate::platform::client_exe());
        set_mode(&client, 0o6755).unwrap();
        assert!(verify(&root, &slot).is_err());
        harden(&root, &slot).unwrap();
        verify(&root, &slot).unwrap();
        let mode = fs::metadata(&client).unwrap().mode() & 0o7777;
        assert_eq!(mode, 0o755);
        let _ = fs::remove_dir_all(&root);
    }

    /// chown 需要 root；这里直接喂一个不匹配的有效 uid，覆盖属主判据。
    /// 以 root 跑测试时文件属主就是 0，而 0 按设计总是合格，改测另一条分支。
    #[test]
    fn an_owner_that_is_neither_root_nor_current_is_rejected() {
        let (root, slot) = install("owner");
        let client = slot.join(crate::platform::client_exe());
        let owner = fs::metadata(&client).unwrap().uid();
        if owner == 0 {
            check_path(&client, 1, true).unwrap();
        } else {
            let other = owner.wrapping_add(1);
            assert!(matches!(
                check_path(&client, other, true),
                Err(AccessError::Owner { owner: seen, euid, .. }) if seen == owner && euid == other
            ));
        }
        let _ = fs::remove_dir_all(&root);
    }
}
