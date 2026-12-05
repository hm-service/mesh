#![cfg_attr(all(not(debug_assertions), windows), windows_subsystem = "windows")]

mod args;
mod install;
mod launch;
mod log;
#[cfg(unix)]
mod supervisor;

use std::path::{Path, PathBuf};
use std::process::ExitCode;

/// 启动器是命令行程序：没有 shell 窗口、有图标。成功不说话，失败写日志和 stderr。
fn main() -> ExitCode {
    std::hint::black_box(VERSION_MARKER);
    let argv: Vec<String> = std::env::args().skip(1).collect();
    // 先解析再决定安装根：--root 可以覆盖它，--help 不需要根。
    let opts = match args::parse(&argv) {
        Ok(opts) => opts,
        Err(args::ParseError::Help) => {
            eprintln!("{}", args::usage());
            return ExitCode::SUCCESS;
        }
        Err(args::ParseError::Invalid(msg)) => {
            eprintln!("mesh: {msg}");
            return ExitCode::FAILURE;
        }
    };
    let root = match opts.root {
        Some(path) => path,
        None => match root_dir() {
            Ok(root) => root,
            Err(e) => {
                eprintln!("mesh: {e}");
                return ExitCode::FAILURE;
            }
        },
    };
    // 数据根与安装根分开：程序目录可以只读，日志与待装包必须可写。
    let data = match mesh_install::layout::data_root(opts.data_root.as_deref()) {
        Ok(dir) => dir,
        Err(e) => {
            eprintln!("mesh: {e}");
            return ExitCode::FAILURE;
        }
    };
    log::init(&data);
    // 一进来就记下自己是哪一版：两条命令都写，手工 scp、`--file`、systemd 重启
    // 都覆盖得到，客户端下一轮心跳就能拿它判「这份启动器是不是更新的」。
    record_version(&data);

    let outcome: Result<i32, String> = match opts.command {
        args::Command::Launch => launch_installed(&root, &data),
        args::Command::Install {
            source,
            sha256,
            wait_for,
            force,
        } => install::run(&root, &data, source, sha256, wait_for, force).map(|_| 0),
    };

    match outcome {
        Ok(code) => ExitCode::from(code as u8),
        Err(e) => {
            log::line(&mesh_text::format(
                mesh_text::id::LAUNCHER_TEXT_FAILED,
                &[&e],
            ));
            eprintln!("mesh: {e}");
            ExitCode::FAILURE
        }
    }
}

/// 编进二进制的启动器版本号（`build/launcher.ps1` 通过 `MESH_VERSION` 交给 cargo）。
const BUILD_VERSION: &str = env!("MESH_LAUNCHER_BUILD_VERSION");

/// 版本标记：发布端从二进制里读出这一串就能知道启动器自报的版本，发布表单不再
/// 手填版本号。格式固定，控制面按 `MESHVERSION:` 加版本字符集扫描。
///
/// `#[used]` 与 `black_box` 是同一条保证的两半：编译器不删这个静态量，链接器
/// 也不会因为「没人读」把它当死数据回收。
#[used]
static VERSION_MARKER: &str = concat!("MESHVERSION:", env!("MESH_LAUNCHER_BUILD_VERSION"), ";");

/// record_version 把「盘上这份启动器是哪一版、哪一份」写进数据根的 launcher.json。
///
/// 写不进去只记日志：它只影响下一次替换的判重与降级判断，不该拦住启动。
fn record_version(data: &Path) {
    // 开发构建里编进来的是 crate 版本（`0.1.0`），不是发布版本号。把它写进
    // launcher.json 会让客户端把之后每一份正式启动器都判成「不比它新」，从此再也
    // 换不动启动器——所以认不出的版本号干脆不写，客户端按「没有记录」放行。
    if !mesh_install::version::valid(BUILD_VERSION) {
        log::line(&mesh_text::format(
            mesh_text::id::LAUNCHER_TEXT_BUILD_VERSION_INVALID,
            &[&BUILD_VERSION],
        ));
        return;
    }
    // 摘要与版本一起写：客户端读记录时会拿它跟盘上那份比，对不上就说明这是一次
    // 替换之后、新启动器还没跑过的窗口，那条版本号不能用来判降级。
    let sum = match std::env::current_exe()
        .map_err(|e| e.to_string())
        .and_then(|exe| mesh_install::artifact::digest(&exe).map_err(|e| e.to_string()))
    {
        Ok(sum) => sum,
        Err(reason) => {
            log::line(&mesh_text::format(
                mesh_text::id::LAUNCHER_TEXT_VERSION_RECORD_FAILED,
                &[&mesh_install::layout::LAUNCHER_VERSION, &reason],
            ));
            return;
        }
    };
    if let Err(e) = mesh_install::layout::write_launcher_record(data, BUILD_VERSION, &sum) {
        log::line(&mesh_text::format(
            mesh_text::id::LAUNCHER_TEXT_VERSION_RECORD_FAILED,
            &[&mesh_install::layout::LAUNCHER_VERSION, &e],
        ));
    }
}

/// root_dir 就是启动器所在目录：bin/、packages/、config/、log/ 都在它下面。
fn root_dir() -> Result<PathBuf, String> {
    let exe = std::env::current_exe()
        .map_err(|e| mesh_text::format(mesh_text::id::LAUNCHER_ERROR_EXE_PATH, &[&e]))?;
    exe.parent()
        .map(Path::to_path_buf)
        .ok_or_else(|| mesh_text::get(mesh_text::id::LAUNCHER_ERROR_INSTALL_DIR).to_string())
}

/// launch_installed 是 Windows 的普通启动：清理、选槽、拉起选中的槽，随即放手。
///
/// 不等启动确认：`bin/current` 本来就指着这个槽（缺失或无效时刚被修复写指着），
/// 确认恒为真；确认只属于安装路径（拉起候选槽、等它提交）。客户端是独立进程，
/// 启动器不观察它的结果。
#[cfg(windows)]
fn launch_installed(root: &Path, data: &Path) -> Result<i32, String> {
    install::launch_installed(root, data)?;
    Ok(0)
}

/// Linux 上启动器是常驻的：它守着客户端，客户端退出后把退出码透传给 systemd。
#[cfg(unix)]
fn launch_installed(root: &Path, data: &Path) -> Result<i32, String> {
    supervisor::run(root, data)
}
