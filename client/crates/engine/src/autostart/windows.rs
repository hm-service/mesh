//! Windows 实现：用 `schtasks.exe` 管任务计划程序里的 `Mesh Client`。
//!
//! 不直接调 Task Scheduler 的 COM 接口：一共三条命令（建、删、查），`schtasks` 是
//! 系统自带、行为稳定的那个入口，接 COM 要多一整层 vtable 声明和内存管理。

use std::ffi::OsStr;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use windows_sys::Win32::Globalization::{MultiByteToWideChar, CP_ACP};

/// 任务计划程序里的名字。放在根任务目录下，不建子目录。
const TASK_NAME: &str = "Mesh Client";

/// 客户端是 windowsgui 子系统：不隐藏的话 spawn 控制台程序会闪一个黑框。
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

pub(crate) const SUPPORTED: bool = true;

/// 开机自启是否对**当前这份安装**生效：任务存在，而且它启动的就是安装根里的启动器。
///
/// 只判「任务在不在」是不够的：换到新安装目录之后，旧任务还在、只是指向了一个已经不存在的
/// 路径。那时报 true，复选框会显示「已开启」，而登录时 Task Scheduler 拉起的是一个找不到的
/// 文件——现在这份客户端根本不会启动。所以这里读回任务定义，比对 `<Command>`。
///
/// 指向别处时用户再勾一次就会被 `enable` 带 `/F` 覆盖成新路径，这正是修复动作。
/// 数据根同样参与比对：任务把 `--data-root` 写死在参数里，换了数据根之后旧任务拉起的
/// 仍是旧那一份，与「指向别处」是同一个问题。
pub(crate) fn registered(launcher: &Path, data: &Path) -> Result<bool, String> {
    let (code, text) = run_capture([
        OsStr::new("/Query"),
        OsStr::new("/TN"),
        OsStr::new(TASK_NAME),
        OsStr::new("/XML"),
    ])
    .map_err(|err| err.to_string())?;
    // 任务不存在时 schtasks 返回 1；其它退出码（服务没起来、参数错）是真错误。
    if code == 1 {
        return Ok(false);
    }
    if code != 0 {
        return Err(Failure::Exit { code, output: text }.to_string());
    }
    let Some(command) = command_of(&text) else {
        return Ok(false);
    };
    Ok(points_at(&command, launcher)
        && arguments_of(&text).is_some_and(|arguments| arguments_match(&arguments, data)))
}

/// 以 `launcher`（安装根目录的启动器）为目标启用开机自启，已有任务覆盖。
///
/// 目标始终是启动器而不是 `bin/` 里的主程序：开机时该跑的是负责回滚与拉起的那一个。
pub(crate) fn register(launcher: &Path, data: &Path) -> Result<(), String> {
    let absolute = std::path::absolute(launcher).map_err(|err| {
        mesh_text::format(mesh_text::id::ENGINE_TEXT_AUTOSTART_LAUNCHER_PATH, &[&err])
    })?;
    if !absolute.is_file() {
        return Err(mesh_text::format(
            mesh_text::id::ENGINE_TEXT_AUTOSTART_LAUNCHER_MISSING,
            &[&absolute.display()],
        ));
    }
    let dir = temp_dir();
    std::fs::create_dir_all(&dir)
        .map_err(|err| mesh_text::format(mesh_text::id::ENGINE_TEXT_AUTOSTART_TEMP_DIR, &[&err]))?;
    // schtasks /XML 只收 UTF-16：写成 UTF-8 会被判成 XML 格式错误。
    let file = dir.join("task.xml");
    let written = std::fs::write(&file, utf16le(&task_xml(&absolute, &account_name(), data)))
        .map_err(|err| mesh_text::format(mesh_text::id::ENGINE_TEXT_AUTOSTART_WRITE_XML, &[&err]));
    let result = written.and_then(|()| {
        run([
            OsStr::new("/Create"),
            OsStr::new("/F"),
            OsStr::new("/TN"),
            OsStr::new(TASK_NAME),
            OsStr::new("/XML"),
            file.as_os_str(),
        ])
        .map_err(|err| {
            mesh_text::format(
                mesh_text::id::ENGINE_TEXT_AUTOSTART_REGISTER_FAILED,
                &[&err],
            )
        })
    });
    let _ = std::fs::remove_dir_all(&dir);
    result
}

/// 删除自启任务；本来就没有时也算成功。
///
/// 不去先问「它指向谁」：关闭自启就该把这条任务删掉，包括指向旧安装的那条残留。
pub(crate) fn unregister() -> Result<(), String> {
    match run(["/Delete", "/F", "/TN", TASK_NAME]) {
        Ok(()) => Ok(()),
        Err(Failure::Exit { code: 1, .. }) => Ok(()),
        Err(err) => Err(mesh_text::format(
            mesh_text::id::ENGINE_TEXT_AUTOSTART_UNREGISTER_FAILED,
            &[&err],
        )),
    }
}

/// schtasks 的一次失败。分两种：进程起不来，和跑完以后非零退出。
///
/// 调用方要靠退出码区分「任务不存在」（1）与「查询本身失败」，所以错误不能只有一句话。
enum Failure {
    Spawn(String),
    Exit { code: i32, output: String },
}

impl std::fmt::Display for Failure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Failure::Spawn(message) => write!(f, "{message}"),
            Failure::Exit { code, output } if output.is_empty() => {
                write!(
                    f,
                    "{}",
                    mesh_text::format(mesh_text::id::ENGINE_TEXT_SCHTASKS_EXIT, &[code])
                )
            }
            Failure::Exit { code, output } => write!(
                f,
                "{}",
                mesh_text::format(
                    mesh_text::id::ENGINE_TEXT_SCHTASKS_EXIT_OUTPUT,
                    &[code, output]
                )
            ),
        }
    }
}

/// 执行一条 schtasks 命令。失败时把它的输出一起带出来：那几句话是唯一能说明为什么
/// 没建成的线索，光有退出码没法排查。
fn run<I, S>(args: I) -> Result<(), Failure>
where
    I: IntoIterator<Item = S>,
    S: AsRef<OsStr>,
{
    match run_capture(args)? {
        (0, _) => Ok(()),
        (code, output) => Err(Failure::Exit { code, output }),
    }
}

/// 跑一条 schtasks 命令，拿回退出码与合并后的输出。
///
/// 成功时也要输出：`enabled` 靠任务 XML 里的 `<Command>` 判断它指向哪份安装。
fn run_capture<I, S>(args: I) -> Result<(i32, String), Failure>
where
    I: IntoIterator<Item = S>,
    S: AsRef<OsStr>,
{
    let output = Command::new("schtasks.exe")
        .args(args)
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .map_err(|err| {
            Failure::Spawn(mesh_text::format(
                mesh_text::id::ENGINE_TEXT_SCHTASKS_SPAWN,
                &[&err],
            ))
        })?;
    // 被强制终止时没有退出码，按 -1 处理（与 Go 的 ExitCode() 一致）。
    let code = output.status.code().unwrap_or(-1);
    let mut text = decode(&output.stdout);
    let stderr = decode(&output.stderr);
    if !stderr.is_empty() {
        if !text.is_empty() {
            text.push(' ');
        }
        text.push_str(&stderr);
    }
    Ok((code, text))
}

/// 任务 XML 里 `<Command>` 的值（已反转义）。
///
/// 输出被按代码页解码过，可能夹着别的行；只取这一对标签之间的内容。
fn command_of(xml: &str) -> Option<String> {
    let rest = xml.split_once("<Command>")?.1;
    let command = rest.split_once("</Command>")?.0;
    Some(unescape(command.trim()))
}

/// 任务 XML 里 `<Arguments>` 的值（已反转义）。
///
/// 旧版本写的任务没有这一段，那时它按默认数据根启动——所以读不到就是「不是这份配置」。
fn arguments_of(xml: &str) -> Option<String> {
    let rest = xml.split_once("<Arguments>")?.1;
    let arguments = rest.split_once("</Arguments>")?.0;
    Some(unescape(arguments.trim()))
}

/// 任务启动的是不是这一份启动器。
///
/// Windows 路径不区分大小写，两边可能一个 `Program Files`、一个 `program files`。
fn points_at(command: &str, launcher: &Path) -> bool {
    command
        .trim()
        .eq_ignore_ascii_case(launcher.display().to_string().trim())
}

/// 任务带的参数是不是这一刻该带的那一份。
fn arguments_match(arguments: &str, data: &Path) -> bool {
    arguments.trim().eq_ignore_ascii_case(&task_arguments(data))
}

/// 启动参数：把数据根显式交给启动器。
///
/// 不写它时启动器按默认数据根拉起客户端，自定义数据根的机器开机后就是另一份身份、
/// 另一把实例锁。路径带空格，所以加引号。
fn task_arguments(data: &Path) -> String {
    format!("--data-root \"{}\"", data.display())
}

/// XML 实体反转义。写任务时路径里的 `&` 被转义过，读回来要比对就得还原。
fn unescape(text: &str) -> String {
    text.replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&apos;", "'")
        .replace("&amp;", "&")
}
/// schtasks 按控制台代码页输出（中文系统上是 GBK），当 UTF-8 解会整段变成替换符，
/// 报错就又没有线索了。
fn decode(bytes: &[u8]) -> String {
    let Ok(length) = i32::try_from(bytes.len()) else {
        return String::new();
    };
    if length == 0 {
        return String::new();
    }
    unsafe {
        let needed =
            MultiByteToWideChar(CP_ACP, 0, bytes.as_ptr(), length, std::ptr::null_mut(), 0);
        let Ok(needed) = usize::try_from(needed) else {
            return String::new();
        };
        let mut buffer = vec![0u16; needed];
        let Ok(capacity) = i32::try_from(needed) else {
            return String::new();
        };
        let written = MultiByteToWideChar(
            CP_ACP,
            0,
            bytes.as_ptr(),
            length,
            buffer.as_mut_ptr(),
            capacity,
        );
        let Ok(written) = usize::try_from(written) else {
            return String::new();
        };
        buffer.truncate(written);
        String::from_utf16_lossy(&buffer).trim().to_string()
    }
}

/// 「计算机或域\用户名」。拿不到就返回空串，XML 里不写 UserId，任务退化成
/// 「任意用户登录时运行」。
fn account_name() -> String {
    let user = std::env::var("USERNAME")
        .unwrap_or_default()
        .trim()
        .to_string();
    if user.is_empty() {
        return String::new();
    }
    let mut domain = std::env::var("USERDOMAIN")
        .unwrap_or_default()
        .trim()
        .to_string();
    if domain.is_empty() {
        domain = std::env::var("COMPUTERNAME")
            .unwrap_or_default()
            .trim()
            .to_string();
    }
    if domain.is_empty() {
        return user;
    }
    format!("{domain}\\{user}")
}

fn temp_dir() -> PathBuf {
    std::env::temp_dir().join(format!("mesh-autostart-{}", std::process::id()))
}

/// 任务定义。只写必要的元素：schtasks 对 Task Scheduler 的 XSD 校验很严，多写一个
/// 顺序不对的节点就整份拒绝。
///
/// `ExecutionTimeLimit` 必须是 `PT0S`：默认值是 72 小时，到点任务被强制终止，客户端
/// 会在开机第三天无声无息地消失。
fn task_xml(launcher: &Path, account: &str, data: &Path) -> String {
    // 两个 UserId 的缩进一样（都是 6 个空格），所以只拼一次。
    let user_id = if account.is_empty() {
        String::new()
    } else {
        format!("      <UserId>{}</UserId>\n", esc(account))
    };
    let command = esc(&launcher.display().to_string());
    let directory = esc(&launcher
        .parent()
        .unwrap_or(Path::new(""))
        .display()
        .to_string());
    let mut xml = String::new();
    xml.push_str("<?xml version=\"1.0\" encoding=\"UTF-16\"?>\n");
    xml.push_str(
        "<Task version=\"1.2\" xmlns=\"http://schemas.microsoft.com/windows/2004/02/mit/task\">\n",
    );
    xml.push_str("  <RegistrationInfo>\n    <Description>");
    xml.push_str(&esc(mesh_text::get(
        mesh_text::id::ENGINE_TEXT_AUTOSTART_TASK_DESCRIPTION,
    )));
    xml.push_str("</Description>\n  </RegistrationInfo>\n");
    xml.push_str("  <Triggers>\n    <LogonTrigger>\n      <Enabled>true</Enabled>\n");
    xml.push_str(&user_id);
    xml.push_str("    </LogonTrigger>\n  </Triggers>\n");
    xml.push_str("  <Principals>\n    <Principal id=\"Author\">\n");
    xml.push_str(&user_id);
    xml.push_str("      <LogonType>InteractiveToken</LogonType>\n      <RunLevel>HighestAvailable</RunLevel>\n    </Principal>\n  </Principals>\n");
    xml.push_str("  <Settings>\n");
    xml.push_str("    <MultipleInstancesPolicy>IgnoreNew</MultipleInstancesPolicy>\n");
    xml.push_str("    <DisallowStartIfOnBatteries>false</DisallowStartIfOnBatteries>\n");
    xml.push_str("    <StopIfGoingOnBatteries>false</StopIfGoingOnBatteries>\n");
    xml.push_str("    <ExecutionTimeLimit>PT0S</ExecutionTimeLimit>\n");
    xml.push_str("    <Enabled>true</Enabled>\n  </Settings>\n");
    xml.push_str("  <Actions Context=\"Author\">\n    <Exec>\n");
    xml.push_str("      <Command>");
    xml.push_str(&command);
    xml.push_str("</Command>\n      <Arguments>");
    xml.push_str(&esc(&task_arguments(data)));
    xml.push_str("</Arguments>\n      <WorkingDirectory>");
    xml.push_str(&directory);
    xml.push_str("</WorkingDirectory>\n    </Exec>\n  </Actions>\n</Task>\n");
    xml
}

/// XML 文本转义。路径里的 `&` 不转义会让整份任务定义被拒绝。
fn esc(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for ch in text.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            _ => out.push(ch),
        }
    }
    out
}

/// schtasks 要 UTF-16 小端且带 BOM。
fn utf16le(text: &str) -> Vec<u8> {
    let mut out = Vec::with_capacity(2 + text.len() * 2);
    out.extend_from_slice(&[0xFF, 0xFE]);
    for unit in text.encode_utf16() {
        out.extend_from_slice(&unit.to_le_bytes());
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use insta::assert_snapshot;

    // 任务定义直接决定开机能不能起来，这里钉住几个关键字段：少一个 HighestAvailable
    // 就会弹 UAC，少一个 PT0S 客户端会在三天后被系统杀掉。
    #[test]
    fn task_xml_keeps_the_fields_that_decide_whether_it_runs() {
        let data = Path::new("C:\\Users\\me\\AppData\\Local\\hiromuraki\\mesh");
        let xml = task_xml(
            Path::new("C:\\Program Files\\Mesh\\mesh.exe"),
            "PC\\user",
            data,
        );
        for want in [
            "<LogonTrigger>",
            "<UserId>PC\\user</UserId>",
            "<LogonType>InteractiveToken</LogonType>",
            "<RunLevel>HighestAvailable</RunLevel>",
            "<ExecutionTimeLimit>PT0S</ExecutionTimeLimit>",
            "<Command>C:\\Program Files\\Mesh\\mesh.exe</Command>",
            "<Arguments>--data-root &quot;C:\\Users\\me\\AppData\\Local\\hiromuraki\\mesh&quot;</Arguments>",
            "<WorkingDirectory>C:\\Program Files\\Mesh</WorkingDirectory>",
        ] {
            assert!(xml.contains(want), "任务 XML 缺少 {want:?}:\n{xml}");
        }
    }

    /// 任务定义的整段 XML 进快照：元素顺序同样被 Task Scheduler 的 XSD 约束，
    /// 只钉几个关键字段看不出顺序被改。
    #[test]
    fn task_xml_is_the_scheduled_task_definition() {
        let data = Path::new("C:\\Users\\me\\AppData\\Local\\hiromuraki\\mesh");
        let xml = task_xml(
            Path::new("C:\\Program Files\\Mesh\\mesh.exe"),
            "PC\\user",
            data,
        );
        assert_snapshot!(xml);
    }

    /// 任务指到别的安装就不算开着：那是迁移之后最常见的残留形状。
    #[test]
    fn the_task_target_decides_whether_autostart_counts() {
        let xml = "  <Actions Context=\"Author\">\n    <Exec>\n      <Command>C:\\Program Files\\hiromuraki\\mesh\\mesh.exe</Command>\n";
        let command = command_of(xml).expect("应读得到 Command");
        assert_eq!(command, "C:\\Program Files\\hiromuraki\\mesh\\mesh.exe");
        assert!(points_at(
            &command,
            Path::new("c:\\program files\\HIROMURAKI\\mesh\\mesh.exe")
        ));
        assert!(!points_at(&command, Path::new("D:\\app\\mesh\\mesh.exe")));
    }

    /// 参数里的数据根同样决定「算不算开着」：旧任务没有这一段，改过数据根的机器
    /// 上它会按默认根拉起另一份实例。
    #[test]
    fn the_data_root_in_the_arguments_decides_whether_autostart_counts() {
        let data = Path::new("D:\\mesh-data");
        let xml = format!(
            "  <Actions Context=\"Author\">\n    <Exec>\n      <Command>C:\\mesh\\mesh.exe</Command>\n      <Arguments>{}</Arguments>\n",
            esc(&task_arguments(data))
        );
        let arguments = arguments_of(&xml).expect("应读得到 Arguments");
        assert_eq!(arguments, "--data-root \"D:\\mesh-data\"");
        assert!(arguments_match(&arguments, data));
        assert!(arguments_match(&arguments, Path::new("d:\\MESH-DATA")));
        assert!(!arguments_match(&arguments, Path::new("D:\\other")));
        // 旧版本写的任务没有 Arguments：按「不是这份配置」处理，用户再勾一次就补上。
        assert_eq!(arguments_of("<Command>C:\\mesh\\mesh.exe</Command>"), None);
    }

    /// 写任务时被转义的 `&`，读回来要还原，否则永远比对不上。
    #[test]
    fn a_command_with_an_ampersand_is_unescaped() {
        let xml = "<Command>C:\\a&amp;b\\mesh.exe</Command>";
        assert_eq!(command_of(xml).as_deref(), Some("C:\\a&b\\mesh.exe"));
    }
    #[test]
    fn task_xml_without_account_has_no_user_id() {
        let xml = task_xml(Path::new("C:\\mesh\\mesh.exe"), "", Path::new("C:\\data"));
        assert!(
            !xml.contains("<UserId>"),
            "拿不到用户名时不该写 UserId:\n{xml}"
        );
    }

    #[test]
    fn task_xml_escapes_the_path() {
        let xml = task_xml(
            Path::new("C:\\a&b\\mesh.exe"),
            "PC\\user",
            Path::new("C:\\data"),
        );
        assert!(
            xml.contains("C:\\a&amp;b\\mesh.exe"),
            "路径里的 & 没有转义:\n{xml}"
        );
    }

    #[test]
    fn utf16le_writes_a_bom_and_little_endian_units() {
        let bytes = utf16le("Aé");
        assert_eq!(bytes.len(), 6);
        assert_eq!(&bytes[..2], &[0xFF, 0xFE], "缺少 UTF-16LE BOM");
        assert_eq!(&bytes[2..4], &[b'A', 0], "ASCII 字符编码不对");
        assert_eq!(&bytes[4..6], &[0xE9, 0], "é 的编码不对");
    }

    // 自启状态只读真实系统，测试不能碰它：真建一条 `Mesh Client` 任务会把这台机器的
    // 开机行为改掉。所以这里只覆盖纯函数，enabled/enable/disable 由真机验收。
}
