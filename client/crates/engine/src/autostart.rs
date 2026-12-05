//! 开机自启：任务计划程序里的一条 `Mesh Client` 任务。
//!
//! Windows 上客户端必须以管理员身份运行才能建 TUN，写 `HKCU\...\Run` 的话每次开机都要
//! 用户点一次 UAC，等于没自启。改用任务计划程序的「登录时运行 + 最高权限」，系统直接
//! 给提权令牌，不弹框。
//!
//! 其它平台不提供：Linux 上客户端本来就是 systemd 的 `ExecStart`，自启归服务管理器管，
//! 客户端再插一手只会和它打架。
//!
//! 没有开关：客户端启动时注册，用户从托盘或面板退出时注销。两者都幂等（任务已存在就覆盖成
//! 当前这份安装，删除时本来没有也算成功），失败只让调用方记一条日志。所以「开机自启」等价于
//! 「上次没有主动退出」——崩溃、关机与更新交接都不注销，下次登录照常起来。
//!
//! 状态以系统里的真相为准，客户端自己不记：任务可能被用户或组策略删掉，内存里存一份
//! “注册过什么”只会和真相对不上。「注册过」的判据是任务存在**且**它的 `<Command>` 与
//! `--data-root` 指的就是当前这份安装——不然换过安装目录或数据根之后，界面会对着一条指向
//! 旧路径的任务显示已注册。查询要起一个 `schtasks` 进程，所以结果缓存在引擎里，只在启动与
//! 打开面板时刷新。

#[cfg(windows)]
mod windows;
#[cfg(windows)]
pub(crate) use windows::{register, registered, unregister, SUPPORTED};

#[cfg(not(windows))]
mod other;
#[cfg(not(windows))]
pub(crate) use other::{register, registered, unregister, SUPPORTED};

/// 开机自启此刻的事实：任务在不在、注册失败的原因。
///
/// 缓存在引擎里的是查询结果，不是「注册过什么」：系统里的真相才是唯一来源。
#[derive(Default)]
pub(crate) struct State {
    on: bool,
    error: String,
}

impl State {
    /// 注册成功，或查询确认任务在。
    pub(crate) fn registered(&mut self) {
        self.on = true;
        self.error.clear();
    }

    /// 注册失败：留给面板显示「未生效」，否则用户要等到下次开机才发现客户端没起来。
    pub(crate) fn failed(&mut self, error: &str) {
        self.on = false;
        self.error = error.to_string();
    }

    /// 查询结果。读不出来时调用方保留上一次的值，不走这里。
    pub(crate) fn observed(&mut self, on: bool) {
        self.on = on;
    }

    pub(crate) fn on(&self) -> bool {
        self.on
    }

    pub(crate) fn error(&self) -> &str {
        &self.error
    }
}
