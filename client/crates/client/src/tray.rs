//! Windows 托盘：Shell_NotifyIconW + 一个隐藏窗口的消息泵。
//!
//! 不用 winit/systray 那类框架：菜单只有十来个固定项（有更新时多一行），没有窗口、
//! 没有自绘，手写 Win32 让消息泵完全可控，也避免把主线程交给别的事件循环。
//!
//! 菜单在每次右键时按当前模型重建：托盘模型的唯一写入者是 2 秒一次的同步线程，
//! 而弹出菜单本来就不能在打开期间改项，重建比记 HMENU 句柄更简单。

use crate::{platform, APP_TITLE};
use mesh_engine::{Cmd, Shutdown, StateCell};
use mesh_text::id;
use std::path::PathBuf;
use std::sync::atomic::{AtomicIsize, AtomicUsize, Ordering};
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex, OnceLock};
use std::thread;
use std::time::Duration;
use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::Shell::{
    Shell_NotifyIconW, NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE, NIM_MODIFY,
    NOTIFYICONDATAW,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, ChangeWindowMessageFilterEx, CreatePopupMenu, CreateWindowExW, DefWindowProcW,
    DestroyMenu, DispatchMessageW, GetCursorPos, GetMessageW, GetSystemMetrics, LoadImageW,
    PostMessageW, PostQuitMessage, RegisterClassExW, RegisterWindowMessageW, SetForegroundWindow,
    TrackPopupMenu, TranslateMessage, HICON, HMENU, IMAGE_ICON, LR_LOADFROMFILE, MF_GRAYED,
    MF_SEPARATOR, MF_STRING, MSG, MSGFLT_ALLOW, SM_CXSMICON, TPM_RIGHTBUTTON, WM_APP, WM_COMMAND,
    WM_DESTROY, WM_LBUTTONUP, WM_NULL, WM_RBUTTONUP, WNDCLASSEXW,
};

/// 托盘图标的字节，三态各一份，由 client/packaging/icon/gen.ps1 生成后嵌进来。
const TRAY_ICON_NORMAL: &[u8] = include_bytes!("../assets/tray-normal.ico");
const TRAY_ICON_PARTIAL: &[u8] = include_bytes!("../assets/tray-partial.ico");
const TRAY_ICON_OFFLINE: &[u8] = include_bytes!("../assets/tray-offline.ico");

/// 托盘回调消息（WM_APP 之后的一个）。
const CALLBACK_MESSAGE: u32 = WM_APP + 1;

/// 菜单项 id。顺序就是菜单顺序，只在本文件里有意义。
const ID_UPDATE: usize = 1;
const ID_PANEL: usize = 2;
const ID_DIR: usize = 3;
const ID_QUIT: usize = 4;
/// 「打开配置目录」：数据根下的 config/，身份与下发的配置都在那里。
const ID_CONFIG_DIR: usize = 6;
/// 版本与地址两行不可点，id 只用于 AppendMenuW 占位。
const ID_VERSION: usize = 9;
const ID_ADDRESS: usize = 10;
/// 下面两行同理：只显示状态，点不动。
const ID_MESH: usize = 11;
const ID_VPN: usize = 12;

/// 托盘模型：只有这几项会变，全部由同步线程写。
#[derive(Default, Clone)]
struct Model {
    local_ip: String,
    /// 与主控平面通了没有：`None` 表示还没有结果。
    mesh: Option<bool>,
    /// VPN 通了没有：`None` 表示还没有结论。
    vpn: Option<bool>,
    update_state: String,
    update_version: String,
}

/// 托盘三态，由 mesh/vpn 两个布尔推导：它是决定图标形状的唯一来源。
#[derive(Clone, Copy, PartialEq, Eq)]
enum Tri {
    /// 控制面与数据面都在。
    Normal,
    /// 只通一条。
    Partial,
    /// 两条都不通。
    Offline,
}

impl Tri {
    /// 还没有结论（`None`）按「没通」算：开机那几秒显示脱机，比谎报正常好。
    fn of(model: &Model) -> Tri {
        match (model.mesh.unwrap_or(false), model.vpn.unwrap_or(false)) {
            (true, true) => Tri::Normal,
            (true, false) | (false, true) => Tri::Partial,
            (false, false) => Tri::Offline,
        }
    }

    fn index(self) -> usize {
        match self {
            Tri::Normal => 0,
            Tri::Partial => 1,
            Tri::Offline => 2,
        }
    }
}

struct Context {
    cell: Arc<StateCell>,
    /// mpsc 的 Sender 不是 Sync，而窗口过程要从任意消息里取它，所以包一层。
    tx: Mutex<Sender<Cmd>>,
    url: String,
    root: PathBuf,
    /// 数据根：配置与日志在这里，托盘要能把人送到它的 config/ 下。
    data: PathBuf,
    /// 主程序版本：菜单顶层显示一行，出问题时第一句话就是「你跑的是哪版」。
    version: String,
    quit: Arc<dyn Fn() + Send + Sync>,
    model: Mutex<Model>,
    tooltip: String,
    /// 三态图标的 HICON，下标同 `Tri::index`。
    icons: [AtomicIsize; 3],
    /// 任务栏此刻显示的是哪一态：只在变化时发 `NIM_MODIFY`。
    shown: AtomicUsize,
    taskbar_created: u32,
}

/// 一个进程只有一个托盘；窗口过程是静态函数，只能从这里取上下文。
static CONTEXT: OnceLock<Arc<Context>> = OnceLock::new();

pub(crate) struct TrayOptions {
    pub url: String,
    pub root: PathBuf,
    pub data: PathBuf,
    pub version: String,
    pub cell: Arc<StateCell>,
    pub tx: Sender<Cmd>,
    pub quit: Arc<dyn Fn() + Send + Sync>,
    /// 退出前的收尾步骤挂在这里：图标要在 `process::exit` 之前删掉。
    pub shutdown: Arc<Shutdown>,
    /// 托盘真的立起来之后调用：启动器在等这一刻提交的 `bin/current`。
    pub ready: Box<dyn Fn() + Send + Sync>,
}

pub(crate) fn run(options: TrayOptions) -> Result<(), String> {
    let icons = [
        load_tray_icon(TRAY_ICON_NORMAL, "normal")?,
        load_tray_icon(TRAY_ICON_PARTIAL, "partial")?,
        load_tray_icon(TRAY_ICON_OFFLINE, "offline")?,
    ];
    let normal = icons[Tri::Normal.index()];
    let taskbar_created =
        unsafe { RegisterWindowMessageW(platform::wide("TaskbarCreated").as_ptr()) };
    let context = Arc::new(Context {
        cell: options.cell,
        tx: Mutex::new(options.tx),
        url: options.url,
        root: options.root,
        data: options.data,
        version: options.version.clone(),
        quit: options.quit,
        model: Mutex::new(Model::default()),
        tooltip: format!("{APP_TITLE} {}", options.version),
        icons: icons.map(|icon| AtomicIsize::new(icon as isize)),
        shown: AtomicUsize::new(Tri::Offline.index()),
        taskbar_created,
    });
    let _ = CONTEXT.set(Arc::clone(&context));

    let instance = unsafe { GetModuleHandleW(std::ptr::null()) };
    let class_name = platform::wide("MeshClientTrayWindow");
    let window_name = platform::wide(APP_TITLE);
    let class = WNDCLASSEXW {
        cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
        style: 0,
        lpfnWndProc: Some(window_proc),
        cbClsExtra: 0,
        cbWndExtra: 0,
        hInstance: instance,
        hIcon: normal,
        hCursor: std::ptr::null_mut(),
        hbrBackground: std::ptr::null_mut(),
        lpszMenuName: std::ptr::null(),
        lpszClassName: class_name.as_ptr(),
        hIconSm: normal,
    };
    if unsafe { RegisterClassExW(&class) } == 0 {
        return Err(mesh_text::format(
            id::CLIENT_ERROR_REGISTER_TRAY_CLASS,
            &[&std::io::Error::last_os_error()],
        ));
    }
    // 普通隐藏窗口（不加 WS_VISIBLE），不是 message-only 窗口：TaskbarCreated 是
    // 广播消息，message-only 窗口收不到，explorer 重启后图标就再也回不来。
    let hwnd = unsafe {
        CreateWindowExW(
            0,
            class_name.as_ptr(),
            window_name.as_ptr(),
            0,
            0,
            0,
            0,
            0,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            instance,
            std::ptr::null(),
        )
    };
    if hwnd.is_null() {
        return Err(mesh_text::format(
            id::CLIENT_ERROR_CREATE_TRAY_WINDOW,
            &[&std::io::Error::last_os_error()],
        ));
    }

    // 退出走 `Shutdown::run_and_exit` → `process::exit`，消息泵循环不会返回，下面那行
    // `remove_icon` 永远等不到。不挂进收尾就会在通知区域留下一个死图标（Windows 10 要
    // 等鼠标扫过才清掉），每更新一次多一个。
    let closing = hwnd as usize;
    options
        .shutdown
        .register(move || remove_icon(closing as HWND));

    let watcher = Arc::clone(&context);
    // HWND 不是 Send：先落成裸值，再搬进监听线程。
    let watcher_hwnd = hwnd as usize;
    thread::Builder::new()
        .name("mesh-tray-watch".to_string())
        .spawn(move || watch_state(&watcher, watcher_hwnd))
        .map_err(|err| mesh_text::format(id::CLIENT_ERROR_START_TRAY_THREAD, &[&err]))?;
    allow_shell_messages(hwnd, taskbar_created);
    add_icon_with_retry(Arc::clone(&context), hwnd as usize);
    // 窗口、监听线程与托盘图标都就位了：这一版算能跑起来。
    (options.ready)();

    let mut message: MSG = unsafe { std::mem::zeroed() };
    loop {
        let result = unsafe { GetMessageW(&mut message, std::ptr::null_mut(), 0, 0) };
        if result <= 0 {
            break;
        }
        unsafe {
            TranslateMessage(&message);
            DispatchMessageW(&message);
        }
    }
    // 收尾里已经删过图标：走到这里说明消息泵是自己退出的（目前没有这条路径）。
    remove_icon(hwnd);
    Ok(())
}

/// 把状态同步到托盘模型，并在三态变化时换图标；2 秒一次足够。
///
/// `hwnd` 走 usize 而不是 `HWND`：窗口属于消息泵线程，这里只拿它的值调
/// `Shell_NotifyIconW`（同 `add_icon_with_retry`）。
fn watch_state(context: &Context, hwnd: usize) {
    loop {
        let snapshot = context.cell.get().snapshot.clone();
        let tri = {
            let Ok(mut model) = context.model.lock() else {
                thread::sleep(Duration::from_secs(2));
                continue;
            };
            model.mesh = snapshot.control_connected;
            model.vpn = snapshot.reachable;
            model.local_ip = snapshot.local_ip;
            model.update_state = snapshot.update_state;
            model.update_version = snapshot.update_version;
            Tri::of(&model)
        };
        // 只在真的变化时发 NIM_MODIFY：两秒一次的静默重设会让任务栏闪。
        let changed = tri.index() != context.shown.load(Ordering::SeqCst);
        if changed && modify_icon(context, hwnd as HWND, tri) {
            context.shown.store(tri.index(), Ordering::SeqCst);
        }
        thread::sleep(Duration::from_secs(2));
    }
}

unsafe extern "system" fn window_proc(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    let Some(context) = CONTEXT.get() else {
        return DefWindowProcW(hwnd, message, wparam, lparam);
    };
    // explorer 重启后系统广播 TaskbarCreated：图标要重新加一遍。任务栏可能还没就绪，
    // 加不上就走重试线程。
    if message == context.taskbar_created {
        if !add_icon(context, hwnd) {
            add_icon_with_retry(Arc::clone(context), hwnd as usize);
        }
        return 0;
    }
    match message {
        CALLBACK_MESSAGE => {
            let mouse = lparam as u32;
            if mouse == WM_RBUTTONUP || mouse == WM_LBUTTONUP {
                show_menu(context, hwnd);
            }
            0
        }
        WM_COMMAND => {
            on_command(context, wparam);
            0
        }
        WM_DESTROY => {
            PostQuitMessage(0);
            0
        }
        _ => DefWindowProcW(hwnd, message, wparam, lparam),
    }
}

/// 放行来自 shell 的窗口消息。
///
/// 客户端以「最高权限」运行（建 TUN 要管理员），explorer 是中等完整性：UIPI 默认
/// 会把它的消息挡在门外——图标看得见、点下去没反应，explorer 重启之后也收不到
/// TaskbarCreated，图标就再也回不来。
fn allow_shell_messages(hwnd: HWND, taskbar_created: u32) {
    for message in [CALLBACK_MESSAGE, taskbar_created] {
        unsafe {
            ChangeWindowMessageFilterEx(hwnd, message, MSGFLT_ALLOW, std::ptr::null_mut());
        }
    }
}

/// 把图标交给任务栏。返回 false 表示这次没加上（任务栏还没就绪）。
fn add_icon(context: &Context, hwnd: HWND) -> bool {
    let mut data: NOTIFYICONDATAW = unsafe { std::mem::zeroed() };
    data.cbSize = std::mem::size_of::<NOTIFYICONDATAW>() as u32;
    data.hWnd = hwnd;
    data.uID = 1;
    data.uFlags = NIF_ICON | NIF_MESSAGE | NIF_TIP;
    data.uCallbackMessage = CALLBACK_MESSAGE;
    let tri = context
        .model
        .lock()
        .map(|model| Tri::of(&model))
        .unwrap_or(Tri::Offline);
    data.hIcon = context.icons[tri.index()].load(Ordering::SeqCst) as HICON;
    fill_tip(&mut data.szTip, &context.tooltip);
    let added = unsafe { Shell_NotifyIconW(NIM_ADD, &data) != 0 };
    if added {
        context.shown.store(tri.index(), Ordering::SeqCst);
    }
    added
}

/// 只换图标，不碰提示文字与回调：三态之间切换用这个。
fn modify_icon(context: &Context, hwnd: HWND, tri: Tri) -> bool {
    let mut data: NOTIFYICONDATAW = unsafe { std::mem::zeroed() };
    data.cbSize = std::mem::size_of::<NOTIFYICONDATAW>() as u32;
    data.hWnd = hwnd;
    data.uID = 1;
    data.uFlags = NIF_ICON;
    data.hIcon = context.icons[tri.index()].load(Ordering::SeqCst) as HICON;
    unsafe { Shell_NotifyIconW(NIM_MODIFY, &data) != 0 }
}

/// 开机时客户端常常比 explorer 先起来：那时任务栏还没建好，`NIM_ADD` 直接返回
/// FALSE，图标就再也不会出现。失败要重试，直到加上或一分钟过去。
///
/// `hwnd` 走 usize：HWND 是裸指针，不是 Send，但窗口本身属于消息泵那个线程，
/// 别的线程只拿它的值调 Shell_NotifyIconW 与 ChangeWindowMessageFilterEx。
fn add_icon_with_retry(context: Arc<Context>, hwnd: usize) {
    let _ = thread::Builder::new()
        .name("mesh-tray-icon".to_string())
        .spawn(move || {
            for _ in 0..120 {
                if add_icon(&context, hwnd as HWND) {
                    return;
                }
                thread::sleep(Duration::from_millis(500));
            }
        });
}

fn remove_icon(hwnd: HWND) {
    let mut data: NOTIFYICONDATAW = unsafe { std::mem::zeroed() };
    data.cbSize = std::mem::size_of::<NOTIFYICONDATAW>() as u32;
    data.hWnd = hwnd;
    data.uID = 1;
    unsafe {
        Shell_NotifyIconW(NIM_DELETE, &data);
    }
}

/// 按下右键时按当前模型重建菜单。
fn show_menu(context: &Context, hwnd: HWND) {
    // 同步线程两秒写一次，这里只取一份副本：菜单项全按它拼。
    let model = match context.model.lock() {
        Ok(model) => model.clone(),
        Err(_) => Model::default(),
    };
    let menu = unsafe { CreatePopupMenu() };
    if menu.is_null() {
        return;
    }
    match model.update_state.as_str() {
        // 下载中只提示、不可点：此时 ApplyUpdate 还没有可安装的文件。
        "downloading" => append(
            menu,
            MF_STRING | MF_GRAYED,
            ID_UPDATE,
            mesh_text::get(id::CLIENT_TEXT_UPDATE_DOWNLOADING),
        ),
        "ready" => {
            let text = if model.update_version.is_empty() {
                mesh_text::get(id::CLIENT_TEXT_UPDATE_READY).to_string()
            } else {
                mesh_text::format(
                    id::CLIENT_TEXT_UPDATE_READY_VERSION,
                    &[&model.update_version],
                )
            };
            append(menu, MF_STRING, ID_UPDATE, &text);
        }
        _ => {}
    }
    // 这一组都是「本机此刻的样子」：版本、地址、两个连通指示，全部点不动。
    append(
        menu,
        MF_STRING | MF_GRAYED,
        ID_VERSION,
        &mesh_text::format(id::CLIENT_TEXT_VERSION, &[&context.version]),
    );
    let address_text = if model.local_ip.is_empty() {
        mesh_text::get(id::CLIENT_TEXT_ADDRESS_UNCONNECTED).to_string()
    } else {
        mesh_text::format(id::CLIENT_TEXT_ADDRESS, &[&model.local_ip])
    };
    append(menu, MF_STRING | MF_GRAYED, ID_ADDRESS, &address_text);
    // 两个指示与地址同级：都是本机此刻的样子，点不动。Mesh 说的是与主控平面通不通，
    // VPN 说的是数据面——core 自己报有没有连上节点，连得上才算通。
    let mesh = match model.mesh {
        Some(true) => id::CLIENT_TEXT_MESH_CONNECTED,
        Some(false) => id::CLIENT_TEXT_MESH_DISCONNECTED,
        None => id::CLIENT_TEXT_MESH_CONNECTING,
    };
    let vpn = match model.vpn {
        Some(true) => id::CLIENT_TEXT_VPN_CONNECTED,
        Some(false) => id::CLIENT_TEXT_VPN_DISCONNECTED,
        None => id::CLIENT_TEXT_VPN_CONNECTING,
    };
    append(menu, MF_STRING | MF_GRAYED, ID_MESH, mesh_text::get(mesh));
    append(menu, MF_STRING | MF_GRAYED, ID_VPN, mesh_text::get(vpn));
    append(menu, MF_SEPARATOR, 0, "");
    append(
        menu,
        MF_STRING,
        ID_PANEL,
        mesh_text::get(id::CLIENT_MENU_OPEN_PANEL),
    );
    append(
        menu,
        MF_STRING,
        ID_DIR,
        mesh_text::get(id::CLIENT_MENU_OPEN_APP_DIR),
    );
    append(
        menu,
        MF_STRING,
        ID_CONFIG_DIR,
        mesh_text::get(id::CLIENT_MENU_OPEN_CONFIG_DIR),
    );
    append(menu, MF_SEPARATOR, 0, "");
    append(
        menu,
        MF_STRING,
        ID_QUIT,
        mesh_text::get(id::CLIENT_MENU_QUIT),
    );

    let mut point = POINT { x: 0, y: 0 };
    unsafe {
        GetCursorPos(&mut point);
        // TrackPopupMenu 之前必须把窗口提到前台，否则点菜单外面它不会消失。
        SetForegroundWindow(hwnd);
        TrackPopupMenu(
            menu,
            TPM_RIGHTBUTTON,
            point.x,
            point.y,
            0,
            hwnd,
            std::ptr::null(),
        );
        PostMessageW(hwnd, WM_NULL, 0, 0);
        DestroyMenu(menu);
    }
}

fn append(menu: HMENU, flags: u32, id: usize, text: &str) {
    let label = platform::wide(text);
    unsafe {
        AppendMenuW(menu, flags, id, label.as_ptr());
    }
}

fn on_command(context: &Arc<Context>, raw: usize) {
    match raw & 0xFFFF {
        ID_PANEL => {
            let url = context.url.clone();
            let _ = thread::Builder::new()
                .name("mesh-open-panel".to_string())
                .spawn(move || {
                    if let Err(err) = platform::open_browser(&url) {
                        platform::notify_error(&mesh_text::format(
                            id::CLIENT_ERROR_OPEN_PANEL,
                            &[&err],
                        ));
                    }
                });
        }
        ID_DIR => {
            let root = context.root.clone();
            let _ = thread::Builder::new()
                .name("mesh-open-dir".to_string())
                .spawn(move || {
                    if let Err(err) = platform::open_dir(&root) {
                        platform::notify_error(&mesh_text::format(
                            id::CLIENT_ERROR_OPEN_APP_DIR,
                            &[&err],
                        ));
                    }
                });
        }
        ID_CONFIG_DIR => {
            // 目录可能还没建（从未保存过设置）：先建出来再打开，别让资源管理器
            // 报「找不到」。建不出来就直接说原因。
            let dir = context.data.join("config");
            let _ = thread::Builder::new()
                .name("mesh-open-config".to_string())
                .spawn(move || {
                    let opened = std::fs::create_dir_all(&dir)
                        .map_err(|err| err.to_string())
                        .and_then(|()| platform::open_dir(&dir));
                    if let Err(err) = opened {
                        platform::notify_error(&mesh_text::format(
                            id::CLIENT_ERROR_OPEN_CONFIG_DIR,
                            &[&err],
                        ));
                    }
                });
        }
        ID_UPDATE => {
            // 失败已经由引擎的 Notice 走消息框，这里不等回复，免得卡住消息泵。
            let tx = context.tx.lock().ok().map(|tx| tx.clone());
            if let Some(tx) = tx {
                let _ = thread::Builder::new()
                    .name("mesh-tray-update".to_string())
                    .spawn(move || {
                        let (reply, _reply_rx) = std::sync::mpsc::channel();
                        let _ = tx.send(Cmd::ApplyUpdate(reply));
                    });
            }
        }
        ID_QUIT => (context.quit)(),
        _ => {}
    }
}

fn fill_tip(slot: &mut [u16; 128], text: &str) {
    let units: Vec<u16> = text.encode_utf16().take(slot.len() - 1).collect();
    slot[..units.len()].copy_from_slice(&units);
    slot[units.len()] = 0;
}

/// 从字节造 HICON。
///
/// 生成的 ico 每帧都是 PNG 压缩的（Vista 之后的 .ico 常见），
/// CreateIconFromResourceEx 只认 RT_ICON 的 DIB 格式，遇到 PNG 直接失败。
/// LoadImageW 能读 PNG，但只接受文件路径：先写临时文件再读，读完立刻删。
fn load_tray_icon(bytes: &[u8], tag: &str) -> Result<HICON, String> {
    let path =
        std::env::temp_dir().join(format!("mesh-client-tray-{tag}-{}.ico", std::process::id()));
    std::fs::write(&path, bytes)
        .map_err(|err| mesh_text::format(id::CLIENT_ERROR_WRITE_TRAY_ICON, &[&err]))?;
    let wide = platform::wide(&path.display().to_string());
    // 要的是托盘那一档（SM_CXSMICON：16/20/24 随 DPI 变），让 LoadImage 自己挑最近的一帧。
    // 不能用 LR_DEFAULTSIZE——它取 SM_CXICON(32)，再由 shell 缩到 16 就糊了。
    let size = unsafe { GetSystemMetrics(SM_CXSMICON) };
    let icon = unsafe {
        LoadImageW(
            std::ptr::null_mut(),
            wide.as_ptr(),
            IMAGE_ICON,
            size,
            size,
            LR_LOADFROMFILE,
        )
    };
    let _ = std::fs::remove_file(&path);
    if icon.is_null() {
        return Err(mesh_text::format(
            id::CLIENT_ERROR_LOAD_TRAY_ICON,
            &[&std::io::Error::last_os_error()],
        ));
    }
    Ok(icon)
}
