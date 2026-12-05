//! mesh-client：进程形态。
//!
//! 对应 Go 的 main.go。两种形态的唯一差别是有没有托盘：Windows 默认桌面模式，
//! 托盘常驻；--headless（以及所有非 Windows 平台）不起托盘，面板照样监听
//! 127.0.0.1，地址落在 config/ui.json，用 ssh -L 或 curl 访问。
//!
//! 主程序只定位运行上下文、取实例锁、装配线程；配置目录的安全初始化、已有配置的
//! 读取与命令行覆盖项的合并都在引擎启动时一次完成。

#![cfg_attr(all(not(debug_assertions), windows), windows_subsystem = "windows")]

mod cli;
mod commit;
mod follow_log;
mod headless;
mod instance;
mod platform;
#[cfg(windows)]
mod tray;

use mesh_engine::{Cmd, Config, Log, Notice, Published, Shutdown, StartupInput, StateCell};
use mesh_install::layout;
use mesh_panel::Panel;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, Sender};
use std::sync::Arc;

pub(crate) const APP_TITLE: &str = "Mesh Client";

/// 启动失败。
///
/// `startup_reason` 非空表示启动被拦下（安装目录检查、配置目录或启动输入）：
/// 引擎已经写过 ERROR 日志，桌面形态要用专门的原生提示，而不是通用的错误框。
struct Failure {
    message: String,
    startup_reason: Option<String>,
}

impl Failure {
    fn plain(message: impl Into<String>) -> Failure {
        Failure {
            message: message.into(),
            startup_reason: None,
        }
    }

    fn startup(blocked: mesh_engine::StartupBlocked) -> Failure {
        Failure {
            message: blocked.report,
            startup_reason: Some(blocked.reason),
        }
    }
}

impl From<String> for Failure {
    fn from(message: String) -> Failure {
        Failure::plain(message)
    }
}

fn main() -> ExitCode {
    let argv: Vec<String> = std::env::args().skip(1).collect();
    let options = match cli::parse(&argv) {
        Ok(options) => options,
        Err(cli::ParseError::Help) => {
            platform::say(&cli::usage());
            return ExitCode::SUCCESS;
        }
        Err(cli::ParseError::Invalid(message)) => {
            platform::say_err(&format!("{APP_TITLE}: {message}"));
            return ExitCode::FAILURE;
        }
    };
    // 非 Windows 上没有托盘，也不该在没有桌面的机器上试着打开浏览器：
    // 一律走 headless（面板仍可经 ssh 转发访问）。
    let desktop = !options.headless && cfg!(windows);
    if !desktop {
        platform::attach_console();
    }
    match run(options, desktop) {
        Ok(()) => ExitCode::SUCCESS,
        Err(failure) => {
            platform::say_err(&format!("{APP_TITLE}: {}", failure.message));
            if desktop {
                match failure.startup_reason.as_deref() {
                    Some(reason) => platform::notify_startup_blocked(reason),
                    None => platform::notify_error(&failure.message),
                }
            }
            ExitCode::FAILURE
        }
    }
}

fn run(options: cli::Options, desktop: bool) -> Result<(), Failure> {
    // 先取自身路径：安装根由它推出，版本也来自它所在的那个槽。
    let exe = std::env::current_exe()
        .map_err(|err| mesh_text::format(mesh_text::id::CLIENT_ERROR_EXE_PATH, &[&err]))?;
    let program_dir = exe
        .parent()
        .map(Path::to_path_buf)
        .ok_or_else(|| mesh_text::format(mesh_text::id::CLIENT_ERROR_EXE_PATH, &[&"<无父目录>"]))?;
    let root = resolve_root(options.root.as_deref(), &exe)?;
    // 数据根与安装根分开：程序目录可以只读，配置、日志与待装包必须可写。
    let data = layout::data_root(options.data_root.as_deref()).map_err(|err| err.to_string())?;
    // 安装不完整就直接失败：读不到自己槽里的 version.json 就不知道要报哪一版给服务端。
    let version = layout::read_version(&program_dir).map_err(|err| {
        mesh_text::format(
            mesh_text::id::CLIENT_ERROR_INSTALL_DIR,
            &[&root.display(), &err],
        )
    })?;
    if options.version {
        platform::say(&format!("{APP_TITLE} {version}"));
        return Ok(());
    }
    // 数据根先建出来：instance.lock 与日志都在它下面；`config/` 的安全初始化仍由
    // 引擎打开 Store 时做。
    std::fs::create_dir_all(&data).map_err(|err| {
        mesh_text::format(
            mesh_text::id::CLIENT_ERROR_DATA_ROOT,
            &[&data.display(), &err],
        )
    })?;
    let _lock = match mesh_install::lock::acquire(&mesh_install::lock::Lock::path(&data)) {
        Ok(lock) => lock,
        Err(mesh_install::Error::AlreadyRunning) => {
            return instance::wake_existing(
                &data.join(layout::CONFIG).join("ui.json"),
                platform::open_browser,
            )
            .map_err(Failure::from);
        }
        Err(err) => {
            return Err(mesh_text::format(
                mesh_text::id::CLIENT_ERROR_LOCK,
                &[&data.display(), &err],
            )
            .into())
        }
    };

    let shutdown = Shutdown::new();
    let cell = Arc::new(StateCell::new(Published::default()));
    let (notice_tx, notice_rx) = channel::<Notice>();
    let config = Config {
        root: root.clone(),
        data: data.clone(),
        program_dir: program_dir.clone(),
        self_version: version.clone(),
        hostname: platform::hostname(),
        auto_update_disabled: options.disable_auto_update,
    };
    // 命令行覆盖项与服务形态一起交给引擎：读配置、校验、合并与落盘都在引擎里做。
    let startup = StartupInput {
        server_url: options.server.clone(),
        hostname: options.name.clone(),
        desktop,
    };
    let (tx, _engine, log) = mesh_engine::spawn(
        config,
        startup,
        Arc::clone(&cell),
        notice_tx,
        Arc::clone(&shutdown),
    )
    .map_err(Failure::startup)?;
    if desktop {
        platform::spawn_notice_thread(notice_rx);
    } else {
        drop(notice_rx);
    }

    let outcome = serve(
        desktop,
        &root,
        &data,
        &program_dir,
        &version,
        &cell,
        &tx,
        &shutdown,
        &log,
    )
    .map_err(Failure::from);
    // 两种结局都要收尾。Unix 上 core 在自己的会话里，进程直接退会留下一个占着
    // 虚拟 IP 的孤儿——headless 收到 SIGTERM 后 serve 是正常返回的，只在失败路径
    // 收尾会让每次 systemctl stop 都漏掉 core。
    // run() 幂等：/api/quit 与更新交接已经走过时，这里只是一次空转。
    shutdown.run();
    outcome
}

#[allow(clippy::too_many_arguments)]
fn serve(
    desktop: bool,
    root: &Path,
    data: &Path,
    program_dir: &Path,
    version: &str,
    cell: &Arc<StateCell>,
    tx: &Sender<Cmd>,
    shutdown: &Arc<Shutdown>,
    log: &Arc<Log>,
) -> Result<(), String> {
    // quit 是 /api/quit 的动作：必须先回 204，面板在 send 之后才调用它。
    // 用户主动退出要注销开机自启（更新交接、崩溃与 SIGTERM 不走这里）。
    let quit_shutdown = Arc::clone(shutdown);
    let quit: mesh_panel::Quit = Box::new(move || {
        quit_shutdown.mark_user_quit();
        quit_shutdown.run_and_exit(0);
    });
    let log_path = data.join(layout::LOG).join("client.log");
    let panel = mesh_panel::start(Arc::clone(cell), tx.clone(), Arc::clone(log), quit)
        .map_err(|err| mesh_text::format(mesh_text::id::CLIENT_ERROR_START_PANEL, &[&err]))?;
    let panel_closer = panel.clone();
    shutdown.register(move || panel_closer.close());
    let _ = mesh_panel::write_url(&data.join(layout::CONFIG).join("ui.json"), &panel.url);

    // 启动确认就是这一次提交：启动器在等 `bin/current` 变成正在跑的这个槽。
    // 时机不能只看「引擎与面板已就位」——进程形态本身（托盘）也得立起来，否则
    // 更新已提交、客户端随即退出，下一次登录同样失败，而新版本已经被当成能跑的了。
    let ready = boot_ready(root, program_dir);

    if desktop {
        return desktop_main(&panel, root, data, version, cell, tx, shutdown, ready);
    }
    platform::say(&mesh_text::format(
        mesh_text::id::CLIENT_TEXT_PANEL_URL,
        &[&APP_TITLE, &panel.url],
    ));
    headless::run(Arc::clone(cell), &log_path, ready)
}

/// boot_ready 返回「这一版算成功启动」的回调：把正在跑的这个槽提交为 `bin/current`。
/// 它只生效一次，可以重复调用。
fn boot_ready(root: &Path, program_dir: &Path) -> Box<dyn Fn() + Send + Sync> {
    let root = root.to_path_buf();
    let program_dir = program_dir.to_path_buf();
    let done = AtomicBool::new(false);
    Box::new(move || {
        if done.swap(true, Ordering::SeqCst) {
            return;
        }
        if let Err(message) = commit::commit_current(&root, &program_dir) {
            platform::say_err(&format!("{APP_TITLE}: {message}"));
        }
    })
}

#[cfg(windows)]
#[allow(clippy::too_many_arguments)]
fn desktop_main(
    panel: &Panel,
    root: &Path,
    data: &Path,
    version: &str,
    cell: &Arc<StateCell>,
    tx: &Sender<Cmd>,
    shutdown: &Arc<Shutdown>,
    ready: Box<dyn Fn() + Send + Sync>,
) -> Result<(), String> {
    let quit_shutdown = Arc::clone(shutdown);
    tray::run(tray::TrayOptions {
        url: panel.url.clone(),
        root: root.to_path_buf(),
        data: data.to_path_buf(),
        version: version.to_string(),
        cell: Arc::clone(cell),
        tx: tx.clone(),
        quit: Arc::new(move || {
            quit_shutdown.mark_user_quit();
            quit_shutdown.run_and_exit(0);
        }),
        shutdown: Arc::clone(shutdown),
        ready,
    })
}

// 占位实现要与 Windows 版同签名：调用方只有一处，分叉签名只会让两边越走越远。
#[cfg(not(windows))]
#[allow(clippy::too_many_arguments)]
fn desktop_main(
    _panel: &Panel,
    _root: &Path,
    _data: &Path,
    _version: &str,
    _cell: &Arc<StateCell>,
    _tx: &Sender<Cmd>,
    _shutdown: &Arc<Shutdown>,
    _ready: Box<dyn Fn() + Send + Sync>,
) -> Result<(), String> {
    Err(mesh_text::get(mesh_text::id::CLIENT_TEXT_NO_DESKTOP).to_string())
}

/// 确定安装根目录：启动器会显式给出；直接运行 bin/<槽>/ 里的主程序时，根是槽目录往上第三级。
fn resolve_root(given: Option<&Path>, exe: &Path) -> Result<PathBuf, String> {
    if let Some(path) = given {
        return if path.is_absolute() {
            Ok(path.to_path_buf())
        } else {
            std::env::current_dir()
                .map(|cwd| cwd.join(path))
                .map_err(|err| mesh_text::format(mesh_text::id::CLIENT_ERROR_CURRENT_DIR, &[&err]))
        };
    }
    Ok(layout::find_root(exe))
}
