//! 安装工件的完整性：本地字节要证明它就是登记的那一份。
//!
//! 下载客户端包与替换启动器走同一套判据：完整的 sha256 只回答「是不是同一份」，
//! 发布签名回答「是不是发布方给的」。这个模块只做前一半——形状与摘要——因为它是
//! 两个二进制都要用的那一半。

use std::io::{self, Read};
use std::path::Path;

/// 完整摘要的形状：64 位十六进制。大小写不敏感的比较留给调用方，形状是唯一的。
pub fn is_full_digest(value: &str) -> bool {
    value.len() == 64 && value.bytes().all(|byte| byte.is_ascii_hexdigit())
}

/// 一次摘要读取的字节上限。
///
/// 摘要是一次顺序读，但读的对象可以是任何路径：一个被换成超大文件的槽文件、
/// 一次被中断的复制留下的残片，都会让「验一下」变成一次没有上限的 IO。这个上限
/// 不是任何工件的预算——真正的下载、解包与提交预算在各自的调用方，它只是摘要
/// 这一层的护栏，比任何合法工件都宽。
pub const MAX_DIGEST_BYTES: u64 = 512 << 20;

/// 文件的完整 sha256（小写十六进制）。读不出来时把 IO 错误原样交回：调用方要能
/// 说清是哪个文件、为什么读不动。
pub fn digest(path: &Path) -> io::Result<String> {
    digest_bounded(path, MAX_DIGEST_BYTES)
}

/// 带字节上限的 [`digest`]：先按元数据拒绝，读的过程中再按实际读到的字节数兜一次。
///
/// 元数据只是对方的说法（校验与读取之间文件可能变大），所以两道都留。
pub fn digest_bounded(path: &Path, max: u64) -> io::Result<String> {
    use sha2::{Digest, Sha256};
    let meta = std::fs::metadata(path)?;
    if !meta.is_file() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            mesh_text::format(mesh_text::id::INSTALL_ERROR_NOT_A_FILE, &[&path.display()]),
        ));
    }
    if meta.len() > max {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            mesh_text::format(mesh_text::id::INSTALL_ERROR_DIGEST_SIZE, &[&max]),
        ));
    }
    let mut file = std::fs::File::open(path)?;
    let mut hasher = Sha256::new();
    let mut total: u64 = 0;
    let mut buffer = vec![0u8; 256 * 1024];
    loop {
        let read = file.read(&mut buffer)?;
        if read == 0 {
            break;
        }
        total = total.saturating_add(read as u64);
        if total > max {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                mesh_text::format(mesh_text::id::INSTALL_ERROR_DIGEST_SIZE, &[&max]),
            ));
        }
        hasher.update(&buffer[..read]);
    }
    Ok(hex::encode(hasher.finalize()))
}

/// 同 [`digest`]，读不出来按「拿不到摘要」处理：只关心「是不是同一份」的调用方
/// 用它，能给出原因的那条路径用 [`digest`]。
pub fn digest_file(path: &Path) -> Option<String> {
    digest(path).ok()
}

/// 文件是否就是 `want` 那一份。摘要缺失、文件读不出来都算不匹配。
pub fn matches(path: &Path, want: &str) -> bool {
    is_full_digest(want)
        && digest_file(path)
            .map(|sum| sum.eq_ignore_ascii_case(want))
            .unwrap_or(false)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tests::temp_dir;

    #[test]
    fn only_64_hex_digits_are_full_digests() {
        assert!(is_full_digest(&"ab".repeat(32)));
        assert!(!is_full_digest(""));
        assert!(!is_full_digest(&"ab".repeat(31)));
        assert!(!is_full_digest(&"gg".repeat(32)));
    }

    /// 摘要读取有上限：超一点就拒绝，而不是把整份文件读完。
    #[test]
    fn a_digest_read_is_bounded() {
        let dir = temp_dir("artifact-bound");
        let path = dir.join("payload");
        std::fs::write(&path, b"package-bytes").unwrap();
        let err = digest_bounded(&path, 4).unwrap_err();
        assert_eq!(err.kind(), std::io::ErrorKind::InvalidData);
        assert!(digest_bounded(&path, 1 << 20).is_ok());
        // 不是普通文件的对象不求摘要。
        assert!(digest_bounded(&dir, 1 << 20).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_file_matches_its_own_digest_only() {
        let dir = temp_dir("artifact");
        let path = dir.join("payload");
        std::fs::write(&path, b"package-bytes").unwrap();
        let sum = digest_file(&path).unwrap();
        assert_eq!(sum.len(), 64);
        assert!(matches(&path, &sum));
        assert!(matches(&path, &sum.to_uppercase()), "摘要比较不分大小写");
        assert!(!matches(&path, &"0".repeat(64)));
        assert!(!matches(&dir.join("missing"), &sum));
        // 读不动的文件：能给出原因的路径拿得到 IO 错误，摘要为空的路径拿到 None。
        assert!(digest(&dir.join("missing")).is_err());
        assert_eq!(digest_file(&dir.join("missing")), None);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
