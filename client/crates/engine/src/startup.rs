//! 启动闸门与启动输入。
//!
//! 安装根检查：Windows 校验安装根对普通用户不可写，Unix 校验既有权限；不通过时先
//! 写一条 ERROR 日志，再由调用方终止进程。安装根可写等于能换掉下一次以提权身份
//! 启动的可执行文件，不能带着这种状态继续跑。
//!
//! `config/` 的权限不在这里：它在 [`mesh_state::Store::open`] 里收紧，收紧失败即
//! 打开失败，引擎把那个错误交给 [`config_blocked`]。三条路径写同一种日志、同样
//! 终止启动，区别只是判断发生在哪个步骤。
//!
//! 启动输入也在这里落地：主程序只交出命令行覆盖项与形态，读取已有配置、校验、
//! 合并与落盘由 [`prepare`] 一次做完，正常启动因此只有一个安全 Store。

use crate::log::Log;
use crate::settings;
use mesh_state::{ClientConfig, Store};
use mesh_text::{format, id};
use std::path::Path;

/// 启动被拦下。
///
/// 来源有三种：安装目录检查、`config/` 打不开、启动输入不成立。三者都写同一条
/// ERROR 日志并让进程非零退出；`reason` 是给人看的那一句。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StartupBlocked {
    /// 写进日志、也写进 stderr 的完整一行（含 ERROR 与「本次不启动」）。
    pub report: String,
    /// 给用户提示的原因，不含日志级别与日志模板。
    pub reason: String,
}

impl StartupBlocked {
    fn new(log: &Log, report: String, reason: String) -> StartupBlocked {
        log.add("app", &report);
        StartupBlocked { report, reason }
    }
}

/// 主程序交来的启动输入：命令行覆盖项与服务形态。
///
/// 空串表示命令行没给这一项。读配置、校验、合并与落盘都在引擎里做，主程序不再
/// 直接读业务配置。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct StartupInput {
    /// `--server`：控制面地址。
    pub server_url: String,
    /// `--name`：设备名。
    pub hostname: String,
    /// 桌面形态：没有配置时停在设置页；headless 没人能填，直接失败。
    pub desktop: bool,
}

impl StartupInput {
    /// 命令行有没有给出覆盖项。
    fn given(&self) -> bool {
        !self.server_url.trim().is_empty() || !self.hostname.trim().is_empty()
    }
}

/// 把启动输入落到磁盘：读已有配置，合并命令行覆盖项，必要时写回。
///
/// 返回引擎启动时该用的配置；`None` 表示还没有配置（桌面停在设置页）。无配置的
/// headless、地址不合法、读或写失败都返回 [`StartupBlocked`]，调用方让进程非零
/// 退出。换控制面地址时旧一代的 `config.toml` 与凭据一起作废，与设置页同一条规则；
/// 启动时还没有 core，因此不需要先停数据面。
pub(crate) fn prepare(
    store: &Store,
    input: &StartupInput,
    log: &Log,
) -> Result<Option<ClientConfig>, StartupBlocked> {
    let current = match store.load_client() {
        Ok(current) => current,
        Err(err) => return Err(refused(log, err.to_string())),
    };
    if !input.given() {
        // 还没来得及登记不算错误：桌面停设置页，headless 只能失败。
        if current.is_none() && !input.desktop {
            return Err(refused(
                log,
                mesh_text::get(id::CLIENT_ERROR_NOT_CONFIGURED).to_string(),
            ));
        }
        return Ok(current);
    }
    let mut server_url = input.server_url.trim().to_string();
    let mut hostname = input.hostname.trim().to_string();
    if let Some(current) = current.as_ref() {
        if server_url.is_empty() {
            server_url = current.server_url.clone();
        }
        if hostname.is_empty() {
            hostname = current.hostname.clone();
        }
    }
    let config = settings::configured(&server_url, &hostname, current.as_ref())
        .map_err(|err| refused(log, err))?;
    if settings::generation_changed(current.as_ref(), &config) {
        if let Err(err) = store.remove_config() {
            return Err(refused(
                log,
                format(id::ENGINE_TEXT_DELETE_CONFIG_FAILED, &[&err]),
            ));
        }
        if let Err(err) = store.remove_credential() {
            return Err(refused(
                log,
                format(id::ENGINE_TEXT_REMOVE_OLD_CREDENTIAL_FAILED, &[&err]),
            ));
        }
    }
    store
        .save_client(&config)
        .map_err(|err| refused(log, format(id::ENGINE_TEXT_SAVE_SETTINGS_FAILED, &[&err])))?;
    Ok(Some(config))
}

/// 启动输入不成立：写一条 ERROR，交给调用方终止进程。
fn refused(log: &Log, reason: String) -> StartupBlocked {
    StartupBlocked::new(
        log,
        format(id::ENGINE_LOG_STARTUP_REFUSED, &[&reason]),
        reason,
    )
}

/// Windows：校验安装根；不合格即拦下启动。
#[cfg(windows)]
pub(crate) fn check(root: &Path, slot_dir: &Path, log: &Log) -> Result<(), StartupBlocked> {
    check_with(root, slot_dir, log, |root, slot| {
        mesh_install::ensure_install_tree(root, slot)
    })
}

/// 可注入校验动作的检查入口。测试用它模拟失败，不碰真实 DACL。
#[cfg(windows)]
pub(crate) fn check_with(
    root: &Path,
    slot: &Path,
    log: &Log,
    verify: impl FnOnce(&Path, &Path) -> std::io::Result<()>,
) -> Result<(), StartupBlocked> {
    if let Err(err) = verify(root, slot) {
        let reason = format(
            id::ENGINE_ERROR_UNSAFE_INSTALL_ROOT,
            &[&root.display(), &err],
        );
        return Err(StartupBlocked::new(
            log,
            format(id::ENGINE_LOG_INSTALL_ROOT_UNSAFE, &[&reason]),
            reason,
        ));
    }
    Ok(())
}

/// `config/` 打不开（含权限收紧失败）时拦下启动。
///
/// 原因由 [`mesh_state::Store::open`] 给出，已带路径与细节；这里只负责把它写成
/// 与安装目录那一条同形状的 ERROR，并作为启动失败交给调用方。
pub(crate) fn config_blocked(log: &Log, reason: String) -> StartupBlocked {
    StartupBlocked::new(
        log,
        format(id::ENGINE_LOG_HARDEN_FAILED, &[&reason]),
        reason,
    )
}

/// Unix：先收紧、再校验安装根；收紧或校验失败都拦下启动。
#[cfg(unix)]
pub(crate) fn check(root: &Path, slot_dir: &Path, log: &Log) -> Result<(), StartupBlocked> {
    check_with(root, slot_dir, log, |root, slot| {
        mesh_install::ensure_install_tree(root, slot)
    })
}

/// 可注入校验动作的检查入口。测试用它模拟失败，不碰真实权限位。
#[cfg(unix)]
pub(crate) fn check_with(
    root: &Path,
    slot: &Path,
    log: &Log,
    verify: impl FnOnce(&Path, &Path) -> std::io::Result<()>,
) -> Result<(), StartupBlocked> {
    match verify(root, slot) {
        Ok(()) => Ok(()),
        Err(err) => {
            let reason = err.to_string();
            Err(StartupBlocked::new(
                log,
                format(id::ENGINE_LOG_INSTALL_PERMISSIONS_FAILED, &[&reason]),
                reason,
            ))
        }
    }
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;
    use std::fs;
    use std::io;
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicU64, Ordering};

    fn temp_dir(tag: &str) -> PathBuf {
        static N: AtomicU64 = AtomicU64::new(0);
        let dir = std::env::temp_dir().join(format!(
            "mesh-engine-startup-{tag}-{}-{}",
            std::process::id(),
            N.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn an_unsafe_install_root_blocks_startup_and_is_logged_as_an_error() {
        let dir = temp_dir("root");
        let path = dir.join("client.log");
        let log = Log::open(&path).unwrap();
        let blocked = check_with(&dir, &dir, &log, |_, _| {
            Err(io::Error::other("access denied"))
        })
        .unwrap_err();
        assert!(blocked.report.starts_with("ERROR "), "{}", blocked.report);
        assert!(
            blocked.reason.contains("access denied"),
            "{}",
            blocked.reason
        );
        log.close();
        let text = fs::read_to_string(&path).unwrap();
        assert!(text.contains("ERROR "), "{text}");
        assert!(text.contains("access denied"), "{text}");
        let _ = fs::remove_dir_all(&dir);
    }

    /// `config/` 打不开时走的是同一条「写 ERROR 再终止」的路径，不是另一套报告。
    #[test]
    fn a_config_directory_that_cannot_be_opened_blocks_startup() {
        let dir = temp_dir("config");
        let path = dir.join("client.log");
        let log = Log::open(&path).unwrap();
        let blocked = config_blocked(
            &log,
            "收紧 C:\\data\\config 的权限失败：拒绝访问".to_string(),
        );
        assert!(blocked.report.starts_with("ERROR "), "{}", blocked.report);
        assert!(blocked.reason.contains("拒绝访问"), "{}", blocked.reason);
        log.close();
        let text = fs::read_to_string(&path).unwrap();
        assert!(text.contains("拒绝访问"), "{text}");
        let _ = fs::remove_dir_all(&dir);
    }
}

#[cfg(all(test, unix))]
mod unix_tests {
    use super::*;
    use std::fs;
    use std::os::unix::fs::PermissionsExt;
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicU64, Ordering};

    fn temp_dir(tag: &str) -> PathBuf {
        static N: AtomicU64 = AtomicU64::new(0);
        let dir = std::env::temp_dir().join(format!(
            "mesh-engine-startup-{tag}-{}-{}",
            std::process::id(),
            N.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn set_mode(path: &Path, mode: u32) {
        fs::set_permissions(path, fs::Permissions::from_mode(mode)).unwrap();
    }

    /// 收不紧的安装根要拦下启动，并把原因写进日志与报告。
    #[test]
    fn unsafe_permissions_block_startup_and_name_the_failing_path() {
        let root = temp_dir("unix-root");
        let path = root.join("client.log");
        let log = Log::open(&path).unwrap();

        let blocked = check_with(&root, &root, &log, |_, _| {
            Err(std::io::Error::other("access denied"))
        })
        .unwrap_err();
        assert!(blocked.report.starts_with("ERROR "), "{}", blocked.report);
        assert!(blocked.reason.contains("access denied"));
        log.close();
        let text = fs::read_to_string(&path).unwrap();
        assert!(text.contains("ERROR "), "{text}");
        let _ = fs::remove_dir_all(&root);
    }

    /// 门是「先收紧再校验」：放宽的安装根被改回 `0755`，因此照样放行。
    #[test]
    fn a_loose_install_root_is_tightened_before_the_check() {
        let root = temp_dir("unix-loose");
        let slot = root.join("bin").join("alice");
        fs::create_dir_all(&slot).unwrap();
        for name in [
            mesh_install::platform::client_exe(),
            mesh_install::platform::core_name(),
        ] {
            fs::write(slot.join(name), b"").unwrap();
            set_mode(&slot.join(name), 0o755);
        }
        set_mode(&slot, 0o755);
        set_mode(&root, 0o777);
        let log = Log::open(&root.join("client.log")).unwrap();

        check(&root, &slot, &log).unwrap();
        let mode = fs::metadata(&root).unwrap().permissions().mode() & 0o7777;
        assert_eq!(mode, 0o755, "校验之前要先收紧");
        let _ = fs::remove_dir_all(&root);
    }
}

#[cfg(test)]
mod input_tests {
    use super::*;
    use std::fs;
    use std::path::{Path, PathBuf};
    use std::sync::atomic::{AtomicU64, Ordering};

    fn temp_dir(tag: &str) -> PathBuf {
        static N: AtomicU64 = AtomicU64::new(0);
        let dir = std::env::temp_dir().join(format!(
            "mesh-engine-input-{tag}-{}-{}",
            std::process::id(),
            N.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    /// 打开的 Store 与日志：prepare 的两个依赖，测试不碰真实安装根。
    fn opened(dir: &Path) -> (Store, Log) {
        let store = Store::open(dir).unwrap();
        let log = Log::open(&dir.join("log").join("client.log")).unwrap();
        (store, log)
    }

    fn stored(server_url: &str, hostname: &str, created_at: i64) -> ClientConfig {
        ClientConfig {
            server_url: server_url.to_string(),
            hostname: hostname.to_string(),
            created_at,
        }
    }

    fn log_text(dir: &Path, log: &Log) -> String {
        log.close();
        fs::read_to_string(dir.join("log").join("client.log")).unwrap()
    }

    #[test]
    fn first_start_desktop_waits_at_the_settings_page() {
        let dir = temp_dir("first-desktop");
        let (store, log) = opened(&dir);
        let input = StartupInput {
            desktop: true,
            ..StartupInput::default()
        };
        assert_eq!(prepare(&store, &input, &log).unwrap(), None);
        assert!(store.load_client().unwrap().is_none(), "不应该凭空写出配置");
        log.close();
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn first_start_headless_without_config_is_refused_once() {
        let dir = temp_dir("first-headless");
        let (store, log) = opened(&dir);
        let blocked = prepare(&store, &StartupInput::default(), &log).unwrap_err();
        assert_eq!(
            blocked.reason,
            mesh_text::get(id::CLIENT_ERROR_NOT_CONFIGURED)
        );
        let text = log_text(&dir, &log);
        assert_eq!(text.matches("ERROR ").count(), 1, "{text}");
        assert!(text.contains(&blocked.reason), "{text}");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_second_start_merges_only_the_given_name() {
        let dir = temp_dir("second-name");
        let (store, log) = opened(&dir);
        let original = stored("http://10.126.126.1:8088", "old-host", 1_700_000_000);
        store.save_client(&original).unwrap();
        let input = StartupInput {
            hostname: "new-host".to_string(),
            desktop: true,
            ..StartupInput::default()
        };
        let merged = prepare(&store, &input, &log).unwrap().unwrap();
        assert_eq!(merged.server_url, original.server_url);
        assert_eq!(merged.hostname, "new-host");
        assert_eq!(merged.created_at, original.created_at);
        assert_eq!(store.load_client().unwrap().unwrap(), merged);
        log.close();
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_second_start_merges_only_the_given_address() {
        let dir = temp_dir("second-address");
        let (store, log) = opened(&dir);
        let original = stored("http://10.126.126.1:8088", "old-host", 1_700_000_000);
        store.save_client(&original).unwrap();
        let input = StartupInput {
            server_url: "10.0.0.9:8088".to_string(),
            desktop: true,
            ..StartupInput::default()
        };
        let merged = prepare(&store, &input, &log).unwrap().unwrap();
        assert_eq!(merged.server_url, "http://10.0.0.9:8088");
        assert_eq!(merged.hostname, original.hostname);
        assert_eq!(merged.created_at, original.created_at);
        log.close();
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn cli_overrides_both_fields_of_an_existing_config() {
        let dir = temp_dir("both");
        let (store, log) = opened(&dir);
        let original = stored("http://10.126.126.1:8088", "old-host", 1_700_000_000);
        store.save_client(&original).unwrap();
        let input = StartupInput {
            server_url: "10.0.0.9:8088".to_string(),
            hostname: "new-host".to_string(),
            desktop: true,
        };
        let merged = prepare(&store, &input, &log).unwrap().unwrap();
        assert_eq!(merged.server_url, "http://10.0.0.9:8088");
        assert_eq!(merged.hostname, "new-host");
        assert_eq!(merged.created_at, original.created_at);
        log.close();
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_second_start_without_overrides_keeps_the_disk_config() {
        let dir = temp_dir("none");
        let (store, log) = opened(&dir);
        let original = stored("http://10.126.126.1:8088", "old-host", 1_700_000_000);
        store.save_client(&original).unwrap();
        let before = fs::read(store.client_path()).unwrap();
        assert_eq!(
            prepare(&store, &StartupInput::default(), &log).unwrap(),
            Some(original)
        );
        assert_eq!(fs::read(store.client_path()).unwrap(), before, "不该重写盘");
        log.close();
        let _ = fs::remove_dir_all(&dir);
    }

    /// 安全 Store 只开一次：config/ 开不出来时只留一条带原因的 ERROR。
    #[test]
    fn an_unopenable_config_directory_is_reported_once() {
        let dir = temp_dir("unopenable");
        // config/ 的位置是一个普通文件：Store::open 建不出目录，日志目录仍可写。
        fs::write(dir.join("config"), b"not a directory").unwrap();
        let config = crate::Config {
            root: dir.clone(),
            data: dir.clone(),
            program_dir: dir.join("bin"),
            self_version: "2026.11.30-1".to_string(),
            hostname: "test-host".to_string(),
            auto_update_disabled: false,
        };
        let (notice_tx, _notice_rx) = std::sync::mpsc::channel();
        let blocked = crate::spawn(
            config,
            StartupInput::default(),
            std::sync::Arc::new(crate::StateCell::new(crate::Published::default())),
            notice_tx,
            crate::Shutdown::new(),
        )
        .err()
        .expect("应当被拦下");
        let text = fs::read_to_string(dir.join("log").join("client.log")).unwrap();
        assert_eq!(text.matches("ERROR ").count(), 1, "{text}");
        assert!(text.contains(&blocked.reason), "{text}");
        assert!(blocked.reason.contains("config"), "{}", blocked.reason);
        let _ = fs::remove_dir_all(&dir);
    }
}
